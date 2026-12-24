use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use git2::{ErrorCode, Repository};
use gpui_kit::BackgroundExecutor;
use notify::event::{CreateKind, MetadataKind, ModifyKind, RemoveKind};
use notify::{
    Config, Event, EventHandler, EventKind, PollWatcher, RecommendedWatcher, RecursiveMode, Watcher,
};

use crate::repository::worktree::{ChangeGroup, FileChange, Worktree};

#[cfg(test)]
mod tests;

#[derive(Debug, Default)]
pub struct WatchChanges {
    paths: HashSet<PathBuf>,
    diff: bool,
    history: bool,
}

impl WatchChanges {
    const PATH_LIMIT: usize = 256;

    fn add_path(&mut self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        if self.diff {
            return;
        }
        if self.paths.len() >= Self::PATH_LIMIT {
            self.diff = true;
            self.paths.clear();
        } else {
            self.paths.insert(path.to_owned());
        }
    }

    pub fn merge(&mut self, other: Self) {
        self.history |= other.history;
        self.diff |= other.diff;
        if self.diff {
            self.paths.clear();
        } else {
            for path in other.paths {
                self.add_path(path);
            }
        }
    }

    pub fn affects_history(&self) -> bool {
        self.history
    }

    pub fn affects_diff(&self, file: &FileChange) -> bool {
        self.diff
            || (file.group() == ChangeGroup::Unstaged
                && self.paths.iter().any(|path| {
                    let ancestor = if is_rule_file(path) {
                        path.parent().unwrap_or(path)
                    } else {
                        path.as_path()
                    };
                    file.path().starts_with(ancestor)
                        || file.previous_path().is_some_and(|path| path.starts_with(ancestor))
                }))
    }

    fn is_empty(&self) -> bool {
        !self.diff && !self.history && self.paths.is_empty()
    }
}

pub struct RepositoryWatch {
    watcher: Option<Box<dyn Watcher + Send>>,
    executor: BackgroundExecutor,
    signal: Receiver<()>,
    pending: Arc<Mutex<WatchChanges>>,
}

impl RepositoryWatch {
    const BATCH_DELAY: Duration = Duration::from_millis(200);
    const POLL_INTERVAL: Duration = Duration::from_secs(2);

    fn new(
        watcher: Option<Box<dyn Watcher + Send>>,
        executor: BackgroundExecutor,
        signal: Receiver<()>,
        pending: Arc<Mutex<WatchChanges>>,
    ) -> Self {
        Self { watcher, executor, signal, pending }
    }

    #[cfg(all(test, feature = "driver"))]
    pub fn test_channel(
        worktree: &Worktree,
        executor: BackgroundExecutor,
    ) -> (Self, impl Fn(Event) + use<>) {
        let paths = WatchPaths::new(worktree).expect("resolve fixture watch paths");
        let (send, signal) = async_channel::bounded(1);
        let pending = Arc::new(Mutex::new(WatchChanges::default()));
        let queue = Arc::clone(&pending);
        let watch = Self::new(None, executor, signal, pending);
        (watch, move |event| record_event(&paths, &event, &queue, &send))
    }

    pub async fn wait_for_event(&self) -> bool {
        self.signal.recv().await.is_ok()
    }

    pub async fn wait_for_batch(&self) {
        self.executor.timer(Self::BATCH_DELAY).await;
    }

    pub fn take_changes(&self) -> WatchChanges {
        let mut pending = self.pending.lock().expect("repository watch batch lock poisoned");
        let _ = self.signal.try_recv();
        std::mem::take(&mut *pending)
    }
}

impl Drop for RepositoryWatch {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            self.executor.spawn(async move { drop(watcher) }).detach();
        }
    }
}

impl Worktree {
    pub fn watch(&self, executor: BackgroundExecutor) -> notify::Result<RepositoryWatch> {
        let paths = WatchPaths::new(self)?;
        let roots = paths.roots();
        let (send, signal) = async_channel::bounded(1);
        let pending = Arc::new(Mutex::new(WatchChanges::default()));
        let handler = || {
            let batch = Arc::clone(&pending);
            let send = send.clone();
            let mut filter = WorkdirFilter::new(paths.clone());
            move |event: notify::Result<Event>| {
                let Ok(mut event) = event else { return };
                if !filter.retain_relevant_paths(&mut event) {
                    return;
                }
                record_event(&filter.paths, &event, &batch, &send);
            }
        };
        let watcher: Box<dyn Watcher + Send> =
            match start::<RecommendedWatcher>(roots.clone(), handler(), Config::default()) {
                Ok(watcher) => Box::new(watcher),
                Err(_) => {
                    let config =
                        Config::default().with_poll_interval(RepositoryWatch::POLL_INTERVAL);
                    Box::new(start::<PollWatcher>(roots, handler(), config)?)
                },
            };
        Ok(RepositoryWatch::new(Some(watcher), executor, signal, pending))
    }
}

fn record_event(paths: &WatchPaths, event: &Event, batch: &Mutex<WatchChanges>, send: &Sender<()>) {
    let mut changes = batch.lock().expect("repository watch batch lock poisoned");
    paths.record(event, &mut changes);
    if !changes.is_empty() {
        let _ = send.try_send(());
    }
}

fn start<'path, W: Watcher>(
    paths: impl IntoIterator<Item = &'path Path>,
    handler: impl EventHandler,
    config: Config,
) -> notify::Result<W> {
    let mut watcher = W::new(handler, config)?;
    for path in paths {
        watcher.watch(path, RecursiveMode::Recursive)?;
    }
    Ok(watcher)
}

struct WorkdirFilter {
    paths: WatchPaths,
    repository: Option<Repository>,
}

impl WorkdirFilter {
    fn new(paths: WatchPaths) -> Self {
        Self { paths, repository: None }
    }

    fn retain_relevant_paths(&mut self, event: &mut Event) -> bool {
        if event.need_rescan() {
            self.repository = None;
            return true;
        }
        if event.kind.is_access() {
            return false;
        }
        if event.paths.is_empty() {
            return true;
        }
        event.paths.retain(|path| self.includes(path, event.kind));
        !event.paths.is_empty()
    }

    fn includes(&mut self, path: impl AsRef<Path>, kind: EventKind) -> bool {
        let path = path.as_ref();
        if matches!(
            kind,
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any | MetadataKind::WriteTime))
        ) && path.symlink_metadata().is_ok_and(|metadata| metadata.is_dir())
        {
            return false;
        }
        let git = path.strip_prefix(&self.paths.git_dir).ok();
        let common = path.strip_prefix(&self.paths.common_dir).ok();
        if git.is_some() || common.is_some() {
            if git == Some(Path::new("config.worktree")) || common == Some(Path::new("config")) {
                self.repository = None;
            }
            return true;
        }
        let Ok(relative) = path.strip_prefix(&self.paths.root) else {
            return false;
        };
        if relative.as_os_str().is_empty() || relative == Path::new(".git") {
            return true;
        }
        if self.repository.is_none() {
            self.repository =
                Worktree::open(&self.paths.root).ok().map(|worktree| worktree.repository);
        }
        let Some(repository) = &self.repository else {
            return true;
        };
        Self::is_relevant(repository, relative, kind).unwrap_or(true)
    }

    fn is_relevant(
        repository: &Repository,
        path: impl AsRef<Path>,
        kind: EventKind,
    ) -> Result<bool, git2::Error> {
        let path = path.as_ref();
        let folder_event = matches!(
            kind,
            EventKind::Create(CreateKind::Folder) | EventKind::Remove(RemoveKind::Folder)
        );
        if !is_rule_file(path)
            && (repository.is_path_ignored(path)?
                || folder_event && repository.is_path_ignored(path.join(""))?)
        {
            return Self::has_tracked_path(repository, path);
        }
        for parent in path.ancestors().skip(1).take_while(|path| !path.as_os_str().is_empty()) {
            if repository.is_path_ignored(parent.join(""))? {
                return Self::has_tracked_path(repository, path);
            }
        }
        Ok(true)
    }

    fn has_tracked_path(
        repository: &Repository,
        path: impl AsRef<Path>,
    ) -> Result<bool, git2::Error> {
        let path = path.as_ref();
        let mut index = repository.index()?;
        index.read(false)?;
        if (0..=3).any(|stage| index.get_path(path, stage).is_some()) {
            return Ok(true);
        }
        let mut prefix = OsString::with_capacity(path.as_os_str().len() + 1);
        for component in path {
            prefix.push(component);
            prefix.push("/");
        }
        if prefix.is_empty() {
            prefix.push("/");
        }
        match index.find_prefix(prefix) {
            Ok(_) => Ok(true),
            Err(error) if error.code() == ErrorCode::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
}

#[derive(Clone)]
struct WatchPaths {
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

impl WatchPaths {
    fn new(worktree: &Worktree) -> notify::Result<Self> {
        let resolve = |path: &Path| {
            path.canonicalize().map_err(|error| notify::Error::io(error).add_path(path.to_owned()))
        };
        Ok(Self {
            root: resolve(&worktree.root)?,
            git_dir: resolve(worktree.repository.path())?,
            common_dir: resolve(worktree.repository.commondir())?,
        })
    }

    fn roots(&self) -> impl Iterator<Item = &Path> + Clone {
        let mut roots = [self.root.as_path(); 3];
        let mut len = 1;
        for path in [self.common_dir.as_path(), self.git_dir.as_path()] {
            if !roots[..len].iter().any(|root| path.starts_with(root)) {
                roots[len] = path;
                len += 1;
            }
        }
        roots.into_iter().take(len)
    }

    fn record(&self, event: &Event, changes: &mut WatchChanges) {
        if event.need_rescan() || event.paths.is_empty() && !event.kind.is_access() {
            changes.diff = true;
            changes.history = true;
            return;
        }
        if event.kind.is_access() {
            return;
        }
        for path in &event.paths {
            let git = path.strip_prefix(&self.git_dir).ok();
            let common = path.strip_prefix(&self.common_dir).ok();
            if git.is_some() || common.is_some() {
                if git.is_some_and(|path| Self::matches(path, &["", "HEAD"]))
                    || common.is_some_and(|path| {
                        Self::matches(path, &["", "packed-refs"])
                            || path.starts_with("refs") && !Self::is_lock(path)
                    })
                {
                    changes.diff = true;
                    changes.history = true;
                } else if git.is_some_and(|path| Self::matches(path, &["index", "config.worktree"]))
                    || common.is_some_and(|path| {
                        Self::matches(path, &["config", "info", "info/attributes", "info/exclude"])
                    })
                {
                    changes.diff = true;
                } else if common
                    .is_some_and(|path| path.starts_with("worktrees") && !Self::is_lock(path))
                {
                    changes.history = true;
                }
            } else if let Ok(relative) = path.strip_prefix(&self.root) {
                changes.add_path(relative);
            }
        }
    }

    fn matches(path: impl AsRef<Path>, names: &[&str]) -> bool {
        let path = path.as_ref();
        names.iter().any(|name| path == Path::new(name))
    }

    fn is_lock(path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        path.extension().is_some_and(|extension| extension == "lock")
    }
}

fn is_rule_file(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    path.ends_with(".gitignore") || path.ends_with(".gitattributes")
}

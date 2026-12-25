use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use git2::{ErrorCode, Oid, Repository};
use gpui_kit::BackgroundExecutor;
use notify::event::{CreateKind, MetadataKind, ModifyKind, RemoveKind};
use notify::{
    Config, Event, EventHandler, EventKind, PollWatcher, RecommendedWatcher, RecursiveMode, Watcher,
};

use crate::repository::worktree::snapshot::{ChangeGroup, FileChange};
use crate::repository::worktree::{BranchKind, Worktree};

#[derive(Debug, Default)]
pub struct WatchChanges {
    paths: HashSet<PathBuf>,
    diff: bool,
    history: bool,
    head_check: bool,
    historical_diff: bool,
    rebind: bool,
}

impl WatchChanges {
    pub fn worktree() -> Self {
        Self { diff: true, ..Self::default() }
    }

    pub fn commit() -> Self {
        Self { diff: true, history: true, ..Self::default() }
    }

    pub fn all() -> Self {
        Self { historical_diff: true, ..Self::commit() }
    }

    pub fn affects_worktree(&self) -> bool {
        self.has_worktree_change() || self.head_check
    }

    pub fn has_worktree_change(&self) -> bool {
        self.diff || !self.paths.is_empty()
    }

    pub fn needs_rebind(&self) -> bool {
        self.rebind
    }

    pub fn needs_head_check(&self) -> bool {
        self.head_check && !self.diff
    }

    pub fn resolve_head_check(
        &mut self,
        root: impl AsRef<Path>,
        branch: &BranchKind,
        head_id: Option<Oid>,
    ) {
        let root = root.as_ref();
        if self.needs_head_check()
            && !Worktree::open(root)
                .is_ok_and(|worktree| Self::head_matches(&worktree.repository, branch, head_id))
        {
            self.invalidate_worktree();
        }
        self.head_check = false;
    }

    fn head_matches(repository: &Repository, branch: &BranchKind, head_id: Option<Oid>) -> bool {
        if !repository
            .path()
            .join("HEAD")
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_file())
        {
            return false;
        }
        let Ok(head) = repository.find_reference("HEAD") else { return false };
        match branch {
            BranchKind::Named(name) => {
                let reference = format!("refs/heads/{name}");
                if head.symbolic_target_bytes() != Some(reference.as_bytes()) {
                    return false;
                }
                let same_id = match repository.find_reference(&reference) {
                    Ok(reference) => reference.target().is_some_and(|id| Some(id) == head_id),
                    Err(error) => error.code() == ErrorCode::NotFound && head_id.is_none(),
                };
                same_id
                    && repository.find_reference("HEAD").is_ok_and(|head| {
                        head.symbolic_target_bytes() == Some(reference.as_bytes())
                    })
            },
            BranchKind::DetachedHead | BranchKind::DetachedAt(_) => {
                head.target().is_some_and(|id| Some(id) == head_id)
            },
            BranchKind::Unknown => false,
        }
    }

    pub fn invalidates_historical_diff(&self) -> bool {
        self.historical_diff
    }

    const PATH_LIMIT: usize = 256;

    fn invalidate_worktree(&mut self) {
        self.diff = true;
        self.paths.clear();
    }

    fn add_path(&mut self, path: impl AsRef<Path> + Into<PathBuf>) {
        let relative = path.as_ref();
        self.historical_diff |= is_rule_file(relative);
        if self.diff {
            return;
        }
        if self.paths.len() >= Self::PATH_LIMIT {
            self.invalidate_worktree();
        } else {
            self.paths.insert(path.into());
        }
    }

    pub fn merge(&mut self, other: Self) {
        self.history |= other.history;
        self.head_check |= other.head_check;
        self.historical_diff |= other.historical_diff;
        self.rebind |= other.rebind;
        if other.diff {
            self.invalidate_worktree();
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
            || self.head_check
            || self.paths.iter().any(|path| {
                let ancestor = if is_rule_file(path) {
                    path.parent().unwrap_or(path)
                } else if file.group() == ChangeGroup::Unstaged {
                    path.as_path()
                } else {
                    return false;
                };
                file.path().starts_with(ancestor)
                    || file.previous_path().is_some_and(|path| path.starts_with(ancestor))
            })
    }

    fn is_empty(&self) -> bool {
        !self.affects_worktree() && !self.history && !self.historical_diff
    }
}

pub struct RepositoryWatch {
    watcher: Option<Box<dyn Watcher + Send>>,
    executor: BackgroundExecutor,
    signal: Receiver<()>,
    pending: Arc<Mutex<Result<WatchChanges, String>>>,
}

impl RepositoryWatch {
    const POLL_INTERVAL: Duration = Duration::from_secs(2);

    fn new(
        watcher: Box<dyn Watcher + Send>,
        executor: BackgroundExecutor,
        signal: Receiver<()>,
        pending: Arc<Mutex<Result<WatchChanges, String>>>,
    ) -> Self {
        Self { watcher: Some(watcher), executor, signal, pending }
    }

    pub async fn wait_for_event(&self) -> bool {
        self.signal.recv().await.is_ok()
    }

    pub fn take_changes(&self) -> Result<WatchChanges, String> {
        let mut pending = self.pending.lock().expect("repository watch batch lock poisoned");
        let _ = self.signal.try_recv();
        std::mem::replace(&mut *pending, Ok(WatchChanges::default()))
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
        let pending = Arc::new(Mutex::new(Ok(WatchChanges::default())));
        let handler = || {
            let batch = Arc::clone(&pending);
            let send = send.clone();
            let mut filter = WorkdirFilter::new(paths.clone());
            move |event: notify::Result<Event>| {
                let mut event = match event {
                    Ok(event) => event,
                    Err(error) => {
                        *batch.lock().expect("repository watch batch lock poisoned") =
                            Err(error.to_string());
                        let _ = send.try_send(());
                        return;
                    },
                };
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
        Ok(RepositoryWatch::new(watcher, executor, signal, pending))
    }
}

fn record_event(
    paths: &WatchPaths,
    event: &Event,
    batch: &Mutex<Result<WatchChanges, String>>,
    send: &Sender<()>,
) {
    let mut pending = batch.lock().expect("repository watch batch lock poisoned");
    let Ok(changes) = &mut *pending else { return };
    paths.record(event, changes);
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
            self.repository = None;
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
        if self.paths.is_git_entry(path)
            || git.is_some_and(|path| WatchPaths::changes_repository(path, kind))
            || common.is_some_and(|path| WatchPaths::changes_repository(path, kind))
        {
            self.repository = None;
            return true;
        }
        if git.is_some() || common.is_some() {
            return true;
        }
        let Ok(relative) = path.strip_prefix(&self.paths.root) else {
            return false;
        };
        if relative.as_os_str().is_empty() {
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
        if is_rule_file(path) {
            return Ok(true);
        }
        let folder_event = matches!(
            kind,
            EventKind::Create(CreateKind::Folder) | EventKind::Remove(RemoveKind::Folder)
        );
        if repository.is_path_ignored(path)?
            || folder_event && repository.is_path_ignored(path.join(""))?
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
            changes.merge(WatchChanges::all());
            return;
        }
        if event.kind.is_access() {
            return;
        }
        for path in &event.paths {
            let git = path.strip_prefix(&self.git_dir).ok();
            let common = path.strip_prefix(&self.common_dir).ok();
            let git_entry = self.is_git_entry(path);
            if git_entry
                || git.is_some_and(|path| Self::changes_repository(path, event.kind))
                || common.is_some_and(|path| Self::changes_repository(path, event.kind))
            {
                changes.merge(WatchChanges::all());
                changes.rebind |= git_entry
                    && (git.is_none() || Self::directory_replaced(event.kind))
                    || [git, common].into_iter().flatten().any(|path| {
                        Self::matches(
                            path,
                            &["commondir", "gitdir", "commondir.lock", "gitdir.lock"],
                        ) || path.as_os_str().is_empty() && Self::directory_replaced(event.kind)
                    });
            } else if git.is_some() || common.is_some() {
                Self::record_metadata(git, common, event.kind, changes);
            } else if let Ok(relative) = path.strip_prefix(&self.root) {
                changes.add_path(relative);
            }
        }
    }

    fn record_metadata(
        git: Option<&Path>,
        common: Option<&Path>,
        kind: EventKind,
        changes: &mut WatchChanges,
    ) {
        let renamed = matches!(kind, EventKind::Modify(ModifyKind::Name(_)));
        let metadata = || [git, common].into_iter().flatten();
        let ref_event = |path: &Path| renamed || !Self::is_lock(path);
        if metadata().any(|path| {
            path == Path::new("shallow")
                || renamed && path == Path::new("shallow.lock")
                || path.starts_with("refs/replace") && ref_event(path)
        }) {
            changes.merge(WatchChanges::all());
        } else if git == Some(Path::new("HEAD"))
            || renamed && git == Some(Path::new("HEAD.lock"))
            || metadata().any(|path| {
                path == Path::new("packed-refs")
                    || renamed && path == Path::new("packed-refs.lock")
                    || path.starts_with("reftable")
            })
        {
            changes.invalidate_worktree();
            changes.history = true;
        } else if metadata()
            .any(|path| Self::matches(path, &["info", "info/attributes", "info/exclude"]))
        {
            changes.invalidate_worktree();
            changes.historical_diff = true;
        } else if git == Some(Path::new("index")) || renamed && git == Some(Path::new("index.lock"))
        {
            changes.invalidate_worktree();
        } else if metadata().any(|path| path.starts_with("refs") && ref_event(path))
            || common == Some(Path::new("HEAD"))
        {
            changes.head_check = true;
            changes.history = true;
        } else if common.is_some_and(|path| path.starts_with("worktrees") && !Self::is_lock(path)) {
            changes.history = true;
        }
    }

    fn directory_replaced(kind: EventKind) -> bool {
        matches!(
            kind,
            EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
        )
    }

    fn is_git_entry(&self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        path.strip_prefix(&self.root).ok() == Some(Path::new(".git"))
    }

    fn changes_repository(path: impl AsRef<Path>, kind: EventKind) -> bool {
        let path = path.as_ref();
        Self::matches(path, &["", "config", "config.worktree", "commondir", "gitdir"])
            || matches!(kind, EventKind::Modify(ModifyKind::Name(_)))
                && Self::matches(
                    path,
                    &["config.lock", "config.worktree.lock", "commondir.lock", "gitdir.lock"],
                )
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

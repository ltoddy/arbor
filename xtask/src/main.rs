#![cfg(target_os = "macos")]

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const BINARY_NAME: &str = "arbor";
const BUNDLE_NAME: &str = "Arbor";
const INFO_PLIST: &str = include_str!("Info.plist");
const LAUNCHER: &str = include_str!("launcher.sh");
const ICON: &[u8] = include_bytes!("../../assets/Arbor.icns");

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<String>>();

    match args.as_slice() {
        [command] if command == "install" => install(),
        _ => print_usage(),
    }
}

fn print_usage() {
    eprintln!("usage: cargo xtask install");
}

struct Dirs {
    root: PathBuf,
    applications: PathBuf,
    bin_dir: PathBuf,
    _temp: TempDir,
    cargo_binary: PathBuf,
    installed_bundle: PathBuf,
    staged_bundle: PathBuf,
    launcher: PathBuf,
}

impl Dirs {
    fn new() -> Self {
        let home = std::env::home_dir().expect("HOME environment variable must be set");

        let cargo_home = std::env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cargo"));

        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask manifest directory must have a parent")
            .to_path_buf();

        let applications = home.join("Applications");
        let bin_dir = home.join(".local/bin");
        let temp = TempDir::new();

        let cargo_binary = cargo_home.join("bin").join(BINARY_NAME);
        let bundle_dir = format!("{BUNDLE_NAME}.app");
        let installed_bundle = applications.join(&bundle_dir);
        let staged_bundle = temp.path().join(&bundle_dir);
        let launcher = bin_dir.join(BINARY_NAME);

        Self {
            root,
            applications,
            bin_dir,
            _temp: temp,
            cargo_binary,
            installed_bundle,
            staged_bundle,
            launcher,
        }
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn applications(&self) -> &Path {
        &self.applications
    }

    fn bin_dir(&self) -> &Path {
        &self.bin_dir
    }

    fn cargo_binary(&self) -> &Path {
        &self.cargo_binary
    }

    fn installed_bundle(&self) -> &Path {
        &self.installed_bundle
    }

    fn staged_bundle(&self) -> &Path {
        &self.staged_bundle
    }

    fn launcher(&self) -> &Path {
        &self.launcher
    }
}

fn install() {
    let dirs = Dirs::new();

    let mut cargo = Command::new("cargo");
    cargo.arg("install").arg("--path").arg(dirs.root()).args(["--bin", BINARY_NAME]);
    run_command(&mut cargo, "cargo install");

    let staged_bundle = dirs.staged_bundle();
    let contents_dir = staged_bundle.join("Contents");
    let macos_dir = contents_dir.join("MacOS");
    let resources_dir = contents_dir.join("Resources");
    fs::create_dir_all(&macos_dir).expect("failed to create app bundle MacOS directory");
    fs::create_dir_all(&resources_dir).expect("failed to create app bundle Resources directory");

    let binary_destination = macos_dir.join(BINARY_NAME);
    fs::copy(dirs.cargo_binary(), &binary_destination)
        .expect("failed to copy binary into app bundle");

    let launcher_destination = resources_dir.join(BINARY_NAME);
    fs::write(&launcher_destination, LAUNCHER).expect("failed to write launcher script");
    make_executable(&launcher_destination);

    let plist_path = contents_dir.join("Info.plist");
    fs::write(&plist_path, INFO_PLIST).expect("failed to write Info.plist");

    let icon_path = resources_dir.join("Arbor.icns");
    fs::write(&icon_path, ICON).expect("failed to write app icon");

    let mut codesign = Command::new("codesign");
    codesign.args(["--force", "--sign", "-"]).arg(staged_bundle);
    run_command(&mut codesign, "codesign");

    fs::create_dir_all(dirs.applications()).expect("failed to create install directory");
    fs::create_dir_all(dirs.bin_dir()).expect("failed to create bin directory");

    let mut ditto = Command::new("ditto");
    ditto.arg(staged_bundle).arg(dirs.installed_bundle());
    run_command(&mut ditto, "ditto");

    let launcher_target = dirs.installed_bundle().join("Contents/Resources").join(BINARY_NAME);
    link_launcher(dirs.launcher(), &launcher_target);
    link_launcher(dirs.cargo_binary(), &launcher_target);

    println!("Installed {}", dirs.installed_bundle().display());
    println!("Linked {} -> {}", dirs.launcher().display(), launcher_target.display());
    println!("Linked {} -> {}", dirs.cargo_binary().display(), launcher_target.display());
}

fn link_launcher(link: impl AsRef<Path>, target: impl AsRef<Path>) {
    let link = link.as_ref();
    let target = target.as_ref();
    let _ = fs::remove_file(link);
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent).expect("failed to create launcher link directory");
    }
    std::os::unix::fs::symlink(target, link).expect("failed to create launcher symlink");
}

fn make_executable(path: impl AsRef<Path>) {
    let path = path.as_ref();
    let mut permissions =
        fs::metadata(path).expect("failed to read launcher metadata").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).expect("failed to set launcher executable permission");
}

fn run_command(command: &mut Command, label: impl AsRef<str>) {
    let label = label.as_ref();
    let status = command.status().expect("failed to spawn command");
    assert!(status.success(), "command `{label}` failed with status {status}");
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let base = std::env::temp_dir();
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock is before the UNIX epoch")
            .as_nanos();

        for suffix in 0..10_000u32 {
            let path = base.join(format!("arbor-xtask-{pid}-{nanos}-{suffix}"));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {},
                Err(error) => {
                    panic!("failed to create temporary directory `{}`: {error}", path.display())
                },
            }
        }

        panic!("failed to create unique temporary directory under `{}`", base.display());
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

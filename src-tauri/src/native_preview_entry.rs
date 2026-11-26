//! Entry, profile and resident checks shared by the signed native roles.
//!
//! Both the desktop entry and the owner include this module; each uses a
//! different subset, so unused items are expected per binary.
#![allow(dead_code)]

use anyhow::{ensure, Context};
use std::{
    ffi::{OsStr, OsString},
    fs::{OpenOptions, TryLockError},
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Bundle identifier; its platform data directory is shared with the Svelte host.
const APP_IDENTIFIER: &str = "dev.aitools.desktop";
const OWNER_LOCK: &str = "native-owner.lock";
const OWNER_PID: &str = "native-owner.pid";

/// How the signed desktop executable dispatches its arguments (SPEC-016-R7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    UserOwner,
    Preview,
    FullLauncher,
    Svelte,
}

pub(crate) fn route(args: &[OsString]) -> Route {
    match args {
        [] => Route::UserOwner,
        [flag] if flag == "--native-preview" => Route::Preview,
        [flag] if flag == "--full-launcher" => Route::FullLauncher,
        _ => Route::Svelte,
    }
}

static USER_PROFILE: OnceLock<()> = OnceLock::new();

/// Selects the ordinary user profile for this owner process and its successors.
pub(crate) fn use_user_profile() {
    let _ = USER_PROFILE.set(());
}

pub(crate) fn is_user() -> bool {
    USER_PROFILE.get().is_some()
}

pub(crate) fn profile() -> anyhow::Result<PathBuf> {
    let home = std::env::var_os("HOME").context("native owner needs HOME")?;
    if is_user() {
        return user_home(Path::new(&home));
    }
    let fixed =
        std::env::var_os("CFFIXED_USER_HOME").context("native preview needs CFFIXED_USER_HOME")?;
    isolated_home(Path::new(&home), &fixed)
}

fn isolated_home(home: &Path, fixed: &OsStr) -> anyhow::Result<PathBuf> {
    ensure!(
        home.is_absolute() && home.as_os_str() == fixed,
        "native preview home must be absolute and match CFFIXED_USER_HOME"
    );
    let canonical = home.canonicalize()?;
    ensure!(
        canonical == home
            && home
                .join(".aitools-transient-fixture")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file()),
        "native preview needs a marked, canonical isolated home"
    );
    Ok(canonical)
}

/// The ordinary profile: absolute, canonical, existing. No marker is read or written.
pub(crate) fn user_home(home: &Path) -> anyhow::Result<PathBuf> {
    ensure!(home.is_absolute(), "user HOME must be absolute");
    let canonical = home.canonicalize()?;
    ensure!(
        canonical == home && canonical.is_dir(),
        "user HOME must be a canonical directory"
    );
    Ok(canonical)
}

/// The bundled owner, if this executable sits in a complete native bundle.
pub(crate) fn bundled_user_owner() -> Option<PathBuf> {
    user_home(Path::new(&std::env::var_os("HOME")?)).ok()?;
    let macos = macos_dir().ok()?;
    sibling(&macos, "aitools-native-worker").ok()?;
    sibling(&macos, "aitools-native-owner").ok()
}

fn app_data(home: &Path) -> PathBuf {
    home.join("Library/Application Support")
        .join(APP_IDENTIFIER)
}

/// Holds the per-user resident lock. The initial owner returns `false` when
/// another owner already holds it. A successor waits in the background for
/// its incumbent to exit, then keeps the lock for its own lifetime.
pub(crate) fn hold_owner_lock(home: &Path, initial: bool) -> anyhow::Result<bool> {
    let dir = app_data(home);
    std::fs::create_dir_all(&dir)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(OWNER_LOCK))?;
    if initial {
        match file.try_lock() {
            Ok(()) => std::mem::forget(file),
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    } else {
        std::thread::Builder::new()
            .name("native-owner-lock".into())
            .spawn(move || {
                if file.lock().is_ok() {
                    std::mem::forget(file);
                }
            })?;
    }
    Ok(true)
}

/// Records this owner for a verified full-launcher Quit.
pub(crate) fn record_owner_pid(home: &Path) -> anyhow::Result<()> {
    let dir = app_data(home);
    std::fs::create_dir_all(&dir)?;
    let pid = std::process::id();
    let staged = dir.join(format!("{OWNER_PID}.{pid}"));
    std::fs::write(&staged, pid.to_string())?;
    std::fs::rename(staged, dir.join(OWNER_PID))?;
    Ok(())
}

pub(crate) fn macos_dir() -> anyhow::Result<PathBuf> {
    let executable = std::env::current_exe()?.canonicalize()?;
    let macos = executable
        .parent()
        .context("missing executable directory")?;
    let contents = macos.parent().context("missing app Contents")?;
    ensure!(
        macos.file_name() == Some(OsStr::new("MacOS"))
            && contents.file_name() == Some(OsStr::new("Contents"))
            && contents.join("Info.plist").is_file(),
        "native preview must run from the local app bundle"
    );
    Ok(macos.to_owned())
}

pub(crate) fn sibling(dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let path = dir.join(name);
    ensure!(
        path.symlink_metadata().is_ok_and(|m| m.is_file()),
        "packaged native helper is missing"
    );
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_016_signed_native_preview_requires_isolated_profile() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        assert!(isolated_home(&root, root.as_os_str()).is_err());
        std::fs::write(root.join(".aitools-transient-fixture"), "")?;
        assert_eq!(isolated_home(&root, root.as_os_str())?, root);
        assert!(isolated_home(&root, OsStr::new("/not-the-same-home")).is_err());
        assert!(isolated_home(Path::new("relative"), OsStr::new("relative")).is_err());
        Ok(())
    }

    #[test]
    fn spec_016_r7_entry_routes_default_to_native_owner() {
        let args = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(route(&args(&[])), Route::UserOwner);
        assert_eq!(route(&args(&["--native-preview"])), Route::Preview);
        assert_eq!(route(&args(&["--full-launcher"])), Route::FullLauncher);
        assert_eq!(route(&args(&["--full-launcher", "x"])), Route::Svelte);
        assert_eq!(route(&args(&["--native-preview", "x"])), Route::Svelte);
        assert_eq!(route(&args(&["-psn_0_1"])), Route::Svelte);
    }

    #[test]
    fn spec_016_r7_user_profile_requires_canonical_home() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        assert_eq!(user_home(&root)?, root);
        assert!(!root.join(".aitools-transient-fixture").exists());
        assert!(user_home(Path::new("relative")).is_err());
        assert!(user_home(&root.join("missing")).is_err());
        let link = root.join("link");
        std::os::unix::fs::symlink(&root, &link)?;
        assert!(user_home(&link).is_err());
        Ok(())
    }

    #[test]
    fn spec_016_r7_single_resident_lock_rejects_second_owner() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        assert!(hold_owner_lock(&root, true)?);
        assert!(!hold_owner_lock(&root, true)?);
        record_owner_pid(&root)?;
        let pid = std::fs::read_to_string(app_data(&root).join(OWNER_PID))?;
        assert_eq!(pid, std::process::id().to_string());
        Ok(())
    }
}

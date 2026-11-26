//! On-demand full Svelte launcher started by the macOS native owner (SPEC-016-R7).

use std::{
    fs::{OpenOptions, TryLockError},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Manager, Runtime};

const APP_IDENTIFIER: &str = "dev.aitools.desktop";
const POLL: Duration = Duration::from_millis(400);
const SHOW_DEADLINE: Duration = Duration::from_secs(10);
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// The launcher is idle once its main window is hidden and no guest or DSH window remains.
pub(crate) fn is_idle<S: AsRef<str>>(main_visible: Option<bool>, labels: &[S]) -> bool {
    main_visible != Some(true)
        && !labels.iter().any(|label| {
            let label = label.as_ref();
            label.starts_with("plugin-") || label == "dsh"
        })
}

/// Keeps one full launcher per user. A previous instance that is still
/// retiring gets a short grace period before this one gives up.
pub(crate) fn acquire_instance() -> anyhow::Result<bool> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Ok(true);
    };
    let dir = home
        .join("Library/Application Support")
        .join(APP_IDENTIFIER);
    std::fs::create_dir_all(&dir)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("full-launcher.lock"))?;
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => {
                std::mem::forget(file);
                return Ok(true);
            }
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

/// Exits the on-demand host after use, so it never counts toward idle RSS.
pub(crate) fn watch_idle<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    let started = Instant::now();
    let spawned = std::thread::Builder::new()
        .name("full-launcher-idle".into())
        .spawn(move || {
            let mut shown = false;
            loop {
                std::thread::sleep(POLL);
                let visible = app
                    .get_webview_window("main")
                    .map(|window| window.is_visible().unwrap_or(false));
                shown |= visible == Some(true);
                let labels: Vec<String> = app.webview_windows().into_keys().collect();
                if (shown || started.elapsed() > SHOW_DEADLINE) && is_idle(visible, &labels) {
                    app.exit(0);
                    return;
                }
            }
        });
    if spawned.is_err() {
        tracing::warn!("full launcher idle watcher unavailable");
    }
}

/// Ends the recorded native owner, only if it is this bundle's owner executable.
pub(crate) fn quit_native_owner<R: Runtime>(app: &AppHandle<R>) {
    let (Ok(dir), Some(expected)) = (app.path().app_data_dir(), bundled_owner()) else {
        return;
    };
    let outcome = quit_recorded_owner(&dir.join("native-owner.pid"), &expected);
    tracing::info!(?outcome, "tray quit native owner");
}

#[derive(Debug, PartialEq, Eq)]
enum QuitOutcome {
    NoRecord,
    NotOwner,
    Signalled,
}

/// Signals the PID in `pid_file` only when its executable is exactly `expected`.
fn quit_recorded_owner(pid_file: &Path, expected: &Path) -> QuitOutcome {
    let Some(pid) = std::fs::read_to_string(pid_file)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
        .filter(|pid| *pid > 1)
    else {
        return QuitOutcome::NoRecord;
    };
    if owner_executable(pid).is_none_or(|path| path != expected) {
        return QuitOutcome::NotOwner;
    }
    let _ = Command::new("/bin/kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    QuitOutcome::Signalled
}

fn bundled_owner() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.parent()?
        .join("aitools-native-owner")
        .canonicalize()
        .ok()
}

fn owner_executable(pid: u32) -> Option<PathBuf> {
    let output = Command::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .output()
        .ok()?;
    let path = String::from_utf8(output.stdout).ok()?;
    PathBuf::from(path.trim()).canonicalize().ok()
}

#[cfg(test)]
mod tests {
    use super::{is_idle, quit_recorded_owner, QuitOutcome};
    use std::{process::Command, time::Duration};

    fn wait_exit(child: &mut std::process::Child) -> Option<std::process::ExitStatus> {
        for _ in 0..50 {
            if let Some(status) = child.try_wait().unwrap() {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        None
    }

    /// Tray Quit ends a recorded owner only when its executable is the bundled owner.
    /// Uses this test's own child processes only.
    #[cfg(target_os = "macos")]
    #[test]
    fn spec_016_r7_tray_quit_signals_only_the_verified_owner() {
        use std::os::unix::process::ExitStatusExt;
        let dir = tempfile::tempdir().unwrap();
        let owner = dir.path().join("aitools-native-owner");
        std::fs::copy("/bin/sleep", &owner).unwrap();
        // A copied platform binary keeps a stale signature and is SIGKILLed at exec.
        let signed = Command::new("/usr/bin/codesign")
            .args(["-f", "-s", "-"])
            .arg(&owner)
            .output()
            .unwrap();
        assert!(signed.status.success(), "{signed:?}");
        let owner = owner.canonicalize().unwrap();
        let pid_file = dir.path().join("native-owner.pid");

        assert_eq!(
            quit_recorded_owner(&pid_file, &owner),
            QuitOutcome::NoRecord
        );
        for junk in ["", "abc", "1", "0", "-5"] {
            std::fs::write(&pid_file, junk).unwrap();
            assert_eq!(
                quit_recorded_owner(&pid_file, &owner),
                QuitOutcome::NoRecord,
                "{junk:?}"
            );
        }

        let mut stranger = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        std::fs::write(&pid_file, stranger.id().to_string()).unwrap();
        assert_eq!(
            quit_recorded_owner(&pid_file, &owner),
            QuitOutcome::NotOwner
        );
        assert!(
            stranger.try_wait().unwrap().is_none(),
            "a different executable must survive"
        );
        stranger.kill().unwrap();
        let _ = stranger.wait();

        let mut resident = Command::new(&owner).arg("30").spawn().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            resident.try_wait().unwrap().is_none(),
            "fixture owner must be running"
        );
        std::fs::write(&pid_file, format!("{}\n", resident.id())).unwrap();
        assert_eq!(
            quit_recorded_owner(&pid_file, &owner),
            QuitOutcome::Signalled
        );
        let status = wait_exit(&mut resident).expect("verified owner must exit after SIGTERM");
        assert_eq!(status.signal(), Some(15));

        // The recorded PID is gone; a stale file is a no-op, not an error.
        assert_eq!(
            quit_recorded_owner(&pid_file, &owner),
            QuitOutcome::NotOwner
        );
    }

    #[test]
    fn spec_016_r7_full_launcher_exits_when_hidden_without_guests() {
        assert!(!is_idle(Some(true), &["main"]));
        assert!(is_idle(Some(false), &["main"]));
        assert!(is_idle(None, &[] as &[&str]));
        assert!(!is_idle(Some(false), &["main", "plugin-todo-legacy"]));
        assert!(!is_idle(Some(false), &["main", "dsh"]));
        assert!(is_idle(Some(false), &["main", "settings"]));
    }
}

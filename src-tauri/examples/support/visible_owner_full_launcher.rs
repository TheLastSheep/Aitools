//! Empty-editor Return starts the on-demand full launcher (SPEC-016-R7).

use objc2_app_kit::{NSTextInputClient, NSTextView};

use super::Owner;

/// Whether this owner serves the ordinary user profile rather than a fixture.
pub(super) fn user_profile() -> bool {
    #[cfg(feature = "native-preview")]
    {
        crate::native_preview_entry::is_user()
    }
    #[cfg(not(feature = "native-preview"))]
    {
        false
    }
}

/// SPEC-016-R7: publish this owner's PID for tray Quit once it holds the chord.
/// Initial owners call this after taking the resident lock; successors only
/// after their commit arrives, so Quit never targets an uncommitted process.
pub(super) fn record_committed_owner() -> anyhow::Result<()> {
    #[cfg(feature = "native-preview")]
    if user_profile() {
        let home = crate::native_preview_entry::profile()?;
        crate::native_preview_entry::record_owner_pid(&home)?;
    }
    Ok(())
}

fn requests_full_launcher(user: bool, editor_len: usize, marked: bool) -> bool {
    user && editor_len == 0 && !marked
}

impl Owner {
    /// Call only after list sessions declined the Return.
    pub(super) fn open_full_launcher(&self, editor: &NSTextView) -> bool {
        if !requests_full_launcher(
            user_profile(),
            editor.string().length(),
            editor.hasMarkedText(),
        ) {
            return false;
        }
        match spawn() {
            Ok(()) => {
                self.emit(format_args!("full-launcher"));
                self.hide();
                true
            }
            Err(error) => {
                eprintln!("Full launcher unavailable: {error:#}");
                false
            }
        }
    }
}

#[cfg(feature = "native-preview")]
fn spawn() -> anyhow::Result<()> {
    use std::process::{Command, Stdio};
    let macos = crate::native_preview_entry::macos_dir()?;
    let desktop = crate::native_preview_entry::sibling(&macos, "aitools-desktop")?;
    let mut child = Command::new(desktop)
        .arg("--full-launcher")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    // Reap off the AppKit thread; the host decides its own lifetime.
    std::thread::Builder::new()
        .name("full-launcher-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(())
}

#[cfg(not(feature = "native-preview"))]
fn spawn() -> anyhow::Result<()> {
    anyhow::bail!("full launcher requires the native bundle")
}

#[cfg(test)]
mod tests {
    use super::requests_full_launcher;

    #[test]
    fn spec_016_r7_empty_return_requests_full_launcher() {
        assert!(requests_full_launcher(true, 0, false));
        assert!(!requests_full_launcher(true, 1, false));
        assert!(!requests_full_launcher(true, 0, true));
        assert!(!requests_full_launcher(false, 0, false));
    }
}

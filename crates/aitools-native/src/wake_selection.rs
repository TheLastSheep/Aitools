//! Pre-activation text selection without clipboard access.

/// Why the native selection reader could not inspect the focused control.
/// Contains no user-provided data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WakeSelectionError {
    #[error("foreground application unavailable")]
    NoForeground,
    #[error("accessibility not trusted")]
    NotTrusted,
    #[error("accessibility application unavailable")]
    Application,
    #[error("accessibility focused element unavailable or timed out")]
    FocusedElement,
    #[error("accessibility selection is not supported on this platform")]
    Unsupported,
}

/// Reads the current foreground AX selection without inspecting the pasteboard.
/// Blank or oversized text is not returned, and no user text is written to traces.
///
/// # Errors
/// Reports that the platform, Accessibility permission or foreground control is unavailable.
pub fn capture_wake_selection(
    trace_id: &str,
    max_bytes: usize,
) -> Result<Option<String>, WakeSelectionError> {
    let _span =
        tracing::info_span!("pre_focus_selection", %trace_id, plugin_id = "system-launcher")
            .entered();
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;

        let pid = objc2::rc::autoreleasepool(|_| {
            let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
            (app.processIdentifier() > 0).then(|| app.processIdentifier())
        })
        .ok_or(WakeSelectionError::NoForeground)?;
        let selection = crate::macos_ax_snapshot::read_selected_text(pid, max_bytes)?;
        Ok(bounded_wake_selection(selection, max_bytes))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = max_bytes;
        Err(WakeSelectionError::Unsupported)
    }
}

#[cfg(any(target_os = "macos", test))]
fn bounded_wake_selection(selection: Option<String>, max_bytes: usize) -> Option<String> {
    selection.filter(|text| text.len() <= max_bytes && !text.trim().is_empty())
}

#[cfg(test)]
#[test]
fn spec_001_r1a_selection_only_returns_bounded_ax_text() {
    for (selection, expected) in [
        (None, None),
        (Some(" \t"), None),
        (Some("界a"), Some("界a")),
        (Some("界ab"), None),
    ] {
        assert_eq!(
            bounded_wake_selection(selection.map(str::to_owned), 4).as_deref(),
            expected
        );
    }
}

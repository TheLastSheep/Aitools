//! Pointer-aware policy for hiding a desktop launcher on focus loss (`SPEC-016-R3`).

/// Action to take when launcher focus or a pending external pointer gesture changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusLossAction {
    /// A window guard or newer focus event owns the decision.
    LeaveUnchanged,
    /// The launcher can hide immediately.
    Hide,
    /// An external pointer gesture is still in progress.
    AwaitRelease,
    /// Keep a visible launcher and return focus to it after the drop.
    Refocus,
}

/// Defers blur only for a possible drag starting outside the launcher.
#[must_use]
pub fn on_focus_loss(can_hide: bool, external_primary_press: bool) -> FocusLossAction {
    match (can_hide, external_primary_press) {
        (false, _) => FocusLossAction::LeaveUnchanged,
        (true, true) => FocusLossAction::AwaitRelease,
        (true, false) => FocusLossAction::Hide,
    }
}

/// Finishes a deferred blur if the launcher remains visible, unfocused and unguarded.
/// A timeout is represented by `released_inside == false`.
#[must_use]
pub fn finish_deferred_blur(can_resolve: bool, released_inside: bool) -> FocusLossAction {
    match (can_resolve, released_inside) {
        (false, _) => FocusLossAction::LeaveUnchanged,
        (true, true) => FocusLossAction::Refocus,
        (true, false) => FocusLossAction::Hide,
    }
}

/// Reports the global primary-button state without installing an input hook on macOS.
#[cfg(target_os = "macos")]
#[must_use]
pub fn primary_button_down() -> bool {
    objc2_app_kit::NSEvent::pressedMouseButtons() & 1 != 0
}

/// Returns whether the mouse pointer is over the native window frame on the main thread.
/// Returns `None` if the AppKit view is unavailable. Comparing AppKit coordinates on both
/// sides avoids mixing native points with display-dependent Tauri pixel coordinates.
#[cfg(target_os = "macos")]
#[must_use]
pub fn pointer_inside_appkit_window(
    window: &impl raw_window_handle::HasWindowHandle,
) -> Option<bool> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSView};
    use raw_window_handle::RawWindowHandle;

    let _main_thread = MainThreadMarker::new()?;
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // SAFETY: An AppKit window handle points to a live NSView for the borrow of `window`.
    // This reference is not retained or sent off the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let frame = view.window()?.frame();
    let point = NSEvent::mouseLocation();
    Some(
        point.x >= frame.origin.x
            && point.x < frame.origin.x + frame.size.width
            && point.y >= frame.origin.y
            && point.y < frame.origin.y + frame.size.height,
    )
}

#[cfg(test)]
mod tests {
    use super::{finish_deferred_blur, on_focus_loss, FocusLossAction};

    #[test]
    fn spec_016_r3_external_pointer_drag_defers_blur_and_respects_guards() {
        assert_eq!(on_focus_loss(true, true), FocusLossAction::AwaitRelease);
        assert_eq!(on_focus_loss(true, false), FocusLossAction::Hide);
        assert_eq!(on_focus_loss(false, true), FocusLossAction::LeaveUnchanged);
        assert_eq!(finish_deferred_blur(true, true), FocusLossAction::Refocus);
        assert_eq!(finish_deferred_blur(true, false), FocusLossAction::Hide);
        assert_eq!(
            finish_deferred_blur(false, true),
            FocusLossAction::LeaveUnchanged
        );
    }
}

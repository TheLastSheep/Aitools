//! macOS launcher presentation through one AppKit window order operation.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSView};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Attempts to show and activate an eligible launcher window on the main thread.
/// Returns `false` without changing its state if the caller must use its fallback.
#[must_use]
pub fn present_launcher_appkit(window: &impl HasWindowHandle) -> bool {
    try_present(window).is_some()
}

fn try_present(window: &impl HasWindowHandle) -> Option<()> {
    let main = MainThreadMarker::new()?;
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // SAFETY: The borrowed AppKit handle identifies a live NSView. It is used only
    // inside its borrow and after checking that this call runs on the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let window = view.window()?;
    let app = NSApplication::sharedApplication(main);
    if !window.canBecomeKeyWindow() || window.isMiniaturized() || app.isHidden() {
        return None;
    }
    window.makeKeyAndOrderFront(None);
    // Match Tao's explicit activation semantics for the supported macOS range.
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    Some(())
}

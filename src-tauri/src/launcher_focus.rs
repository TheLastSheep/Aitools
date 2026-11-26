//! Bridge from Tauri window events to the native launcher focus policy.

use aitools_native::launcher_focus::{on_focus_loss, FocusLossAction};
use tauri::{Manager, Runtime, WebviewWindow, WindowEvent};
use tauri_plugin_aitools::AitoolsState;

use crate::should_auto_hide_on_focus_loss;

#[cfg(target_os = "macos")]
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
use aitools_native::launcher_focus::{
    finish_deferred_blur, pointer_inside_appkit_window, primary_button_down,
};

#[cfg(target_os = "macos")]
use aitools_native::launcher_presentation::present_launcher_appkit;

pub(crate) fn present_launcher<R: Runtime>(window: &WebviewWindow<R>) {
    #[cfg(target_os = "macos")]
    if present_launcher_appkit(window) {
        let _ = window.as_ref().set_focus();
        return;
    }

    let _ = window.show();
    focus_launcher_input(window);
}

/// A key outer window need not route keyboard events to the launcher WebView.
pub(crate) fn focus_launcher_input<R: Runtime>(window: &WebviewWindow<R>) {
    let _ = window.set_focus();
    let _ = window.as_ref().set_focus();
}

pub(crate) fn watch<R: Runtime>(window: &WebviewWindow<R>) {
    let app = window.app_handle().clone();
    #[cfg(target_os = "macos")]
    let revision = Arc::new(AtomicU64::new(0));

    window.on_window_event(move |event| {
        let WindowEvent::Focused(focused) = event else {
            return;
        };
        #[cfg(target_os = "macos")]
        let current = revision.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if *focused {
            return;
        }
        let state = app.try_state::<AitoolsState>();
        if !should_auto_hide_on_focus_loss(state.as_deref()) {
            return;
        }
        let Some(window) = app.get_webview_window("main") else {
            return;
        };
        #[cfg(target_os = "macos")]
        let external_press =
            primary_button_down() && pointer_inside_appkit_window(&window) == Some(false);
        #[cfg(not(target_os = "macos"))]
        let external_press = false;
        match on_focus_loss(true, external_press) {
            FocusLossAction::Hide => {
                let _ = window.hide();
            }
            #[cfg(target_os = "macos")]
            FocusLossAction::AwaitRelease => {
                defer_until_release(window, Arc::clone(&revision), current);
            }
            _ => {}
        }
    });
}

#[cfg(target_os = "macos")]
fn defer_until_release<R: Runtime>(
    window: WebviewWindow<R>,
    revision: Arc<AtomicU64>,
    current: u64,
) {
    const POLL_INTERVAL: Duration = Duration::from_millis(16);
    const MAX_DEFER: Duration = Duration::from_secs(15);

    tauri::async_runtime::spawn(async move {
        let start = Instant::now();
        let released = loop {
            if revision.load(Ordering::Relaxed) != current {
                return;
            }
            if !primary_button_down() {
                break true;
            }
            if start.elapsed() >= MAX_DEFER {
                break false;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        };
        // Let AppKit deliver any queued native drop before applying the delayed blur.
        if released {
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        let target = window.clone();
        let _ = window.run_on_main_thread(move || {
            if revision.load(Ordering::Relaxed) != current {
                return;
            }
            let state = target.try_state::<AitoolsState>();
            let can_resolve = target.is_visible().unwrap_or(false)
                && !target.is_focused().unwrap_or(true)
                && should_auto_hide_on_focus_loss(state.as_deref());
            let released_inside = released && pointer_inside_appkit_window(&target) == Some(true);
            match finish_deferred_blur(can_resolve, released_inside) {
                FocusLossAction::Hide => {
                    let _ = target.hide();
                }
                FocusLossAction::Refocus => {
                    focus_launcher_input(&target);
                }
                _ => {}
            }
        });
    });
}

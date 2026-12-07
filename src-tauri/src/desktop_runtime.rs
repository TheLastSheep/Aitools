//! Desktop lifecycle, runtime composition and graceful shutdown.

use aitools_native::vibrancy::apply_hud_vibrancy;
use aitools_telemetry::{TelemetryConfig, TelemetryHandle};
use anyhow::Context;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, RunEvent, Runtime};
use tauri_plugin_aitools::AitoolsState;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use super::{
    handle_wake_hotkey, index_startup_sources, launcher_focus, open_or_focus_dsh_window,
    resolve_builtin_plugins_dir, wake_channel,
};

fn handle_dsh_hotkey<R: Runtime>(app: &AppHandle<R>) {
    open_or_focus_dsh_window(app);
}

fn shutdown_and_flush<R: Runtime>(app_handle: &AppHandle<R>) {
    if let Some(st) = app_handle.try_state::<AitoolsState>() {
        st.sessions.shutdown_all();
        if let Some(ref telemetry) = st.telemetry {
            let _ = telemetry.flush();
        }
    }
}

/// Configures and launches the Tauri v2 desktop application.
///
/// # Errors
///
/// Returns an error if initializing [`AitoolsState`] or starting the Tauri runtime fails.
pub fn run() -> anyhow::Result<()> {
    run_with_ready(
        None::<fn(&AppHandle<tauri::Wry>)>,
        StartupWindows::Configured,
        false,
    )
}

/// Runs the on-demand Svelte launcher for the macOS native owner (`SPEC-016-R7`).
/// It leaves the wake chord to the owner and exits once hidden and idle.
///
/// # Errors
///
/// Returns an error if the instance lock or desktop initialization fails.
pub fn run_full_launcher() -> anyhow::Result<()> {
    if !super::full_launcher::acquire_instance()? {
        return Ok(());
    }
    run_with_ready(
        None::<fn(&AppHandle<tauri::Wry>)>,
        StartupWindows::Configured,
        true,
    )
}

/// Runs the full desktop setup for the unbundled transient-host control.
///
/// # Errors
/// Returns an error during desktop initialization, before calling `ready`.
#[cfg(all(target_os = "macos", feature = "transient-host-experiment"))]
#[doc(hidden)]
pub fn run_transient_host(
    ready: impl FnOnce(&AppHandle<tauri::Wry>) + 'static,
) -> anyhow::Result<()> {
    run_with_ready(Some(ready), StartupWindows::Configured, false)
}

/// Starts an unbundled companion control without configured WebViews.
///
/// # Errors
/// Returns an error if desktop initialization fails.
#[cfg(all(target_os = "macos", feature = "transient-host-experiment"))]
#[doc(hidden)]
pub fn run_transient_companion_host(
    ready: impl FnOnce(&AppHandle<tauri::Wry>) + 'static,
) -> anyhow::Result<()> {
    run_with_ready(Some(ready), StartupWindows::None, false)
}

#[derive(Clone, Copy)]
enum StartupWindows {
    Configured,
    #[cfg(all(target_os = "macos", feature = "transient-host-experiment"))]
    None,
}

fn desktop_context(windows: StartupWindows) -> tauri::Context<tauri::Wry> {
    let context = tauri::generate_context!();
    match windows {
        StartupWindows::Configured => context,
        #[cfg(all(target_os = "macos", feature = "transient-host-experiment"))]
        StartupWindows::None => {
            let mut context = context;
            context.config_mut().app.windows.clear();
            context
        }
    }
}

fn run_with_ready(
    mut ready: Option<impl FnOnce(&AppHandle<tauri::Wry>) + 'static>,
    windows: StartupWindows,
    full: bool,
) -> anyhow::Result<()> {
    let interactive = ready.is_none();
    // SPEC-016-R7: the native owner keeps the chords while the full launcher runs.
    let register_shortcuts = interactive && !full;
    let wake_shortcut = Shortcut::new(Some(Modifiers::ALT), Code::Space);
    let dsh_shortcut = Shortcut::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::KeyD);

    let app = tauri::Builder::default()
        .manage(wake_channel::WakeChannel::default())
        .plugin(tauri_plugin_aitools::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if !interactive || event.state() != ShortcutState::Pressed {
                        return;
                    }
                    if shortcut == &wake_shortcut {
                        handle_wake_hotkey(app);
                    } else if shortcut == &dsh_shortcut {
                        handle_dsh_hotkey(app);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            wake_channel::register_wake_channel,
            super::hide_main_window,
            super::set_focus_hide_suppressed,
            super::resize_main_window,
        ])
        .setup(move |app| {
            // SPEC-016-R1: persist logs, LMDB, and icon cache under platform `app_data_dir()` instead of temp_dir.
            let app_data = app
                .path()
                .app_data_dir()
                .context("failed to resolve platform app_data_dir")?;
            let log_dir = app_data.join("logs");
            let db_dir = app_data.join("lmdb");
            let icon_cache_dir = app_data.join("icon-cache");
            std::fs::create_dir_all(&log_dir)?;
            std::fs::create_dir_all(&db_dir)?;
            std::fs::create_dir_all(&icon_cache_dir)?;

            // SPEC-000: initialize aitools-telemetry first.
            let telemetry: Option<std::sync::Arc<TelemetryHandle>> =
                aitools_telemetry::init(TelemetryConfig::new(log_dir))
                    .ok()
                    .or_else(|| aitools_telemetry::global().ok());

            let state = AitoolsState::open(&db_dir, telemetry, &[]).with_context(|| {
                format!("failed to initialize AitoolsState at {}", db_dir.display())
            })?;
            state.mounts.set_icon_cache_dir(&icon_cache_dir);
            state.attach_app_handle(app.handle().clone());
            // SPEC-028: default off; only `AITOOLS_ERROR_TELEMETRY=1` opens the local spool.
            if let Some(errors) =
                aitools_telemetry::errors::init_from_env(app_data.join("error-reports"))
            {
                state.sessions.set_error_telemetry(errors);
            }

            let resource_dir = app.path().resource_dir().ok();
            let builtin_dir = resolve_builtin_plugins_dir(resource_dir.as_deref());
            let ztools_dir = app
                .path()
                .home_dir()
                .ok()
                .map(|home| home.join(".aitools").join("plugins").join("ztools"));
            let summary =
                index_startup_sources(&state, builtin_dir.as_deref(), ztools_dir.as_deref());
            tracing::info!(
                apps_indexed = summary.apps_indexed,
                plugins_indexed = summary.plugins_indexed,
                plugin_features_indexed = summary.plugin_features_indexed,
                "aitools desktop startup indexing complete"
            );
            if let Some(ref telemetry) = state.telemetry {
                let _ = telemetry.flush();
            }
            app.manage(state);

            if let Some(main_win) = app.get_webview_window("main") {
                if let Err(err) = apply_hud_vibrancy(&main_win) {
                    tracing::warn!(error = %err, "HUD vibrancy unavailable on this host");
                }
                launcher_focus::watch(&main_win);
            }

            let show_item = MenuItemBuilder::with_id("tray-show", "Show Launcher").build(app)?;
            let dsh_item =
                MenuItemBuilder::with_id("tray-dsh", "Developer Harness (DSH)").build(app)?;
            let quit_item = MenuItemBuilder::with_id("tray-quit", "Quit aitools").build(app)?;
            let tray_menu = MenuBuilder::new(app)
                .items(&[&show_item, &dsh_item, &quit_item])
                .build()?;
            let mut tray_builder = TrayIconBuilder::with_id("aitools-tray")
                .menu(&tray_menu)
                .tooltip("aitools")
                .on_menu_event(move |app_handle, event| match event.id().as_ref() {
                    "tray-show" if interactive => handle_wake_hotkey(app_handle),
                    "tray-dsh" if interactive => open_or_focus_dsh_window(app_handle),
                    "tray-quit" => {
                        if full {
                            super::full_launcher::quit_native_owner(app_handle);
                        }
                        shutdown_and_flush(app_handle);
                        app_handle.exit(0);
                    }
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;

            if register_shortcuts {
                if let Err(err) = app.global_shortcut().register(wake_shortcut) {
                    tracing::warn!(error = %err, "failed to register wake shortcut");
                }
                if let Err(err) = app.global_shortcut().register(dsh_shortcut) {
                    tracing::warn!(error = %err, "failed to register DSH shortcut");
                }
            }
            Ok(())
        })
        .build(desktop_context(windows))
        .context("error while building aitools desktop shell")?;

    app.run(move |app_handle, event| match event {
        RunEvent::Ready => {
            if let Some(callback) = ready.take() {
                callback(app_handle);
            }
            if full {
                handle_wake_hotkey(app_handle);
                super::full_launcher::watch_idle(app_handle);
            }
        }
        RunEvent::Exit => shutdown_and_flush(app_handle),
        #[cfg(all(target_os = "macos", feature = "transient-host-experiment"))]
        RunEvent::ExitRequested {
            code: None, api, ..
        } if matches!(windows, StartupWindows::None) => {
            // The child controller, not the destruction of the last guest,
            // owns this companion fixture's lifetime.
            api.prevent_exit();
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows,
            ..
        } if interactive && !has_visible_windows => {
            handle_wake_hotkey(app_handle);
        }
        _ => {}
    });

    Ok(())
}

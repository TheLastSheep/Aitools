//! `aitools-native` — Native OS hooks, hotkey edge detector, bounded app catalog,
//! pre-focus context capture, and OS Keychain credential storage (`SPEC-001`).
//!
//! Strictly adheres to `SPEC-000`: depends only on `aitools-telemetry` within the workspace.

pub mod app_catalog;
pub mod context;
/// Real display metrics and coordinate conversions (`SPEC-015-R6f`).
pub mod display;
/// Real system file icons (`SPEC-015-R6g`).
pub mod file_icon;
pub mod hotkey;
pub mod icon_analysis;
pub mod launcher_focus;
pub mod launcher_image;
/// Native presentation for the desktop launch surface.
#[cfg(target_os = "macos")]
pub mod launcher_presentation;
mod live_context;
#[cfg(target_os = "macos")]
pub mod macos_application_action;
#[cfg(target_os = "macos")]
mod macos_ax_snapshot;
#[cfg(target_os = "macos")]
mod macos_copied_files;
#[cfg(target_os = "macos")]
pub mod macos_launcher_paste;
pub mod secrets;
pub mod vibrancy;
mod wake_selection;

use thiserror::Error;

/// Errors returned by native OS integration primitives.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum NativeError {
    #[error("hotkey rejected: {0}")]
    HotkeyRejected(String),

    #[error("clipboard error: {0}")]
    Clipboard(String),

    #[error("catalog error: {0}")]
    Catalog(String),

    #[error("secret store error: {0}")]
    Secret(String),

    #[error("window error: {0}")]
    Window(String),
}

/// Convenience result alias for [`NativeError`].
pub type Result<T> = std::result::Result<T, NativeError>;

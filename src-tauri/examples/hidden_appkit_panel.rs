//! Unbundled control for hidden native window reuse with the real catalog.

#[cfg(target_os = "macos")]
#[path = "support/resident_catalog.rs"]
mod resident_catalog;

#[cfg(target_os = "macos")]
#[path = "support/hidden_appkit.rs"]
mod hidden_appkit;

#[cfg(target_os = "macos")]
#[path = "support/panel_text_layers.rs"]
mod panel_text_layers;

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1).peekable();
    let mode = args
        .peek()
        .and_then(|arg| arg.to_str())
        .and_then(hidden_appkit::PanelContent::from_flag);
    if mode.is_some() {
        args.next();
    }
    let mode = mode.unwrap_or(hidden_appkit::PanelContent::Controls);
    let roots = args.map(Into::into).collect();
    hidden_appkit::run(resident_catalog::ResidentCatalog::load(roots)?, mode)
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the hidden AppKit control requires macOS");
    std::process::exit(2);
}

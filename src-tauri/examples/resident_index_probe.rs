//! Measure the Carbon-only resident after loading the real catalog and search index.
//! Deliberately excludes Tauri, UI, icon decoding, session state and relay IPC.

#[cfg(target_os = "macos")]
#[path = "../../tests/native/macos/resident_hotkey_probe.rs"]
mod carbon;

#[cfg(target_os = "macos")]
#[path = "support/resident_catalog.rs"]
mod resident_catalog;

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    let roots = std::env::args_os().skip(1).map(Into::into).collect();
    let catalog = resident_catalog::ResidentCatalog::load(roots)?;
    println!(
        "{} apps, {} plugins, {} indexed features",
        catalog.app_count,
        catalog.plugin_count,
        catalog.index.len()
    );
    carbon::run()?;
    drop(catalog);
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the indexed resident probe requires macOS");
    std::process::exit(2);
}

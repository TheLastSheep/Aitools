#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(target_os = "macos", feature = "native-preview"))]
mod native_preview_entry;

fn main() -> anyhow::Result<()> {
    #[cfg(all(target_os = "macos", feature = "native-preview"))]
    {
        use native_preview_entry::Route;
        use std::os::unix::process::CommandExt;

        let args: Vec<_> = std::env::args_os().skip(1).collect();
        match native_preview_entry::route(&args) {
            Route::Preview => {
                let _ = native_preview_entry::profile()?;
                let owner = native_preview_entry::sibling(
                    &native_preview_entry::macos_dir()?,
                    "aitools-native-owner",
                )?;
                return Err(std::process::Command::new(owner)
                    .arg("--packaged-native-owner")
                    .exec()
                    .into());
            }
            // SPEC-016-R7: a complete bundle starts the native resident by default.
            Route::UserOwner => {
                if let Some(owner) = native_preview_entry::bundled_user_owner() {
                    return Err(std::process::Command::new(owner)
                        .arg("--user-native-owner")
                        .exec()
                        .into());
                }
            }
            Route::FullLauncher => return aitools_desktop_lib::run_full_launcher(),
            Route::Svelte => {}
        }
    }
    aitools_desktop_lib::run()
}

//! Local diagnostic invoked by tests/native/macos/ocr_preload_smoke.py.

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::path::PathBuf;

    use aitools_js_bridge::{PreloadExecutionMode, PreloadTier};
    use serde_json::json;
    use tauri_plugin_aitools::AitoolsState;

    let mut args = std::env::args_os().skip(1);
    let upstream =
        PathBuf::from(args.next().ok_or("missing upstream plugin root")?).canonicalize()?;
    let image = PathBuf::from(args.next().ok_or("missing synthetic image path")?).canonicalize()?;
    let port = args.next().ok_or("missing loopback port")?;
    let port: u16 = port.to_str().ok_or("invalid port")?.parse()?;
    if port == 0 || args.next().is_some() {
        return Err("invalid probe arguments".into());
    }
    let dir = tempfile::tempdir()?;
    let plugins = dir.path().join("plugins");
    std::fs::create_dir(&plugins)?;
    std::os::unix::fs::symlink(&upstream, plugins.join("ocr-new"))?;
    let state = AitoolsState::open(dir.path().join("db"), None, &[])?;
    let sessions = &state.sessions;
    sessions.set_execution_mode(PreloadExecutionMode::PureRustOnly);
    sessions.sync_plugins_directory(&plugins);
    if sessions.loaded_plugin("ocr-new").is_none() {
        return Err("ocr-new not indexed".into());
    }

    let invoke = |property: &str, args| {
        sessions
            .exec_sync_op(
                "ocr-new",
                "preload/invoke",
                json!({ "propPath": property, "args": args }),
                true,
            )
            .map_err(|error| {
                std::io::Error::other(format!(
                    "{property}: HTTP {}: {}",
                    error.status, error.message
                ))
            })
    };
    let data = invoke("services.readImageAsDataUrl", json!([image]))?;
    let result = invoke(
        "services.localHttpRecognize",
        json!([{
            "base64Url": data["dataUrl"], "language": "eng", "timeoutMs": 8000,
            "endpoint": format!("http://127.0.0.1:{port}/ocr"),
        }]),
    )?;
    let (runtime, _) = sessions.get_or_load_preload_session("ocr-new")?;
    if runtime.active_tier() != PreloadTier::QuickJsNodeCompat {
        return Err("OCR did not run in QuickJS".into());
    }
    if result != "NATIVE OCR SAMPLE 7342" {
        return Err("unexpected recognition result".into());
    }
    println!("PASS: QuickJS returned NATIVE OCR SAMPLE 7342 from the local OCR engine");
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    eprintln!("Use the macOS OCR smoke harness");
    std::process::exit(2);
}

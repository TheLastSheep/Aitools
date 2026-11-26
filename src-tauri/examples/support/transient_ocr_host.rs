//! Exercise a trusted upstream OCR page with synthetic input, never with the desktop clipboard.

use std::{
    fs::File,
    io::{Read, Write},
    num::NonZeroU16,
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context};
use serde_json::json;
use tauri::{AppHandle, Manager, WebviewWindow, Wry};
use tauri_plugin_aitools::{session::LaunchResult, AitoolsState};

const PLUGIN: &str = "ocr-new";
const LABEL: &str = "plugin-ocr-new";
const DEADLINE: Duration = Duration::from_secs(10);
const MAX_IMAGE_URL: usize = 1024 * 1024;
const TEXT: &str = "NATIVE OCR SAMPLE 7342";

#[derive(Clone, Copy)]
pub enum Input {
    Image,
    File,
}

impl Input {
    fn as_str(self) -> &'static str {
        match self {
            Self::Image => "img",
            Self::File => "files",
        }
    }
}

pub fn ready(app: &AppHandle<Wry>, home: &Path, port: NonZeroU16, input: Input) {
    tauri_plugin_aitools::hide_plugin_windows_for_fixture(app);
    let controller = app.clone();
    let home = home.to_owned();
    if let Err(error) = thread::Builder::new()
        .name("transient-ocr-fixture".into())
        .spawn(move || {
            let code = match exercise(&controller, &home, port, input) {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("Transient upstream OCR failed: {error:#}");
                    2
                }
            };
            controller.exit(code);
        })
    {
        eprintln!("Could not start OCR diagnostic: {error}");
        app.exit(2);
    }
}

fn exercise(
    app: &AppHandle<Wry>,
    home: &Path,
    port: NonZeroU16,
    input: Input,
) -> anyhow::Result<()> {
    ensure!(
        app.get_webview_window("main").is_none(),
        "unexpected launcher WebView"
    );
    let state = app.state::<AitoolsState>();
    ensure!(
        state.mounts.get_root(PLUGIN).is_some(),
        "trusted OCR distribution is not mounted"
    );
    let start = Instant::now();
    let trace = format!("transient-ocr-{}", std::process::id());
    let settings =
        state
            .sessions
            .launch_item("ocr-settings", PLUGIN, "OCR 设置", None, Some(&trace), None)?;
    check_window(settings)?;
    let window = app
        .get_webview_window(LABEL)
        .context("OCR guest not registered")?;
    ensure!(!window.is_visible()?, "OCR settings guest was presented");
    wait_js(&window, "Boolean(document.querySelector('.settings-panel select option[value=\"local-http\"]') && document.querySelector('input[placeholder=\"http://127.0.0.1:8765/ocr\"]'))", "upstream settings did not mount")?;
    let endpoint = format!("http://127.0.0.1:{port}/ocr");
    let endpoint_js = serde_json::to_string(&endpoint)?;
    let setup = format!(
        r#"(() => {{
        const engine = document.querySelector('.settings-panel select option[value="local-http"]')?.parentElement;
        const endpoint = document.querySelector('input[placeholder="http://127.0.0.1:8765/ocr"]');
        const toggle = Array.from(document.querySelectorAll('header button')).find(button => button.textContent.trim() === '设置');
        if (!engine || !endpoint || !toggle) return false;
        engine.value = 'local-http';
        engine.dispatchEvent(new Event('change', {{ bubbles: true }}));
        endpoint.value = {endpoint_js};
        endpoint.dispatchEvent(new Event('input', {{ bubbles: true }}));
        toggle.click();
        return true;
    }})()"#
    );
    ensure!(
        check_js(&window, &setup)?,
        "upstream settings controls disappeared"
    );
    let settings_applied = format!(
        r#"document.querySelector('.home-controls select')?.value === 'local-http'
        && localStorage.getItem('ocr-engine') === 'local-http'
        && localStorage.getItem('ocr-local-http-endpoint') === {endpoint_js}"#
    );
    wait_js(
        &window,
        &settings_applied,
        "upstream did not confirm the local-only engine and exact endpoint",
    )?;
    let ready_us = start.elapsed().as_micros();
    let entered = Instant::now();
    let launch = match input {
        Input::Image => {
            let data_url = read_synthetic_url(&home.join("ocr-synthetic-url.txt"))?;
            state.sessions.launch_ocr_image_fixture(&data_url, &trace)?
        }
        Input::File => {
            let path = home.join("ocr-synthetic.png");
            let path = path.to_str().context("non-UTF-8 OCR fixture path")?;
            state
                .sessions
                .launch_ocr_file_fixture(path.to_owned(), &trace)?
        }
    };
    check_window(launch)?;
    let exact = serde_json::to_string(TEXT)?;
    let result =
        format!(r#"document.querySelector('textarea[placeholder="识别结果"]')?.value === {exact}"#);
    wait_js(
        &window,
        &result,
        "exact OCR result did not reach the upstream textarea",
    )?;
    ensure!(!window.is_visible()?, "OCR image guest was presented");
    let recognition_us = entered.elapsed().as_micros();
    window.close()?;
    let closing = Instant::now();
    while app.get_webview_window(LABEL).is_some() {
        ensure!(closing.elapsed() < DEADLINE, "OCR guest did not close");
        thread::sleep(Duration::from_millis(10));
    }
    ensure!(
        app.get_webview_window("main").is_none(),
        "unexpected launcher WebView"
    );
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "{}",
        json!({"event": "upstream_ocr_verified", "input": input.as_str(),
        "ready_us": ready_us, "recognition_us": recognition_us})
    )?;
    out.flush()?;
    Ok(())
}

fn read_synthetic_url(image: &Path) -> anyhow::Result<String> {
    let mut data_url = String::new();
    File::open(image)?
        .take((MAX_IMAGE_URL + 1) as u64)
        .read_to_string(&mut data_url)?;
    ensure!(
        data_url.len() <= MAX_IMAGE_URL && data_url.starts_with("data:image/png;base64,"),
        "invalid synthetic image fixture"
    );
    Ok(data_url)
}

fn check_window(result: LaunchResult) -> anyhow::Result<()> {
    let LaunchResult::OpenedWindow {
        plugin_id,
        window_label,
        ..
    } = result
    else {
        bail!("upstream OCR did not launch a WebView");
    };
    ensure!(
        plugin_id == PLUGIN && window_label == LABEL,
        "unexpected OCR guest identity"
    );
    Ok(())
}

fn check_js(window: &WebviewWindow<Wry>, expression: &str) -> anyhow::Result<bool> {
    let (tx, rx) = mpsc::sync_channel(1);
    // Test-only DOM observation or use of upstream controls. Never install bridge state
    // or execute the observer on a document outside the exact fixture plugin origin.
    let script = format!("location.protocol === 'aitools-plugin:' && location.hostname === 'ocr-new' && Boolean(({expression}))");
    window.eval_with_callback(script, move |value| {
        let _ = tx.try_send(value);
    })?;
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(value) => serde_json::from_str(&value).context("invalid OCR observation from WebKit"),
        // Before initial navigation Wry queues the script but does not retain its callback.
        Err(mpsc::RecvTimeoutError::Disconnected) => Ok(false),
        Err(error) => Err(error).context("timed out waiting for the WebKit observer"),
    }
}

fn wait_js(window: &WebviewWindow<Wry>, expression: &str, error: &str) -> anyhow::Result<()> {
    let start = Instant::now();
    while start.elapsed() < DEADLINE {
        if check_js(window, expression)? {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    bail!("{error}")
}

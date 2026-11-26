use std::io::{self, Write};
use std::thread;
use std::time::{Duration, Instant};

use aitools_core::FeatureSearchIndex;
use anyhow::{ensure, Context};
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyManager,
};
use objc2::rc::{autoreleasepool, Retained};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSPanel, NSTextField, NSView,
    NSWindowStyleMask,
};
use objc2_foundation::{NSDate, NSRunLoop, NSString};
use serde_json::{json, Value};

use crate::{panel_text_layers, resident_catalog::ResidentCatalog};
use panel_text_layers::rect;

const FIXTURE_QUERY: &str = "json";
const FIXTURE_LABEL: &str = "JSON Formatter & Codec";

#[derive(Clone, Copy)]
pub enum PanelContent {
    Controls,
    Layers,
    LayersWithShortcut,
    EditorWithShortcut,
}

impl PanelContent {
    pub fn from_flag(flag: &str) -> Option<Self> {
        match flag {
            "--layer-text" => Some(Self::Layers),
            "--layer-shortcut" => Some(Self::LayersWithShortcut),
            "--editor-shortcut" => Some(Self::EditorWithShortcut),
            _ => None,
        }
    }

    fn has_shortcut(self) -> bool {
        matches!(self, Self::LayersWithShortcut | Self::EditorWithShortcut)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Controls => "controls",
            Self::Layers => "layers",
            Self::LayersWithShortcut => "layer-shortcut",
            Self::EditorWithShortcut => "editor-shortcut",
        }
    }
}

// Keep each state unchanged long enough for the parent to sample after warm-up.
const HOLD: Duration = Duration::from_secs(5);

fn checkpoint(event: Value, run_loop: Option<&NSRunLoop>) -> anyhow::Result<()> {
    let deadline = Instant::now() + HOLD;
    {
        let mut out = io::stdout().lock();
        serde_json::to_writer(&mut out, &event)?;
        writeln!(out)?;
        out.flush()?;
    }
    if let Some(run_loop) = run_loop {
        autoreleasepool(|_| {
            run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(
                deadline
                    .saturating_duration_since(Instant::now())
                    .as_secs_f64(),
            ));
        });
    }
    // The run loop may return early if there is nothing to dispatch.
    thread::sleep(deadline.saturating_duration_since(Instant::now()));
    Ok(())
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn fixture_label(index: &FeatureSearchIndex, query: &str) -> anyhow::Result<String> {
    let hit = index
        .search_checked(query)?
        .into_iter()
        .find(|hit| hit.plugin_id == "json-codec")
        .context("the real index did not return json-codec")?;
    let meta = index
        .feature_meta(&hit.plugin_id, &hit.feature_code)
        .context("fixture metadata missing")?;
    ensure!(
        meta.label == FIXTURE_LABEL,
        "unexpected indexed fixture label"
    );
    Ok(meta.label)
}

fn fixture_controls(
    mtm: MainThreadMarker,
    index: &FeatureSearchIndex,
) -> anyhow::Result<Retained<NSView>> {
    let view = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 560.0, 120.0));
    let search = NSTextField::initWithFrame(mtm.alloc(), rect(20.0, 76.0, 520.0, 24.0));
    view.addSubview(&search);
    search.setStringValue(&NSString::from_str(FIXTURE_QUERY));
    let name = NSString::from_str(&fixture_label(index, &search.stringValue().to_string())?);
    let label = NSTextField::labelWithString(&name, mtm);
    label.setFrame(rect(20.0, 34.0, 520.0, 24.0));
    view.addSubview(&label);
    ensure!(
        *label.stringValue() == *name,
        "unexpected native fixture label"
    );
    Ok(view)
}

fn layered_content(
    mtm: MainThreadMarker,
    mode: PanelContent,
    base: &NSView,
    index: &FeatureSearchIndex,
) -> anyhow::Result<Retained<NSView>> {
    let view = panel_text_layers::view(mtm);
    base.addSubview(&view);
    let query = if matches!(mode, PanelContent::EditorWithShortcut) {
        let field = NSTextField::initWithFrame(mtm.alloc(), rect(20.0, 76.0, 520.0, 24.0));
        field.setEditable(true);
        view.addSubview(&field);
        // SAFETY: nil is the valid sender for a programmatic editing request.
        unsafe { field.selectText(None) };
        let editor = field
            .currentEditor()
            .context("hidden field did not get a real editor")?;
        ensure!(editor.isEditable(), "field editor is not editable");
        editor.setString(&NSString::from_str(FIXTURE_QUERY));
        editor.string().to_string()
    } else {
        panel_text_layers::add_text(&view, FIXTURE_QUERY, 76.0)?;
        FIXTURE_QUERY.to_owned()
    };
    panel_text_layers::add_text(&view, &fixture_label(index, &query)?, 34.0)?;
    Ok(view)
}

pub fn run(catalog: ResidentCatalog, mode: PanelContent) -> anyhow::Result<()> {
    let mtm = MainThreadMarker::new().context("AppKit requires the main thread")?;
    checkpoint(
        json!({"phase": "catalog", "mode": mode.name(), "apps": catalog.app_count, "plugins": catalog.plugin_count,
               "entries": catalog.index.len()}),
        None,
    )?;

    let start = Instant::now();
    let (_app, panel, base) = autoreleasepool(|_| {
        let app = NSApplication::sharedApplication(mtm);
        ensure!(
            app.setActivationPolicy(NSApplicationActivationPolicy::Accessory),
            "the accessory activation policy was rejected"
        );
        app.finishLaunching();
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            rect(0.0, 0.0, 560.0, 120.0),
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        );
        let base = panel
            .contentView()
            .context("panel has no native content view")?;
        Ok::<_, anyhow::Error>((app, panel, base))
    })?;
    let shell_ms = ms(start);
    let run_loop = NSRunLoop::currentRunLoop();
    ensure!(!panel.isVisible(), "panel must stay hidden");
    checkpoint(
        json!({"phase": "empty_panel", "setup_ms": shell_ms}),
        Some(&run_loop),
    )?;

    // Register a fixture chord, not the product's configured Option+Space.
    let shortcut = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::F17);
    let manager = if mode.has_shortcut() {
        let manager = GlobalHotKeyManager::new().context("initialize fixture shortcut manager")?;
        manager
            .register(shortcut)
            .context("register fixture shortcut")?;
        checkpoint(json!({"phase": "shortcut_registered"}), Some(&run_loop))?;
        Some(manager)
    } else {
        None
    };

    for cycle in 1..=2 {
        let start = Instant::now();
        let controls = autoreleasepool(|_| match mode {
            PanelContent::Controls => {
                let view = fixture_controls(mtm, &catalog.index)?;
                base.addSubview(&view);
                Ok(view)
            }
            _ => layered_content(mtm, mode, &base, &catalog.index),
        })?;
        let bind_ms = ms(start);
        ensure!(!panel.isVisible(), "panel must stay hidden");
        checkpoint(
            json!({"phase": "bound", "cycle": cycle, "bind_ms": bind_ms}),
            Some(&run_loop),
        )?;
        autoreleasepool(|_| {
            if matches!(mode, PanelContent::EditorWithShortcut) {
                ensure!(
                    panel.makeFirstResponder(None),
                    "failed to leave field editor"
                );
            }
            controls.removeFromSuperview();
            drop(controls);
            Ok::<_, anyhow::Error>(())
        })?;
        ensure!(base.subviews().is_empty(), "controls were left attached");
        checkpoint(
            json!({"phase": "detached", "cycle": cycle}),
            Some(&run_loop),
        )?;
    }
    if let Some(manager) = manager {
        manager
            .unregister(shortcut)
            .context("unregister fixture shortcut")?;
    }
    Ok(())
}

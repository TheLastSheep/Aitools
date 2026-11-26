//! Rendering-only native text for the hidden AppKit memory control.

use anyhow::{ensure, Context};
use objc2::{rc::Retained, MainThreadMarker};
use objc2_app_kit::NSView;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CALayer, CATextLayer};

pub fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

pub fn view(mtm: MainThreadMarker) -> Retained<NSView> {
    let bounds = rect(0.0, 0.0, 560.0, 120.0);
    let view = NSView::initWithFrame(mtm.alloc(), bounds);
    let layer = CALayer::new();
    layer.setFrame(bounds);
    view.setLayer(Some(&layer));
    view.setWantsLayer(true);
    view
}

pub fn add_text(view: &NSView, text: &str, y: f64) -> anyhow::Result<()> {
    let layer = view.layer().context("view has no backing layer")?;
    let line = CATextLayer::new();
    let value = NSString::from_str(text);
    // SAFETY: CATextLayer accepts and copies NSString values.
    unsafe { line.setString(Some(&value)) };
    line.setFrame(rect(20.0, y, 520.0, 24.0));
    line.setFontSize(16.0);
    layer.addSublayer(&line);
    line.display();
    let actual = line
        .string()
        .and_then(|obj| obj.downcast::<NSString>().ok())
        .context("layer did not retain the bound text")?;
    ensure!(*actual == *value, "unexpected layer text");
    Ok(())
}

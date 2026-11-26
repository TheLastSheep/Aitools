use std::io::{self, Read, Write};
use std::path::PathBuf;

use aitools_core::FeatureSearchIndex;
use anyhow::{bail, ensure, Context};
use dispatch2::{run_on_main, MainThreadBound};
use objc2::{rc::autoreleasepool, MainThreadMarker};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSPanel, NSTextField, NSWindow};
use objc2_foundation::{NSArray, NSPoint, NSString};

use crate::autonomous_replacement::{self, Timing};
use crate::resident_catalog::ResidentCatalog;
use crate::{native_panel_loop, native_standby::Standby, panel_text_layers as layers};

pub fn run(roots: Vec<PathBuf>, register_shortcut: bool) -> anyhow::Result<()> {
    let catalog = ResidentCatalog::load(roots)?;
    let standby = Standby::prepare_with_shortcut(register_shortcut)?;
    let mtm = MainThreadMarker::new().context("standby must be owned by the main thread")?;
    let shortcut_owner = MainThreadBound::new(&standby, mtm);
    native_panel_loop::run_with_panel(standby.panel(), move |panel| {
        serve(panel, shortcut_owner, &catalog.index)
    })
}

// Commands and replies are single bytes. No user input crosses the pipe.
fn serve(
    panel: MainThreadBound<&NSPanel>,
    shortcut_owner: MainThreadBound<&Standby>,
    index: &FeatureSearchIndex,
) -> anyhow::Result<()> {
    run_on_main(|mtm| ensure_hidden(panel.get(mtm)))?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    reply(&mut output, b'r')?;
    let mut attached = false;
    let mut command = [0];
    while input.read(&mut command)? != 0 {
        match command[0] {
            b'u' if !attached => {
                exercise_editor(&panel, index)?;
                attached = true;
                reply(&mut output, b'u')?;
            }
            b'd' if attached => {
                run_on_main(|mtm| autoreleasepool(|_| detach(panel.get(mtm))))?;
                attached = false;
                reply(&mut output, b'd')?;
            }
            b'x' if !attached => {
                run_on_main(|mtm| shortcut_owner.get(mtm).release_shortcut())?;
                reply(&mut output, b'x')?;
            }
            b'g' if !attached => {
                run_on_main(|mtm| shortcut_owner.get(mtm).claim_shortcut())?;
                reply(&mut output, b'g')?;
            }
            _ => bail!("invalid native worker command"),
        }
    }
    if attached {
        run_on_main(|mtm| autoreleasepool(|_| detach(panel.get(mtm))))?;
    }
    Ok(())
}

pub fn run_autonomous(
    roots: Vec<PathBuf>,
    generation: u32,
    successor: Option<(PathBuf, bool)>,
) -> anyhow::Result<()> {
    let catalog = ResidentCatalog::load(roots.clone())?;
    let standby = Standby::prepare_with_shortcut(successor.is_none())?;
    let mtm = MainThreadMarker::new().context("standby must be owned by the main thread")?;
    let owner = MainThreadBound::new(&standby, mtm);
    native_panel_loop::run_with_panel(standby.panel(), move |panel| {
        run_on_main(|mtm| ensure_hidden(panel.get(mtm)))?;
        let timing = match successor {
            Some((path, fail)) => autonomous_replacement::await_commit(&path, fail, || {
                run_on_main(|mtm| owner.get(mtm).claim_shortcut())
            })?,
            None => Timing {
                warm_us: 0,
                transfer_us: 0,
            },
        };
        let mut input = io::stdin().lock();
        let mut output = io::stdout().lock();
        let pid = std::process::id();
        writeln!(
            output,
            "ready {pid} {generation} {} {}",
            timing.warm_us, timing.transfer_us
        )?;
        output.flush()?;
        let mut attached = false;
        let mut command = [0];
        // The fixture driver sends one command and waits for its acknowledgement;
        // never pipeline bytes across generations on the inherited stdin.
        while input.read(&mut command)? != 0 {
            match command[0] {
                b'u' if !attached => {
                    exercise_editor(&panel, &catalog.index)?;
                    attached = true;
                    writeln!(output, "used {pid} {generation}")?;
                }
                byte @ (b'd' | b'f') if attached => {
                    run_on_main(|mtm| autoreleasepool(|_| detach(panel.get(mtm))))?;
                    attached = false;
                    if autonomous_replacement::replace(
                        "--autonomous-successor",
                        &roots,
                        generation,
                        byte == b'f',
                        || run_on_main(|mtm| owner.get(mtm).release_shortcut()),
                        || run_on_main(|mtm| owner.get(mtm).claim_shortcut()),
                        autonomous_replacement::Transfer::default(),
                    )? {
                        return Ok(());
                    }
                    writeln!(output, "fallback {pid} {generation}")?;
                }
                _ => bail!("invalid autonomous fixture command"),
            }
            output.flush()?;
        }
        if attached {
            run_on_main(|mtm| autoreleasepool(|_| detach(panel.get(mtm))))?;
        }
        Ok(())
    })
}

fn exercise_editor(
    panel: &MainThreadBound<&NSPanel>,
    index: &FeatureSearchIndex,
) -> anyhow::Result<()> {
    let query = run_on_main(|mtm| autoreleasepool(|_| attach_and_interpret(mtm, panel.get(mtm))))?;
    let hit = index
        .search_checked(&query)?
        .into_iter()
        .find(|hit| hit.plugin_id == "json-codec")
        .context("missing json-codec fixture hit")?;
    let label = &index
        .feature_meta(&hit.plugin_id, &hit.feature_code)
        .context("missing json-codec fixture metadata")?
        .label;
    ensure!(
        label == "JSON Formatter & Codec",
        "unexpected fixture label"
    );
    run_on_main(|mtm| {
        let panel = panel.get(mtm);
        let base = panel.contentView().context("panel lost its content")?;
        let view = base
            .subviews()
            .firstObject()
            .context("editor view detached early")?;
        layers::add_text(&view, label, 34.0)?;
        ensure_hidden(panel)
    })
}

fn reply(output: &mut impl Write, byte: u8) -> io::Result<()> {
    output.write_all(&[byte])?;
    output.flush()
}

fn ensure_hidden(panel: &NSPanel) -> anyhow::Result<()> {
    ensure!(
        !panel.isVisible() && !panel.isKeyWindow(),
        "worker panel must stay hidden and non-key"
    );
    Ok(())
}

fn attach_and_interpret(mtm: MainThreadMarker, panel: &NSPanel) -> anyhow::Result<String> {
    ensure_hidden(panel)?;
    let base = panel.contentView().context("panel lost its content")?;
    ensure!(base.subviews().is_empty(), "stale view at start of session");
    let view = layers::view(mtm);
    base.addSubview(&view);
    let field = NSTextField::initWithFrame(mtm.alloc(), layers::rect(20.0, 74.0, 520.0, 24.0));
    field.setEditable(true);
    view.addSubview(&field);
    // SAFETY: nil is an allowed sender for programmatic field selection.
    unsafe { field.selectText(None) };
    let query = interpret_fixture_keys(panel, &field)?;
    ensure_hidden(panel)?;
    Ok(query)
}

/// Interpret only fixed, process-local events. Does not post them or focus the app.
pub(super) fn interpret_fixture_keys(
    panel: &NSWindow,
    field: &NSTextField,
) -> anyhow::Result<String> {
    let editor = field.currentEditor().context("no native field editor")?;
    ensure!(
        editor.isEditable() && editor.string().length() == 0,
        "invalid or stale editor"
    );
    let events = [("j", 38), ("s", 1), ("o", 31), ("n", 45)]
        .map(|(key, code)| {
            let key = NSString::from_str(key);
            NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::empty(), 0.0,
                panel.windowNumber(), None, &key, &key, false, code,
            ).context("could not construct fixture key event")
        });
    let [j, s, o, n] = events;
    // Call the normal interpreter on the local field editor; do not post events.
    editor.interpretKeyEvents(&NSArray::from_retained_slice(&[j?, s?, o?, n?]));
    let query = editor.string().to_string();
    ensure!(
        query == "json",
        "native field editor changed the fixture query"
    );
    Ok(query)
}

fn detach(panel: &NSPanel) -> anyhow::Result<()> {
    ensure!(
        panel.makeFirstResponder(None),
        "could not detach native editor"
    );
    let base = panel.contentView().context("panel lost its content")?;
    let view = base
        .subviews()
        .firstObject()
        .context("editor view missing on detach")?;
    view.removeFromSuperview();
    ensure!(base.subviews().is_empty(), "editor views survived detach");
    ensure_hidden(panel)
}

//! Unbundled same-process AppKit search and autonomous owner replacement.

use std::{
    cell::{Cell, OnceCell},
    io::{self, Write},
    path::PathBuf,
    rc::{Rc, Weak},
    sync::mpsc::{self, SyncSender},
};

use aitools_native::context::{capture_live_pre_focus_context, SystemClipboard};
use anyhow::{ensure, Context};
use dispatch2::{run_on_main, DispatchQueue};
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use objc2::{
    rc::{autoreleasepool, Retained},
    runtime::ProtocolObject,
    MainThreadMarker,
};
use objc2_app_kit::NSApplication;
use objc2_foundation::ns_string;

use crate::{
    autonomous_replacement::{self, Timing, Transfer},
    native_panel_loop,
    native_standby::Standby,
    resident_catalog::ResidentCatalog,
    visible_owner_state::Visibility,
    visible_owner_timing as timing,
    visible_panel::{Chrome, Controls},
};

#[path = "visible_app_search.rs"]
mod app_search;
#[path = "visible_owner_delegate.rs"]
mod delegate;
#[path = "visible_owner_focus.rs"]
mod focus;
#[path = "visible_owner_full_launcher.rs"]
mod full_launcher;
#[path = "visible_owner_handoff_probe.rs"]
mod handoff_probe;
#[path = "visible_native_text.rs"]
mod native_text;
#[path = "visible_owner_results.rs"]
mod results;
#[path = "visible_editor_fixture.rs"]
mod visible_editor_fixture;
#[path = "visible_html_fixture.rs"]
mod visible_html_fixture;
#[path = "visible_list_fixture.rs"]
mod visible_list_fixture;
#[path = "visible_result_rows.rs"]
mod visible_result_rows;
#[path = "visible_wake_selection.rs"]
mod wake_selection;

pub use visible_html_fixture::{run_html_fixture, run_html_successor, HtmlControl, IndexedRoute};

use delegate::Delegate;
use visible_editor_fixture::Selection;
pub use visible_list_fixture::{run_list_fixture, Rotation};

const MAX_QUERY_BYTES: usize = 1024;

thread_local! {
    static OWNER: OnceCell<Weak<Owner>> = const { OnceCell::new() };
}

pub fn run(
    roots: Vec<PathBuf>,
    generation: u32,
    socket: Option<PathBuf>,
    chrome: Chrome,
) -> anyhow::Result<()> {
    let mtm = MainThreadMarker::new().context("visible owner requires the main thread")?;
    let catalog = ResidentCatalog::load(roots.clone())?;
    // The observer only needs one signal: the worker rechecks the latest
    // visibility on the main thread before unregistering. No UI waits on it.
    let (dismissed, retirements) = mpsc::sync_channel(1);
    let owner = Owner::prepare(
        mtm,
        catalog,
        dismissed,
        generation,
        socket.is_some(),
        chrome,
    )?;
    let witness = handoff_probe::Witness::from_env()?;
    let claim_first = std::env::var_os("AITOOLS_FIXTURE_RELEASE_FIRST").is_none_or(|v| v != "1");
    install_shortcut_handler(&owner, witness.is_some())?;
    if socket.is_none() || claim_first {
        // Match the initial owner: install Carbon registration on the main
        // thread before entering NSApplication.run, while UI is still gated.
        owner.standby.claim_shortcut()?;
    }
    let _loop_witness = timing::LoopWitness::prepare(mtm, chrome)?;
    native_panel_loop::run_with_appkit(owner.as_ref(), move |owner| {
        let timing = match socket {
            Some(path) => autonomous_replacement::await_commit(&path, false, || {
                if claim_first {
                    return Ok(()); // Already registered before signalling readiness.
                }
                run_on_main(|mtm| owner.get(mtm).standby.claim_shortcut())
            })?,
            None => Timing {
                warm_us: 0,
                transfer_us: 0,
            },
        };
        run_on_main(|mtm| {
            let owner = owner.get(mtm);
            let panel = owner.standby.panel();
            // The incumbent may have already received a shortcut before this
            // task is scheduled. Never demand a hidden startup after a press.
            if matches!(
                owner.phase.get(),
                Visibility::Idle | Visibility::AwaitingCommit { .. }
            ) {
                ensure!(
                    !panel.isVisible() && !panel.isKeyWindow(),
                    "unexpected active standby"
                );
            }
            owner.emit(format_args!(
                "ready {} {}",
                timing.warm_us, timing.transfer_us
            ));
            if owner.transition(Visibility::commit) {
                queue_presentation(owner);
            }
            Ok::<_, anyhow::Error>(())
        })?;
        let observe = |stage| match &witness {
            Some(witness) => witness.observe(stage),
            None => Ok(()),
        };
        while retirements.recv().is_ok() {
            // The channel only wakes the worker; take the latest dismissal on
            // main so a full slot cannot strand a newer retirement request.
            let Some(epoch) = run_on_main(|mtm| owner.get(mtm).retirement_epoch.take()) else {
                continue;
            };
            if autonomous_replacement::replace(
                chrome.successor_mode(),
                &roots,
                generation,
                false,
                || run_on_main(|mtm| owner.get(mtm).release_at_epoch(epoch)),
                || run_on_main(|mtm| owner.get(mtm).reclaim()),
                Transfer {
                    claim_first,
                    observe: witness.as_ref().map(|_| &observe as &_),
                },
            )? {
                return Ok(());
            }
            run_on_main(|mtm| owner.get(mtm).emit(format_args!("retained")));
        }
        Ok(())
    })
}

/// Run the actual edit delegate and materialization path without OS focus or events.
pub fn exercise_hidden_editor(roots: Vec<PathBuf>, chrome: Chrome) -> anyhow::Result<()> {
    use std::time::Instant;

    let mtm = MainThreadMarker::new().context("editor fixture requires the main thread")?;
    let catalog = ResidentCatalog::load(roots)?;
    let (dismissed, events) = mpsc::sync_channel(1);
    let owner = Owner::prepare(mtm, catalog, dismissed, 0, false, chrome)?;
    autoreleasepool(|_| {
        let panel = owner.standby.panel();
        ensure!(
            !panel.isVisible() && !panel.isKeyWindow(),
            "fixture window must start hidden"
        );
        let started = Instant::now();
        let mut phases = [0; 5];
        let mut phase_started = started;
        let controls = owner.controls.get_or_init(|| {
            owner.attach_controls(mtm, |phase| {
                let now = Instant::now();
                phases[phase as usize] = (now - phase_started).as_micros();
                phase_started = now;
            })
        });
        let chrome_us = started.elapsed().as_micros();
        ensure!(panel.canBecomeKeyWindow(), "panel is not key-eligible");
        // SAFETY: nil is a valid sender for selecting this fixture's field.
        unsafe { controls.field.selectText(None) };
        let editor_us = started.elapsed().as_micros() - chrome_us;
        // Enable the exact live result callback without making the panel key.
        owner.phase.set(Visibility::Open);
        let start_input = Instant::now();
        let query = crate::native_ime_worker::interpret_fixture_keys(panel, &controls.field)?;
        let input_us = start_input.elapsed().as_micros();
        ensure!(
            query == "json" && owner.fixture_found.get(),
            "editing did not update the index result"
        );
        ensure!(
            controls
                .rows
                .iter()
                .any(|row| *row.stringValue() == *ns_string!("JSON Formatter & Codec")),
            "delegate did not bind the expected label"
        );
        ensure!(
            !panel.isVisible() && !panel.isKeyWindow(),
            "fixture window became visible or key"
        );
        owner.emit(format_args!(
            "fixture_verified {chrome_us} {editor_us} {input_us}"
        ));
        let [window, field, rows, close, attach] = phases;
        owner.emit(format_args!(
            "construction_us {window} {field} {rows} {close} {attach}"
        ));
        if let Some(close) = &controls.close {
            // SAFETY: nil is the normal sender for programmatic activation of this local button.
            unsafe { close.performClick(None) };
            ensure!(
                owner.phase.get() == Visibility::Idle && events.try_recv().is_ok(),
                "Close button did not dismiss the session"
            );
            owner.emit(format_args!("close_verified"));
        }
        Ok(())
    })
}

fn install_shortcut_handler(owner: &Rc<Owner>, audit_handoff: bool) -> anyhow::Result<()> {
    OWNER.with(|slot| {
        slot.set(Rc::downgrade(owner))
            .map_err(|_| anyhow::anyhow!("visible shortcut handler already installed"))
    })?;
    let shortcut_id = owner.standby.shortcut().id();
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        // Carbon installs this keyboard callback on the application's event
        // target. Reserve a press on that thread before allowing release.
        if event.id == shortcut_id
            && event.state == HotKeyState::Pressed
            && MainThreadMarker::new().is_some()
        {
            with_owner(|owner| {
                if audit_handoff && matches!(owner.phase.get(), Visibility::AwaitingCommit { .. }) {
                    owner.emit(format_args!("pending-press"));
                }
                if owner.transition(Visibility::press) {
                    queue_presentation(owner);
                }
            });
        }
    }));
    Ok(())
}

fn with_owner(action: impl FnOnce(&Owner)) {
    OWNER.with(|slot| {
        if let Some(owner) = slot.get().and_then(Weak::upgrade) {
            action(&owner);
        }
    });
}

fn queue_presentation(owner: &Owner) {
    let queued = owner.chrome.observes_wake().then(timing::tick);
    DispatchQueue::main().exec_async(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            with_owner(|owner| autoreleasepool(|_| owner.present(mtm, queued)));
        }
    });
}

struct Owner {
    delegate: Retained<Delegate>,
    standby: Standby,
    catalog: ResidentCatalog,
    dismissed: SyncSender<()>,
    controls: OnceCell<Controls>,
    chrome: Chrome,
    phase: Cell<Visibility>,
    generation: u32,
    wake_number: Cell<u64>,
    retirement_epoch: Cell<Option<u64>>,
    edited: Cell<bool>,
    fixture_found: Cell<bool>,
    fixture_selection: OnceCell<Selection>,
    native_text: OnceCell<native_text::NativeTextView>,
    wake_selection: OnceCell<wake_selection::SelectionChip>,
    preview_thread: OnceCell<std::thread::Thread>,
}

impl Owner {
    fn prepare(
        mtm: MainThreadMarker,
        catalog: ResidentCatalog,
        dismissed: SyncSender<()>,
        generation: u32,
        successor: bool,
        chrome: Chrome,
    ) -> anyhow::Result<Rc<Self>> {
        let standby = Standby::prepare_interactive(chrome)?;
        Ok(Rc::new_cyclic(|weak| Self {
            delegate: Delegate::new(mtm, weak.clone()),
            standby,
            catalog,
            dismissed,
            controls: OnceCell::new(),
            chrome,
            phase: Cell::new(if successor {
                Visibility::AwaitingCommit {
                    pending_press: false,
                }
            } else {
                Visibility::Idle
            }),
            generation,
            wake_number: Cell::new(0),
            retirement_epoch: Cell::new(None),
            edited: Cell::new(false),
            fixture_found: Cell::new(false),
            fixture_selection: OnceCell::new(),
            native_text: OnceCell::new(),
            wake_selection: OnceCell::new(),
            preview_thread: OnceCell::new(),
        }))
    }

    fn attach_controls(
        &self,
        mtm: MainThreadMarker,
        mark: impl FnMut(crate::visible_panel::Phase),
    ) -> Controls {
        Controls::attach(
            mtm,
            self.standby.panel(),
            self.chrome,
            ProtocolObject::from_ref(&*self.delegate),
            ProtocolObject::from_ref(&*self.delegate),
            || self.delegate.close_button(mtm),
            mark,
        )
    }

    fn prepare_controls(&self, mtm: MainThreadMarker) -> &Controls {
        self.controls
            .get_or_init(|| self.attach_controls(mtm, |_| {}))
    }

    fn transition<T>(&self, change: impl FnOnce(&mut Visibility) -> T) -> T {
        let mut phase = self.phase.get();
        let output = change(&mut phase);
        self.phase.set(phase);
        output
    }

    fn release_at_epoch(&self, epoch: u64) -> anyhow::Result<()> {
        ensure!(
            self.wake_number.get() == epoch,
            "stale retirement after a newer wake"
        );
        self.release_if_idle()
    }

    fn notify_preview(&self) {
        if let Some(thread) = self.preview_thread.get() {
            thread.unpark();
        }
    }

    fn request_retirement(&self) {
        self.retirement_epoch.set(Some(self.wake_number.get()));
        let _ = self.dismissed.try_send(());
        self.notify_preview();
    }

    fn release_if_idle(&self) -> anyhow::Result<()> {
        ensure!(
            !self.standby.panel().isVisible(),
            "incumbent is still visible"
        );
        ensure!(
            self.transition(|s| s.release_if_idle(|| self.standby.release_shortcut()))?,
            "incumbent accepted another wake while successor was warming"
        );
        Ok(())
    }

    fn reclaim(&self) -> anyhow::Result<()> {
        self.standby.claim_shortcut()?;
        self.phase.set(Visibility::Idle);
        Ok(())
    }

    fn present(&self, mtm: MainThreadMarker, queued: Option<u64>) {
        if self.phase.get() != Visibility::Opening {
            return;
        }
        let wake = self.wake_number.get().wrapping_add(1);
        self.wake_number.set(wake);
        let trace_id = format!("native-wake-{}-{wake}", std::process::id());
        let _span =
            tracing::info_span!("native_owner_wake", %trace_id, plugin_id = "system-launcher")
                .entered();
        use timing::{Phase, WakeTiming};
        let packaged = self
            .fixture_selection
            .get()
            .is_some_and(Selection::is_packaged);
        let mut timing = WakeTiming::start(queued, packaged);
        let (controls, selected) = if packaged {
            let prepared =
                wake_selection::with_pre_focus_selection(&trace_id, || self.prepare_controls(mtm));
            timing.mark(Phase::Context);
            prepared
        } else {
            // Keep the historical controls comparable to their existing timings.
            drop(capture_live_pre_focus_context(&trace_id, &SystemClipboard));
            timing.mark(Phase::Context);
            (self.prepare_controls(mtm), None)
        };
        let panel = self.standby.panel();
        controls.arm_draw(queued);
        self.edited.set(false);
        self.fixture_found.set(false);
        if let Some(selection) = self.fixture_selection.get() {
            selection.reset();
        }
        if let Some(view) = self.native_text.get() {
            view.reset();
            controls
                .field
                .setPlaceholderString(Some(ns_string!("Search applications and commands")));
        }
        controls.clear();
        self.show_wake_selection(mtm, selected);
        timing.mark(Phase::Controls);
        panel.center();
        timing.mark(Phase::Center);
        let app = NSApplication::sharedApplication(mtm);
        if packaged {
            panel.makeKeyAndOrderFront(None);
            timing.mark(Phase::Order);
            app.activate();
            timing.mark(Phase::Activate);
        } else {
            app.activate();
            timing.mark(Phase::Activate);
            panel.makeKeyAndOrderFront(None);
            timing.mark(Phase::Order);
        }
        // SAFETY: nil is a valid sender for programmatic text-field selection.
        unsafe { controls.field.selectText(None) };
        timing.mark(Phase::SelectEditor);
        self.wait_for_key_panel(wake);
        timing.report(packaged);
    }

    fn hide(&self) {
        if !self.transition(Visibility::dismiss) {
            return;
        }
        if let Some(view) = self.native_text.get() {
            view.reset();
        }
        self.clear_wake_selection();
        let panel = self.standby.panel();
        let _ = panel.makeFirstResponder(None);
        panel.orderOut(None);
        self.emit(format_args!("dismissed"));
        self.request_retirement();
    }

    fn emit(&self, event: std::fmt::Arguments<'_>) {
        // Broken observation pipes must not unwind through an ObjC callback.
        let mut log = io::stdout().lock();
        let _ = writeln!(log, "{} {} {event}", std::process::id(), self.generation);
        let _ = log.flush();
    }
}

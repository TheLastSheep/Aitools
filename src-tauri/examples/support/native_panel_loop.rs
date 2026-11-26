//! Keeps AppKit active while the diagnostic's pipe protocol waits on a worker.

use std::thread;

use anyhow::{anyhow, ensure, Context};
use dispatch2::{run_on_main, DispatchQueue, MainThreadBound};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSPanel};
use objc2_foundation::NSPoint;

pub fn run(
    panel: &NSPanel,
    worker: impl FnOnce(&dyn Fn() -> anyhow::Result<()>) -> anyhow::Result<()> + Send,
) -> anyhow::Result<()> {
    run_with_panel(panel, move |panel| {
        worker(&|| {
            run_on_main(|mtm| {
                ensure!(!panel.get(mtm).isVisible(), "standby must stay hidden");
                Ok(())
            })
        })
    })
}

pub fn run_with_panel(
    panel: &NSPanel,
    worker: impl FnOnce(MainThreadBound<&NSPanel>) -> anyhow::Result<()> + Send,
) -> anyhow::Result<()> {
    run_with_appkit(panel, worker)
}

pub fn run_with_appkit<T: ?Sized, Outcome: Send>(
    state: &T,
    worker: impl FnOnce(MainThreadBound<&T>) -> anyhow::Result<Outcome> + Send,
) -> anyhow::Result<Outcome> {
    let mtm = MainThreadMarker::new().context("AppKit must run on the main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    let state = MainThreadBound::new(state, mtm);
    thread::scope(|scope| {
        let task = thread::Builder::new()
            .name("indexed-panel-worker".into())
            .spawn_scoped(scope, move || {
                let _stop = StopApp;
                worker(state)
            })?;
        app.run();
        task.join().map_err(|_| anyhow!("panel worker panicked"))?
    })
}

struct StopApp;

impl Drop for StopApp {
    fn drop(&mut self) {
        DispatchQueue::main().exec_async(|| {
            let Some(mtm) = MainThreadMarker::new() else {
                std::process::exit(2);
            };
            let app = NSApplication::sharedApplication(mtm);
            app.stop(None);
            // `stop` alone can leave AppKit waiting for its next event. This
            // app-local event is not sent to the WindowServer or the keyboard.
            let Some(event) = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                NSEventType::ApplicationDefined,
                NSPoint::new(0.0, 0.0),
                NSEventModifierFlags::empty(),
                0.0,
                0,
                None,
                0,
                0,
                0,
            ) else {
                std::process::exit(2);
            };
            app.postEvent_atStart(&event, true);
        });
    }
}

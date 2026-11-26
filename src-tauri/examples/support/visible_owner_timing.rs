//! Application-call timings for the eager native control, not display or focus timestamps.

use std::time::Instant;

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;

use crate::visible_panel::Chrome;

#[path = "visible_run_loop.rs"]
mod run_loop;

pub(super) struct LoopWitness {
    _observer: Option<run_loop::Observer>,
}

impl LoopWitness {
    pub(super) fn prepare(mtm: MainThreadMarker, chrome: Chrome) -> anyhow::Result<Self> {
        let enabled = std::env::var_os("AITOOLS_FIXTURE_RUN_LOOP_CLOCK").is_some_and(|v| v == "1")
            && (matches!(chrome, Chrome::DeferredTiming)
                || (matches!(chrome, Chrome::FrameControl)
                    && std::env::var_os("AITOOLS_FIXTURE_DRAW_CLOCK").is_some_and(|v| v == "1")));
        Ok(Self {
            _observer: enabled
                .then(|| run_loop::Observer::install(mtm))
                .transpose()?,
        })
    }
}

pub(super) fn arm_loop(queued: u64) {
    run_loop::arm(queued);
}

pub(super) fn draw_enter() {
    run_loop::mark("draw_enter", tick);
}

pub(super) fn draw_return(queued: u64, drew: u64) {
    run_loop::finish(queued, drew);
}

#[derive(Clone, Copy)]
#[repr(usize)]
pub(super) enum Phase {
    Context = 1,
    Controls,
    Center,
    Activate,
    Order,
    SelectEditor,
}

pub(super) struct WakeTiming(Option<Sample>);

struct Sample {
    stages: [Instant; Phase::SelectEditor as usize + 1],
    queued: u64,
    present: u64,
    ordered: u64,
    overlaps_context: bool,
}

unsafe extern "C" {
    fn mach_absolute_time() -> u64;
}

pub(super) fn tick() -> u64 {
    // SAFETY: Darwin's clock takes no arguments and returns host ticks.
    unsafe { mach_absolute_time() }
}

impl WakeTiming {
    pub(super) fn start(queued: Option<u64>, overlaps_context: bool) -> Self {
        Self(queued.map(|queued| Sample {
            stages: [Instant::now(); Phase::SelectEditor as usize + 1],
            queued,
            present: tick(),
            ordered: 0,
            overlaps_context,
        }))
    }

    pub(super) fn mark(&mut self, phase: Phase) {
        if let Some(sample) = &mut self.0 {
            sample.stages[phase as usize] = Instant::now();
            if matches!(phase, Phase::Order) {
                sample.ordered = tick();
                run_loop::mark("order_return", || sample.ordered);
            } else if matches!(phase, Phase::SelectEditor) {
                run_loop::mark("editor_return", tick);
            }
        }
    }

    pub(super) fn report(self, order_first: bool) {
        if let Some(sample) = self.0 {
            run_loop::mark("present_returning", tick);
            let [start, context, controls, center, activate, order, editor] = sample.stages;
            let (activate_us, order_us, focus_start) = if order_first {
                (
                    (activate - order).as_micros(),
                    (order - center).as_micros(),
                    activate,
                )
            } else {
                (
                    (activate - center).as_micros(),
                    (order - activate).as_micros(),
                    order,
                )
            };
            DispatchQueue::main().exec_async(move || {
                let (context_label, controls_label) = if sample.overlaps_context {
                    ("parallel_ax_and_controls", "finish_controls")
                } else {
                    ("context", "controls")
                };
                eprintln!(
                    "native application stages us: {context_label}={} {controls_label}={} center={} activate={} key_order={} select_editor={}",
                    (context - start).as_micros(),
                    (controls - context).as_micros(),
                    (center - controls).as_micros(),
                    activate_us,
                    order_us,
                    (editor - focus_start).as_micros(),
                );
                eprintln!("native owner mach ticks: queued={} present={} ordered={}",
                    sample.queued, sample.present, sample.ordered);
            });
        }
    }
}

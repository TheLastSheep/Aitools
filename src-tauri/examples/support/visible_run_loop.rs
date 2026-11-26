//! Passive main-loop phase witness for the eager AppKit fixture.

use std::{cell::RefCell, ffi::c_void, fmt};

use anyhow::Context;
use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_core_foundation::{
    kCFRunLoopCommonModes, CFRetained, CFRunLoop, CFRunLoopActivity, CFRunLoopObserver,
    CFRunLoopObserverContext,
};

use super::tick;

const MAX_POINTS: usize = 32;
type Point = (&'static str, u64);

struct Trace {
    queued: u64,
    points: [Point; MAX_POINTS],
    len: usize,
    overflow: bool,
}

impl Trace {
    fn new(queued: u64) -> Self {
        Self {
            queued,
            points: [("", 0); MAX_POINTS],
            len: 0,
            overflow: false,
        }
    }

    fn push(&mut self, phase: &'static str, now: impl FnOnce() -> u64) {
        if let Some(point) = self.points.get_mut(self.len) {
            *point = (phase, now());
            self.len += 1;
        } else {
            self.overflow = true;
        }
    }

    fn points(&self) -> &[Point] {
        &self.points[..self.len]
    }
}

impl fmt::Display for Trace {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "queued={} overflow={}", self.queued, self.overflow)?;
        for (label, tick) in self.points() {
            write!(out, " {label}={tick}")?;
        }
        Ok(())
    }
}

struct Capture {
    enabled: bool,
    trace: Option<Trace>,
}

impl Capture {
    fn arm(&mut self, queued: u64) {
        if self.enabled {
            self.trace = Some(Trace::new(queued));
        }
    }

    fn finish(&mut self, queued: u64, drew: u64) -> Option<Trace> {
        if self.trace.as_ref()?.queued != queued {
            return None;
        }
        let mut trace = self.trace.take()?;
        trace.push("draw_return", || drew);
        Some(trace)
    }
}

thread_local! {
    static CAPTURE: RefCell<Capture> = const { RefCell::new(Capture { enabled: false, trace: None }) };
}

/// Registered only while the eager diagnostic runs on the AppKit main thread.
pub(in crate::visible_owner_timing) struct Observer {
    observer: CFRetained<CFRunLoopObserver>,
    _main_thread: MainThreadMarker,
}

impl Observer {
    pub(in crate::visible_owner_timing) fn install(mtm: MainThreadMarker) -> anyhow::Result<Self> {
        let run_loop = CFRunLoop::main().context("missing main run loop")?;
        // SAFETY: Core Foundation provides the immutable common-mode token.
        let common = unsafe { kCFRunLoopCommonModes }.context("missing run-loop common modes")?;
        let mut context = CFRunLoopObserverContext {
            version: 0,
            info: std::ptr::null_mut(),
            retain: None,
            release: None,
            copyDescription: None,
        };
        // SAFETY: CF copies the version-0 context; no client pointer escapes.
        // The callback accesses only non-panicking main-thread-local state.
        let observer = unsafe {
            CFRunLoopObserver::new(
                None,
                CFRunLoopActivity::AllActivities.bits(),
                true,
                0,
                Some(observe),
                &mut context,
            )
        }
        .context("create fixture run-loop observer")?;
        run_loop.add_observer(Some(&observer), Some(common));
        CAPTURE.with_borrow_mut(|capture| capture.enabled = true);
        Ok(Self {
            observer,
            _main_thread: mtm,
        })
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        self.observer.invalidate();
        CAPTURE.with_borrow_mut(|capture| {
            capture.enabled = false;
            capture.trace = None;
        });
    }
}

unsafe extern "C-unwind" fn observe(
    _: *mut CFRunLoopObserver,
    activity: CFRunLoopActivity,
    _: *mut c_void,
) {
    let phase = match activity {
        CFRunLoopActivity::Entry => "entry",
        CFRunLoopActivity::BeforeTimers => "before_timers",
        CFRunLoopActivity::BeforeSources => "before_sources",
        CFRunLoopActivity::BeforeWaiting => "before_waiting",
        CFRunLoopActivity::AfterWaiting => "after_waiting",
        CFRunLoopActivity::Exit => "exit",
        _ => return,
    };
    mark(phase, tick);
}

pub(in crate::visible_owner_timing) fn arm(queued: u64) {
    CAPTURE.with_borrow_mut(|capture| capture.arm(queued));
}

pub(in crate::visible_owner_timing) fn mark(phase: &'static str, now: impl FnOnce() -> u64) {
    let _ = CAPTURE.try_with(|capture| {
        if let Ok(mut capture) = capture.try_borrow_mut() {
            if let Some(trace) = &mut capture.trace {
                trace.push(phase, now);
            }
        }
    });
}

pub(in crate::visible_owner_timing) fn finish(queued: u64, drew: u64) {
    if let Some(trace) = CAPTURE.with_borrow_mut(|capture| capture.finish(queued, drew)) {
        DispatchQueue::main().exec_async(move || {
            eprintln!("native run loop mach ticks: {trace}");
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_016_loop_trace_drops_stale_and_repeated_draws() {
        let mut capture = Capture {
            enabled: false,
            trace: None,
        };
        capture.arm(1);
        assert!(capture.trace.is_none());
        capture.enabled = true;
        capture.arm(1);
        capture.arm(2);
        assert!(capture.finish(1, 5).is_none());
        capture.trace.as_mut().unwrap().push("order_return", || 6);
        let trace = capture.finish(2, 8).unwrap();
        assert_eq!(trace.points(), &[("order_return", 6), ("draw_return", 8)]);
        assert!(capture.finish(2, 9).is_none());
    }

    #[test]
    fn spec_016_loop_trace_preserves_first_points_and_exposes_overflow() {
        let mut trace = Trace::new(1);
        for i in 0..MAX_POINTS {
            trace.push("entry", || i as u64);
        }
        trace.push("exit", || panic!("full trace should not sample the clock"));
        assert!(trace.overflow);
        assert_eq!(trace.points().len(), MAX_POINTS);
        assert_eq!(trace.points()[0], ("entry", 0));
        assert_eq!(
            trace.points()[MAX_POINTS - 1],
            ("entry", (MAX_POINTS - 1) as u64)
        );
    }
}

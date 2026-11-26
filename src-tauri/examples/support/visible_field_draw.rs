//! Clock the first ordinary search-field draw for the eager native diagnostic.

use std::cell::Cell;

use dispatch2::DispatchQueue;
use objc2::{define_class, msg_send, rc::Retained, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSTextField;
use objc2_foundation::NSRect;

use super::timing::{self, tick};

#[derive(Default)]
struct DrawClock(Cell<Option<u64>>);

impl DrawClock {
    fn arm(&self, accepted: Option<u64>) {
        self.0.set(accepted);
    }

    fn finish(&self, now: impl FnOnce() -> u64) -> Option<(u64, u64)> {
        self.0.take().map(|accepted| (accepted, now()))
    }
}

// SAFETY: This subclass initializes its ivars before entering AppKit, remains
// main-thread-bound, and preserves NSTextField's existing drawing behavior.
define_class!(
    #[unsafe(super = NSTextField)]
    #[thread_kind = MainThreadOnly]
    #[ivars = DrawClock]
    struct ObservedField;

    impl ObservedField {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, rect: NSRect) {
            timing::draw_enter();
            // SAFETY: Forward AppKit's exact dirty rectangle to the superclass
            // draw implementation while the current graphics context is active.
            let _: () = unsafe { msg_send![super(self), drawRect: rect] };
            if let Some((queued, tick)) = self.ivars().finish(tick) {
                timing::draw_return(queued, tick);
                DispatchQueue::main().exec_async(move || {
                    eprintln!("native field draw mach ticks: queued={queued} drew={tick}");
                });
            }
        }
    }
);

pub(super) fn create(mtm: MainThreadMarker, frame: NSRect) -> Retained<NSTextField> {
    let field = mtm.alloc::<ObservedField>().set_ivars(DrawClock::default());
    // SAFETY: Construct the subclass using NSTextField's frame initializer with
    // its required ivars initialized. The retained result owns the field.
    let field: Retained<ObservedField> = unsafe { msg_send![super(field), initWithFrame: frame] };
    field.into_super()
}

pub(super) fn arm(field: &NSTextField, accepted: Option<u64>) {
    if let Some(field) = field.downcast_ref::<ObservedField>() {
        field.ivars().arm(accepted);
        if let Some(queued) = accepted {
            timing::arm_loop(queued);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DrawClock;

    #[test]
    fn spec_016_draw_clock_disarms_after_the_first_callback() {
        let draw = DrawClock::default();
        assert_eq!(
            draw.finish(|| panic!("startup should not sample the clock")),
            None
        );
        draw.arm(Some(30));
        assert_eq!(draw.finish(|| 60), Some((30, 60)));
        assert_eq!(
            draw.finish(|| panic!("repeat draw should not sample")),
            None
        );
        draw.arm(Some(70));
        draw.arm(None);
        assert_eq!(draw.finish(|| 80), None);
        draw.arm(Some(90));
        assert_eq!(draw.finish(|| 100), Some((90, 100)));
    }
}

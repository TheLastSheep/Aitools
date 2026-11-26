//! AppKit key-window acknowledgement for the unbundled resident owner.

use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::MainThreadMarker;

use super::{with_owner, Owner, Visibility};

const KEY_WINDOW_DEADLINE: Duration = Duration::from_millis(250);

impl Owner {
    pub(super) fn wait_for_key_panel(&self, wake: u64) {
        self.report_key_panel();
        if self.phase.get() != Visibility::Opening {
            return;
        }
        let scheduled = DispatchTime::try_from(KEY_WINDOW_DEADLINE)
            .ok()
            .is_some_and(|deadline| {
                DispatchQueue::main()
                    .after(deadline, move || {
                        if MainThreadMarker::new().is_some() {
                            with_owner(|owner| owner.finish_focus_wait(wake));
                        }
                    })
                    .is_ok()
            });
        if !scheduled {
            self.finish_focus_wait(wake);
        }
    }

    pub(super) fn report_key_panel(&self) {
        if self.phase.get() != Visibility::Opening {
            return;
        }
        let panel = self.standby.panel();
        if panel.isVisible()
            && panel.isKeyWindow()
            && self
                .controls
                .get()
                .is_some_and(|c| c.field.currentEditor().is_some())
        {
            self.transition(|state| state.finish_open(true));
            self.emit(format_args!("focused"));
        }
    }

    fn finish_focus_wait(&self, wake: u64) {
        if self.wake_number.get() != wake || self.phase.get() != Visibility::Opening {
            return;
        }
        self.report_key_panel();
        if self.phase.get() != Visibility::Opening {
            return;
        }
        self.transition(|state| state.finish_open(false));
        self.clear_wake_selection();
        let panel = self.standby.panel();
        let _ = panel.makeFirstResponder(None);
        panel.orderOut(None);
        self.emit(format_args!("focus_failed"));
        // A failed activation can still load the editor frameworks into this owner.
        self.request_retirement();
    }
}

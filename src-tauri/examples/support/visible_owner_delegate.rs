//! Main-thread AppKit delegate for the native search panel.

use std::rc::Weak;

use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Sel},
    sel, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSButton, NSControl, NSControlTextEditingDelegate, NSTextFieldDelegate, NSTextInputClient,
    NSTextView, NSWindow, NSWindowDelegate,
};
use objc2_foundation::{ns_string, NSNotification, NSObject, NSObjectProtocol};

use super::{visible_editor_fixture::Accepted, visible_result_rows::Direction, Owner, Visibility};

// SAFETY: NSObject has no subclassing invariants. The Rust ivar is dropped
// normally and its weak reference cannot keep the panel or delegate alive.
define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Weak<Owner>]
    pub(super) struct Delegate;

    // SAFETY: The protocols add no safety invariants. The declared selectors
    // have the AppKit signatures and the UI and callbacks are main-thread only.
    impl Delegate {
        #[unsafe(method(closeNativeWakePanel:))]
        fn close_native_wake_panel(&self, _sender: &AnyObject) {
            self.dismiss();
        }

        #[unsafe(method(useNativeWakeSelection:))]
        fn use_native_wake_selection(&self, _sender: &AnyObject) {
            if let Some(owner) = self.ivars().upgrade() {
                owner.use_wake_selection();
            }
        }

        #[unsafe(method(clearNativeWakeSelection:))]
        fn clear_native_wake_selection(&self, _sender: &AnyObject) {
            if let Some(owner) = self.ivars().upgrade() {
                owner.clear_wake_selection();
            }
        }
    }
    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _sender: &NSWindow) -> bool {
            self.dismiss();
            false // Hide and retain the panel until retirement commits.
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn window_did_become_key(&self, _note: &NSNotification) {
            if let Some(owner) = self.ivars().upgrade() {
                owner.report_key_panel();
            }
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _note: &NSNotification) {
            self.dismiss();
        }
    }
    unsafe impl NSControlTextEditingDelegate for Delegate {
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn field_command(&self, _control: &NSControl, editor: &NSTextView, command: Sel) -> bool {
            self.handle_field_command(editor, command)
        }

        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, _note: &NSNotification) {
            if let Some(owner) = self.ivars().upgrade() {
                owner.update_results();
            }
        }
    }
    unsafe impl NSTextFieldDelegate for Delegate {}
);

impl Delegate {
    fn handle_field_command(&self, editor: &NSTextView, command: Sel) -> bool {
        if editor.hasMarkedText() {
            return false;
        }
        let Some(owner) = self
            .ivars()
            .upgrade()
            .filter(|owner| owner.phase.get() == Visibility::Open)
        else {
            return false;
        };
        let Some(selection) = owner.fixture_selection.get() else {
            return false;
        };
        if command == sel!(insertNewline:) {
            let native_text = owner.native_text.get().zip(owner.controls.get());
            if let Some((view, controls)) = native_text {
                if view.submit(editor, controls).is_some() {
                    return true;
                }
            }
            if owner.open_full_launcher(editor) {
                return true;
            }
            let submitted = selection.submit(&editor.string(), owner.wake_number.get());
            if submitted == Some(Accepted::Application) {
                owner.hide();
                return true;
            }
            if let Some((view, controls)) = native_text {
                if submitted.is_some() {
                    owner.clear_wake_selection();
                    view.start(controls);
                    owner.notify_preview();
                }
                return true;
            }
            if submitted.is_some() && selection.hide_after_submit() {
                owner.hide();
            }
            // Do not let AppKit lose focus on an ineligible or empty live selection.
            return submitted.is_some() || selection.hide_after_submit();
        }
        let direction = if command == sel!(moveUp:) {
            Direction::Up
        } else if command == sel!(moveDown:) {
            Direction::Down
        } else {
            return false;
        };
        if let Some((view, controls)) = owner.native_text.get().zip(owner.controls.get()) {
            if view.step(direction, controls).is_some() {
                return true;
            }
        }
        if let Some(index) = selection.step(direction) {
            if let Some(controls) = owner.controls.get() {
                controls.show_selection(Some(index));
            }
            return true;
        }
        false
    }

    pub(super) fn new(mtm: MainThreadMarker, owner: Weak<Owner>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(owner);
        // SAFETY: This calls NSObject's initializer on a freshly allocated delegate.
        unsafe { msg_send![super(this), init] }
    }

    pub(super) fn close_button(&self, mtm: MainThreadMarker) -> Retained<NSButton> {
        // SAFETY: This delegate implements the selector, and the owner retains
        // it for the button's lifetime. Action dispatch stays on the main thread.
        unsafe {
            NSButton::buttonWithTitle_target_action(
                ns_string!("Close"),
                Some(self),
                Some(sel!(closeNativeWakePanel:)),
                mtm,
            )
        }
    }

    pub(super) fn selection_buttons(
        &self,
        mtm: MainThreadMarker,
    ) -> (Retained<NSButton>, Retained<NSButton>) {
        // SAFETY: Both selectors and their action signatures are declared above;
        // the owner owns this delegate for the lifetime of both buttons.
        unsafe {
            (
                NSButton::buttonWithTitle_target_action(
                    ns_string!(""),
                    Some(self),
                    Some(sel!(useNativeWakeSelection:)),
                    mtm,
                ),
                NSButton::buttonWithTitle_target_action(
                    ns_string!("清除选区"),
                    Some(self),
                    Some(sel!(clearNativeWakeSelection:)),
                    mtm,
                ),
            )
        }
    }

    fn dismiss(&self) {
        if let Some(owner) = self.ivars().upgrade() {
            owner.hide();
        }
    }
}

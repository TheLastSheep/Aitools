//! One in-memory AX selection, scoped to the current native launcher wake.

use std::{cell::RefCell, thread};

use aitools_native::context::capture_wake_selection;

use objc2::{rc::Retained, MainThreadMarker};
use objc2_app_kit::{NSButton, NSTextInputClient, NSTextView};
use objc2_foundation::{ns_string, NSString};

use crate::panel_text_layers::rect;

use super::{Owner, Visibility, MAX_QUERY_BYTES};

/// Prepare hidden controls while the AX service reads the current foreground field.
/// Only the snapshot is sent off-thread; the caller's controls can be main-thread-bound.
pub(super) fn with_pre_focus_selection<T>(
    trace_id: &str,
    prepare_controls: impl FnOnce() -> T,
) -> (T, Option<String>) {
    let capture = || capture_wake_selection(trace_id, MAX_QUERY_BYTES);
    let (controls, result) = thread::scope(|scope| {
        let task = thread::Builder::new().spawn_scoped(scope, capture);
        let controls = prepare_controls();
        let result = match task {
            Ok(task) => task.join().ok(),
            Err(_) => Some(capture()),
        };
        (controls, result)
    });
    if std::env::var_os("AITOOLS_NATIVE_SELECTION_DIAGNOSTIC").is_some_and(|value| value == "1") {
        match &result {
            Some(Ok(selection)) => {
                eprintln!("Selection diagnostic: present={}", selection.is_some())
            }
            Some(Err(reason)) => eprintln!("Selection diagnostic: {reason}"),
            None => eprintln!("Selection diagnostic: worker failed"),
        }
    }
    (controls, result.and_then(Result::ok).flatten())
}

pub(super) struct SelectionChip {
    use_text: Retained<NSButton>,
    clear: Retained<NSButton>,
    draft: RefCell<Draft>,
}

#[derive(Default)]
struct Draft(Option<String>);

impl Draft {
    fn replace(&mut self, selection: Option<String>) {
        self.0 = selection.filter(|text| {
            text.len() <= MAX_QUERY_BYTES
                && !text.trim().is_empty()
                && !text.chars().any(|ch| {
                    ch.is_control()
                        || matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                })
        });
    }

    fn take_for(&mut self, empty: bool, composing: bool) -> Option<String> {
        if empty && !composing {
            self.0.take()
        } else {
            None
        }
    }

    fn title(&self) -> Option<String> {
        let mut chars = self.0.as_deref()?.chars();
        let mut title = String::from("选区：");
        title.extend(chars.by_ref().take(30));
        if chars.next().is_some() {
            title.push('…');
        }
        Some(title)
    }
}

impl SelectionChip {
    fn attach(owner: &Owner, mtm: MainThreadMarker) -> Option<Self> {
        let content = owner.standby.panel().contentView()?;
        let (use_text, clear) = owner.delegate.selection_buttons(mtm);
        use_text.setFrame(rect(20.0, 2.0, 358.0, 22.0));
        clear.setFrame(rect(384.0, 2.0, 78.0, 22.0));
        for button in [&use_text, &clear] {
            button.setRefusesFirstResponder(true);
            button.setHidden(true);
            content.addSubview(button);
        }
        Some(Self {
            use_text,
            clear,
            draft: RefCell::default(),
        })
    }

    fn refresh(&self) {
        let title = self.draft.borrow().title();
        if let Some(title) = title {
            self.use_text.setTitle(&NSString::from_str(&title));
            self.use_text.setHidden(false);
            self.clear.setHidden(false);
        } else {
            self.use_text.setHidden(true);
            self.clear.setHidden(true);
            self.use_text.setTitle(ns_string!(""));
        }
    }
}

impl Owner {
    pub(super) fn show_wake_selection(&self, mtm: MainThreadMarker, selected: Option<String>) {
        let mut draft = Draft::default();
        draft.replace(selected);
        if draft.0.is_none() {
            self.clear_wake_selection();
            return;
        }
        if self.wake_selection.get().is_none() {
            if let Some(chip) = SelectionChip::attach(self, mtm) {
                let _ = self.wake_selection.set(chip);
            }
        }
        if let Some(chip) = self.wake_selection.get() {
            chip.draft.replace(draft);
            chip.refresh();
        }
    }

    pub(super) fn clear_wake_selection(&self) {
        if let Some(chip) = self.wake_selection.get() {
            chip.draft.replace(Draft::default());
            chip.refresh();
        }
    }

    pub(super) fn use_wake_selection(&self) {
        if self.phase.get() != Visibility::Open {
            return;
        }
        let Some(chip) = self.wake_selection.get() else {
            return;
        };
        let Some(editor) = self
            .controls
            .get()
            .and_then(|controls| controls.field.currentEditor())
        else {
            return;
        };
        let Some(editor) = editor.downcast_ref::<NSTextView>() else {
            return;
        };
        let selected = chip
            .draft
            .borrow_mut()
            .take_for(editor.string().length() == 0, editor.hasMarkedText());
        if let Some(selected) = selected {
            chip.refresh();
            editor.setString(&NSString::from_str(&selected));
            self.update_results();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_016_wake_selection_is_explicit_bounded_and_single_use() {
        let mut draft = Draft::default();
        for invalid in [" ", "many\nlines", "override\u{202e}", &"界".repeat(342)] {
            draft.replace(Some(invalid.into()));
            assert!(draft.title().is_none());
        }
        let exact = "界".repeat(31);
        draft.replace(Some(exact.clone()));
        assert_eq!(draft.title(), Some(format!("选区：{}…", "界".repeat(30))));
        assert!(draft.take_for(false, false).is_none());
        assert!(draft.take_for(true, true).is_none());
        assert_eq!(draft.take_for(true, false), Some(exact));
        assert!(draft.take_for(true, false).is_none());
        draft.replace(Some("discard".into()));
        draft.replace(None);
        assert!(draft.take_for(true, false).is_none());
    }
}

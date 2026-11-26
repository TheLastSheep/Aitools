//! Main-thread native list editor. Only the latest edit is kept while the host works.

use std::{
    cell::RefCell,
    sync::mpsc::{self, Receiver, SyncSender},
};

use objc2_app_kit::{NSTextInputClient, NSTextView};
use objc2_foundation::{ns_string, NSString};

use super::{visible_result_rows::Direction, Controls, Owner, Visibility, MAX_QUERY_BYTES};
use crate::{
    native_text_protocol::{ListCommand, TextEvent},
    transient_list_protocol::encode_frame,
    visible_panel::ROWS,
};

#[derive(Default)]
enum View {
    #[default]
    Search,
    Starting,
    List(ListView),
    Complete,
}

struct ListView {
    query: Option<String>, // None represents an unframeable editor value.
    dirty: bool,
    selection: Option<ListCommand>,
    displayed: Option<(u64, usize)>,
    cursor: usize,
}

impl Default for ListView {
    fn default() -> Self {
        Self {
            query: Some(String::new()),
            dirty: false,
            selection: None,
            displayed: None,
            cursor: 0,
        }
    }
}

impl ListView {
    fn edit(&mut self, query: Option<String>) -> bool {
        if self.query == query {
            return false;
        }
        self.query = query;
        self.dirty = true;
        self.displayed = None;
        true
    }

    fn show(&mut self, revision: u64, count: usize) -> bool {
        if self.dirty || self.query.is_none() {
            return false;
        }
        self.cursor = 0;
        self.displayed = (count > 0).then_some((revision, count.min(ROWS)));
        true
    }

    fn step(&mut self, direction: Direction) -> Option<usize> {
        let (_, len) = self.displayed?;
        self.cursor = match direction {
            Direction::Up => self.cursor.saturating_sub(1),
            Direction::Down => (self.cursor + 1).min(len - 1),
        };
        Some(self.cursor)
    }

    fn queue_selection(&mut self, editor: &NSString) -> bool {
        let Some((revision, _)) = self.displayed else {
            return false;
        };
        if self
            .query
            .as_deref()
            .is_none_or(|query| *editor != *NSString::from_str(query))
        {
            return false;
        }
        self.displayed = None;
        self.selection = Some(ListCommand::Select {
            revision,
            index: self.cursor,
        });
        true
    }

    fn command(&mut self) -> Option<ListCommand> {
        self.selection.take().or_else(|| {
            if !std::mem::take(&mut self.dirty) {
                return None;
            }
            self.query
                .clone()
                .map(|query| ListCommand::Filter { query })
        })
    }
}

pub(super) struct NativeTextView {
    state: RefCell<View>,
    changed: SyncSender<()>,
}

impl NativeTextView {
    pub(super) fn new() -> (Self, Receiver<()>) {
        let (changed, events) = mpsc::sync_channel(1);
        (
            Self {
                state: RefCell::default(),
                changed,
            },
            events,
        )
    }

    pub(super) fn reset(&self) {
        self.state.replace(View::Search);
        let _ = self.changed.try_send(());
    }

    pub(super) fn start(&self, controls: &Controls) {
        self.state.replace(View::Starting);
        show_message(controls, "Loading plugin…");
    }

    /// Returns whether the plugin view consumed the edit instead of the catalog.
    pub(super) fn edit(&self, editor: &NSTextView, controls: &Controls) -> bool {
        let mut state = self.state.borrow_mut();
        let View::List(list) = &mut *state else {
            return !matches!(*state, View::Search);
        };
        if editor.hasMarkedText() {
            // Do not submit a filter for composition text. Recommit even if the
            // committed editor value later returns to its pre-composition value.
            list.edit(None);
            drop(state);
            controls.clear_rows();
            return true;
        }
        let value = editor.string();
        let query = (value.length() <= MAX_QUERY_BYTES)
            .then(|| value.to_string())
            .filter(|query| query.len() <= MAX_QUERY_BYTES)
            .filter(|query| {
                encode_frame(&ListCommand::Filter {
                    query: query.clone(),
                })
                .is_ok()
            });
        let changed = list.edit(query);
        drop(state);
        if changed {
            controls.clear_rows();
            let _ = self.changed.try_send(());
        }
        true
    }

    /// None delegates to catalog selection. Otherwise consumes Return.
    pub(super) fn submit(&self, editor: &NSTextView, controls: &Controls) -> Option<()> {
        let mut state = self.state.borrow_mut();
        match &mut *state {
            View::Search => return None,
            View::List(list) if list.displayed.is_some() => {
                let queued = list.queue_selection(&editor.string());
                drop(state);
                if queued {
                    controls.clear_rows();
                    let _ = self.changed.try_send(());
                }
            }
            _ => (),
        }
        Some(())
    }

    /// None delegates to catalog arrows. Empty/pending plugin results consume arrows.
    pub(super) fn step(&self, direction: Direction, controls: &Controls) -> Option<()> {
        let selected = match &mut *self.state.borrow_mut() {
            View::Search => return None,
            View::List(list) => list.step(direction),
            _ => None,
        };
        controls.show_selection(selected);
        Some(())
    }

    pub(super) fn command(&self) -> Option<ListCommand> {
        match &mut *self.state.borrow_mut() {
            View::List(list) => list.command(),
            _ => None,
        }
    }

    pub(super) fn apply(&self, event: TextEvent, controls: &Controls) {
        match event {
            TextEvent::Rows { revision, titles } => {
                let starting = matches!(*self.state.borrow(), View::Starting);
                if starting {
                    // Change editors' text while in Starting; do not recursively
                    // submit it as a search on initial entry.
                    controls
                        .field
                        .setPlaceholderString(Some(ns_string!("Filter plugin results")));
                    if let Some(editor) = controls.field.currentEditor() {
                        editor.setString(ns_string!(""));
                    }
                    self.state.replace(View::List(ListView::default()));
                }
                let shown = match &mut *self.state.borrow_mut() {
                    View::List(list) => list.show(revision, titles.len()),
                    _ => false,
                };
                if shown && titles.is_empty() {
                    show_message(controls, "No plugin results");
                } else if shown {
                    controls.clear_rows();
                    for (row, title) in controls.rows.iter().zip(titles) {
                        row.setStringValue(&NSString::from_str(&title));
                    }
                    controls.show_selection(Some(0));
                }
            }
            TextEvent::Complete { message } => {
                self.state.replace(View::Complete);
                show_message(controls, message.as_deref().unwrap_or("Plugin completed"));
            }
            TextEvent::Window {} | TextEvent::Destroyed {} | TextEvent::Retired {} => (),
        }
    }
}

fn show_message(controls: &Controls, message: &str) {
    controls.clear_rows();
    controls.rows[0].setStringValue(&NSString::from_str(message));
}

pub(super) fn active_for(owner: &Owner, wake: u64) -> bool {
    owner.phase.get() == Visibility::Open && owner.wake_number.get() == wake
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_016_native_text_latest_edit_rejects_inflight_rows_and_old_selection() {
        let mut list = ListView::default();
        assert!(list.show(1, 2));
        assert_eq!(list.step(Direction::Down), Some(1));
        assert!(list.edit(Some("one".into())));
        assert!(!list.queue_selection(ns_string!("one")));
        assert!(matches!(list.command(), Some(ListCommand::Filter { query }) if query == "one"));
        assert!(list.edit(Some("two".into())));
        assert!(!list.show(2, 2));
        assert!(list.edit(Some("three".into())));
        assert!(matches!(list.command(), Some(ListCommand::Filter { query }) if query == "three"));
        assert!(list.show(3, 2));
        assert!(!list.queue_selection(ns_string!("two")));
        assert_eq!(list.step(Direction::Down), Some(1));
        assert!(list.queue_selection(ns_string!("three")));
        assert!(matches!(
            list.command(),
            Some(ListCommand::Select {
                revision: 3,
                index: 1
            })
        ));
        assert!(list.command().is_none());
    }

    #[test]
    fn spec_016_native_text_empty_or_unframeable_edit_has_no_selectable_row() {
        let mut list = ListView::default();
        assert!(list.show(1, 0));
        assert!(!list.queue_selection(ns_string!("")));
        assert!(list.edit(None));
        assert!(list.command().is_none());
        assert!(!list.show(2, 3));
        assert!(list.edit(Some(String::new())));
        assert!(matches!(list.command(), Some(ListCommand::Filter { query }) if query.is_empty()));
        assert!(list.show(3, 1));
        assert!(list.queue_selection(ns_string!("")));
    }
}

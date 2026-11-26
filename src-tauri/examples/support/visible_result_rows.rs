//! Bounded selection over the rows actually rendered by the AppKit panel.

use crate::{transient_list_protocol::Request, visible_panel::ROWS};

use super::visible_editor_fixture::Action;

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Up,
    Down,
}

#[derive(Default)]
pub(super) struct ResultRows {
    editor: String,
    candidates: [Option<Action>; ROWS],
    len: usize,
    cursor: usize,
}

impl ResultRows {
    pub(super) fn for_editor(editor: String) -> Self {
        Self {
            editor,
            ..Self::default()
        }
    }

    pub(super) fn editor(&self) -> &str {
        &self.editor
    }

    pub(super) fn push(&mut self, candidate: Option<Action>) {
        if let Some(slot) = self.candidates.get_mut(self.len) {
            *slot = candidate;
            self.len += 1;
        }
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn contains_plugin(&self, plugin_id: &str, feature_code: &str) -> bool {
        self.candidates.iter().flatten().any(|entry| matches!(entry,
            Action::Plugin(Request::Enter { plugin, feature, .. } | Request::EnterRegex { plugin, feature, .. })
                if plugin == plugin_id && feature == feature_code))
    }

    pub(super) fn selected_index(&self) -> Option<usize> {
        (self.cursor < self.len).then_some(self.cursor)
    }

    pub(super) fn step(&mut self, direction: Direction) -> Option<usize> {
        self.selected_index()?;
        self.cursor = match direction {
            Direction::Up => self.cursor.saturating_sub(1),
            Direction::Down => (self.cursor + 1).min(self.len - 1),
        };
        Some(self.cursor)
    }

    pub(super) fn take_selected(&mut self) -> Option<Action> {
        let cursor = self.selected_index()?;
        self.candidates.get_mut(cursor)?.take()
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Direction, ResultRows, ROWS};
    use crate::transient_list_protocol::Request;

    #[test]
    fn spec_016_nav_clamps_to_rendered_rows_without_skipping_ineligible() {
        let mut rows = ResultRows::default();
        assert_eq!(rows.step(Direction::Down), None);
        rows.push(None);
        rows.push(Some(Action::Plugin(Request::Enter {
            plugin: "todo-legacy".into(),
            feature: "todo".into(),
            query: "todo".into(),
        })));
        assert_eq!(rows.step(Direction::Up), Some(0));
        assert!(rows.take_selected().is_none());
        assert_eq!(rows.step(Direction::Down), Some(1));
        assert_eq!(rows.step(Direction::Down), Some(1));
        assert!(
            matches!(rows.take_selected(), Some(Action::Plugin(Request::Enter { plugin, .. })) if plugin == "todo-legacy")
        );
        assert_eq!(rows.step(Direction::Up), Some(0));
    }

    #[test]
    fn spec_016_nav_does_not_select_unrendered_capacity_overflow() {
        let mut rows = ResultRows::default();
        for _ in 0..=ROWS {
            rows.push(None);
            rows.step(Direction::Down);
        }
        assert_eq!(rows.selected_index(), Some(ROWS - 1));
        assert_eq!(rows.step(Direction::Down), Some(ROWS - 1));
    }
}

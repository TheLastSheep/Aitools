//! Render index hits and publish the same ordered set to the native selection model.

use aitools_core::MatchResult;
use objc2_app_kit::{NSTextInputClient, NSTextView};
use objc2_foundation::{ns_string, NSString};

use super::{
    app_search::{AppHit, AppQuery},
    visible_editor_fixture::{completed_request, Action},
    visible_result_rows::ResultRows,
    Owner, Visibility, MAX_QUERY_BYTES,
};

impl Owner {
    pub(super) fn update_results(&self) {
        if self.phase.get() != Visibility::Open {
            return;
        }
        let Some(controls) = self.controls.get() else {
            return;
        };
        let Some(editor) = controls.field.currentEditor() else {
            return;
        };
        if let (Some(view), Some(editor)) =
            (self.native_text.get(), editor.downcast_ref::<NSTextView>())
        {
            if view.edit(editor, controls) {
                return;
            }
        }
        let value = editor.string();
        if !self.edited.replace(true) {
            let first_j = *value == *ns_string!("j");
            self.emit(format_args!("edited {first_j}"));
        }
        let selection = self.fixture_selection.get();
        if selection.is_some_and(|selection| selection.is_indexed())
            && editor
                .downcast_ref::<NSTextView>()
                .is_some_and(|editor| editor.hasMarkedText())
        {
            controls.clear_rows();
            if let Some(selection) = selection {
                selection.reset();
            }
            return;
        }
        let query = if value.length() <= MAX_QUERY_BYTES {
            value.to_string()
        } else {
            String::new()
        };
        let mut rows = controls.rows.iter();
        let bounded = if query.len() <= MAX_QUERY_BYTES {
            query
        } else {
            String::new()
        };
        // A duplicate editor notification must not erase already appended app rows.
        if selection
            .is_some_and(|selection| selection.is_packaged() && selection.has_editor(&bounded))
        {
            return;
        }
        let mut rendered = ResultRows::for_editor(bounded.clone());
        let query = bounded.trim();
        if let Some((selection, hits)) = selection.and_then(|selection| {
            selection
                .completions(&self.catalog.index, query)
                .map(|hits| (selection, hits))
        }) {
            let mut ready = hits.into_iter().filter_map(|hit| {
                completed_request(hit, query).map(|request| (hit.label, request))
            });
            for row in rows {
                if let Some((label, request)) = ready.next() {
                    row.setStringValue(&NSString::from_str(label));
                    rendered.push(Some(Action::Plugin(request)));
                } else {
                    row.setStringValue(ns_string!(""));
                }
            }
            controls.show_selection(rendered.selected_index());
            selection.render(rendered);
            if selection.queue_apps(self.wake_number.get(), &bounded) {
                self.notify_preview();
            }
            return;
        }
        let hits = if query.is_empty() {
            Vec::new()
        } else {
            self.catalog.index.search_checked(query).unwrap_or_default()
        };
        let mut first = true;
        for hit in hits {
            let Some(meta) = self
                .catalog
                .index
                .feature_meta(&hit.plugin_id, &hit.feature_code)
            else {
                continue;
            };
            let Some(row) = rows.next() else { break };
            row.setStringValue(&NSString::from_str(&meta.label));
            let first_row = std::mem::take(&mut first);
            rendered.push(selection.and_then(|selection| {
                (first_row || selection.is_indexed())
                    .then(|| selection.bind(&value, query, &hit))
                    .flatten()
                    .map(Action::Plugin)
            }));
            if query == "json"
                && hit.plugin_id == "json-codec"
                && meta.label == "JSON Formatter & Codec"
                && !self.fixture_found.replace(true)
            {
                self.emit(format_args!("fixture_hit"));
            }
        }
        for row in rows {
            row.setStringValue(ns_string!(""));
        }
        if let Some(selection) = selection {
            if selection.is_indexed() {
                controls.show_selection(rendered.selected_index());
            }
            selection.render(rendered);
        }
    }

    pub(super) fn apply_background_results(
        &self,
        query: &AppQuery,
        regex: Vec<MatchResult>,
        apps: Vec<AppHit>,
    ) {
        if self.phase.get() != Visibility::Open || self.wake_number.get() != query.wake {
            return;
        }
        let Some(controls) = self.controls.get() else {
            return;
        };
        let Some(editor) = controls.field.currentEditor() else {
            return;
        };
        if editor
            .downcast_ref::<NSTextView>()
            .is_none_or(|view| view.hasMarkedText())
            || *editor.string() != *NSString::from_str(&query.editor)
        {
            return;
        }
        if let Some(selection) = self.fixture_selection.get() {
            selection.append_background(query, regex, apps, &self.catalog.index, controls);
        }
    }
}

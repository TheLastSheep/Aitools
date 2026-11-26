//! Bind and submit the currently displayed AppKit editor selection.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    sync::mpsc::{self, Receiver, SyncSender},
};

use aitools_core::{FeatureSearchIndex, LiteralAliasHit, MatchResult};
use aitools_native::macos_application_action::InstalledApplication;
use anyhow::{ensure, Context};
use dispatch2::{run_on_main, MainThreadBound};
use objc2::{rc::autoreleasepool, MainThreadMarker};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSStandardKeyBindingResponding};
use objc2_foundation::{ns_string, NSArray, NSPoint, NSString};

use crate::transient_list_protocol::{self as wire, Request};

use super::{
    app_search::{AppHit, AppQueries, AppQuery},
    visible_result_rows::{Direction, ResultRows},
    Owner, Visibility,
};

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub plugin: &'static str,
    pub feature: &'static str,
    pub query: &'static str,
}

pub(super) enum Policy {
    Exact(Target),
    IndexedPlugin { html_plugins: HashSet<String> },
    IndexedText { preload_plugins: HashSet<String> },
    Packaged { plugins: HashSet<String> },
}

pub(super) enum Action {
    Plugin(Request),
    Application(InstalledApplication),
}

pub(super) struct Submission {
    pub action: Action,
    pub wake: u64,
}

impl Submission {
    pub(super) fn into_plugin(self) -> anyhow::Result<(Request, u64)> {
        match self.action {
            Action::Plugin(request) => Ok((request, self.wake)),
            Action::Application(_) => anyhow::bail!("application action in a plugin-only fixture"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Accepted {
    Plugin,
    Application,
}

pub(super) struct Selection {
    policy: Policy,
    rendered: RefCell<ResultRows>,
    apps: RefCell<AppQueries>,
    accepted: SyncSender<Submission>,
    busy: Cell<bool>,
    hide_after_submit: bool,
}

impl Selection {
    pub(super) fn bind(&self, raw: &NSString, query: &str, hit: &MatchResult) -> Option<Request> {
        let eligible = match &self.policy {
            Policy::Exact(target) => {
                query == target.query
                    && hit.plugin_id == target.plugin
                    && hit.feature_code == target.feature
                    && hit.match_type == "exact"
            }
            Policy::IndexedPlugin { html_plugins } => {
                html_plugins.contains(&hit.plugin_id) && can_submit_plugin_text(query, hit)
            }
            Policy::IndexedText { preload_plugins } => {
                preload_plugins.contains(&hit.plugin_id) && can_submit_plugin_text(query, hit)
            }
            Policy::Packaged { .. } => false,
        };
        (eligible && *raw == *NSString::from_str(query)).then(|| Request::Enter {
            plugin: hit.plugin_id.clone(),
            feature: hit.feature_code.clone(),
            query: query.to_owned(),
        })
    }

    pub(super) fn completions<'a>(
        &self,
        index: &'a FeatureSearchIndex,
        query: &str,
    ) -> Option<Vec<LiteralAliasHit<'a>>> {
        let Policy::Packaged { plugins } = &self.policy else {
            return None;
        };
        Some(
            index
                .search_literal_aliases(query, |plugin, feature| {
                    can_launch_plugin(plugin, feature)
                        && plugin.len() <= super::MAX_QUERY_BYTES
                        && feature.len() <= super::MAX_QUERY_BYTES
                        && plugins.contains(plugin)
                })
                .unwrap_or_default(),
        )
    }

    pub(super) fn render(&self, rows: ResultRows) {
        self.rendered.replace(rows);
    }

    pub(super) fn reset(&self) {
        self.apps.borrow_mut().clear();
        self.render(ResultRows::default());
    }

    pub(super) fn has_editor(&self, editor: &str) -> bool {
        self.rendered.borrow().editor() == editor
    }

    pub(super) fn queue_apps(&self, wake: u64, editor: &str) -> bool {
        !self.busy.get() && self.apps.borrow_mut().edit(wake, editor)
    }

    pub(super) fn take_app_query(&self) -> Option<AppQuery> {
        self.apps.borrow_mut().take()
    }

    pub(super) fn append_background(
        &self,
        query: &AppQuery,
        regex: Vec<MatchResult>,
        apps: Vec<AppHit>,
        index: &FeatureSearchIndex,
        controls: &crate::visible_panel::Controls,
    ) {
        let mut rows = self.rendered.borrow_mut();
        if !self.apps.borrow().accepts(query) || rows.editor() != query.editor {
            return;
        }
        if let Policy::Packaged { plugins } = &self.policy {
            for hit in regex {
                let Some(row) = controls.rows.get(rows.len()) else {
                    break;
                };
                if hit.match_type != "regex"
                    || !plugins.contains(&hit.plugin_id)
                    || rows.contains_plugin(&hit.plugin_id, &hit.feature_code)
                    || !can_launch_plugin(&hit.plugin_id, &hit.feature_code)
                {
                    continue;
                }
                let Some(meta) = index.feature_meta(&hit.plugin_id, &hit.feature_code) else {
                    continue;
                };
                let request = Request::EnterRegex {
                    plugin: hit.plugin_id,
                    feature: hit.feature_code,
                    query: query.editor.clone(),
                };
                if wire::encode_frame(&request).is_ok() {
                    row.setStringValue(&NSString::from_str(&meta.label));
                    rows.push(Some(Action::Plugin(request)));
                }
            }
        }
        for (field, hit) in controls.rows.iter().skip(rows.len()).zip(apps) {
            field.setStringValue(&NSString::from_str(&hit.label));
            rows.push(Some(Action::Application(hit.target)));
        }
        controls.show_selection(rows.selected_index());
    }

    pub(super) fn is_packaged(&self) -> bool {
        matches!(self.policy, Policy::Packaged { .. })
    }

    pub(super) fn is_indexed(&self) -> bool {
        !matches!(self.policy, Policy::Exact(_))
    }

    pub(super) fn step(&self, direction: Direction) -> Option<usize> {
        if !self.is_indexed() {
            return None;
        }
        self.rendered.borrow_mut().step(direction)
    }

    pub(super) fn hide_after_submit(&self) -> bool {
        self.hide_after_submit
    }

    pub(super) fn rearm(&self) {
        self.busy.set(false);
    }

    pub(super) fn submit(&self, text: &NSString, wake: u64) -> Option<Accepted> {
        if self.busy.get() {
            return None;
        }
        // A Return must still refer to the query bound to the selected, rendered row.
        let mut rows = self.rendered.borrow_mut();
        if *text != *NSString::from_str(rows.editor()) {
            return None;
        }
        let action = rows.take_selected()?;
        let accepted = match &action {
            Action::Plugin(request) => {
                wire::encode_frame(request).ok()?;
                Accepted::Plugin
            }
            Action::Application(_) if self.is_packaged() => Accepted::Application,
            Action::Application(_) => return None,
        };
        self.accepted.try_send(Submission { action, wake }).ok()?;
        self.apps.borrow_mut().clear();
        if self.is_indexed() {
            self.busy.set(true);
        }
        Some(accepted)
    }
}

fn can_submit_plugin_text(query: &str, hit: &MatchResult) -> bool {
    hit.match_type == "exact"
        && !query.is_empty()
        && query.len() <= super::MAX_QUERY_BYTES
        && can_launch_plugin(&hit.plugin_id, &hit.feature_code)
}

fn can_launch_plugin(plugin: &str, feature: &str) -> bool {
    plugin != "system-apps" && !feature.starts_with("app:") && !feature.starts_with("macro:")
}

pub(super) fn completed_request(hit: LiteralAliasHit<'_>, query: &str) -> Option<Request> {
    let alias = if hit.alias.eq_ignore_ascii_case(query) {
        query
    } else {
        hit.alias
    };
    let request = Request::Enter {
        plugin: hit.plugin_id.into(),
        feature: hit.feature_code.into(),
        query: alias.into(),
    };
    wire::encode_frame(&request).ok()?;
    Some(request)
}

pub(super) fn install(owner: &Owner, target: Target) -> anyhow::Result<Receiver<Submission>> {
    install_with_dismissal(owner, Policy::Exact(target), false)
}

pub(super) fn install_with_dismissal(
    owner: &Owner,
    policy: Policy,
    hide_after_submit: bool,
) -> anyhow::Result<Receiver<Submission>> {
    let (accepted, selected) = mpsc::sync_channel(1);
    owner
        .fixture_selection
        .set(Selection {
            policy,
            accepted,
            busy: Cell::new(false),
            rendered: RefCell::default(),
            apps: RefCell::default(),
            hide_after_submit,
        })
        .map_err(|_| anyhow::anyhow!("editor selection already installed"))?;
    Ok(selected)
}

pub(super) fn select_query(
    owner: &MainThreadBound<&Owner>,
    selected: &Receiver<Submission>,
    query: &str,
) -> anyhow::Result<Submission> {
    let dispatch_return =
        |query| run_on_main(|mtm| autoreleasepool(|_| type_and_return(owner.get(mtm), mtm, query)));
    dispatch_return("aitools-split-fixture-no-match")?;
    ensure!(
        selected.try_recv().is_err(),
        "unmatched Return submitted work"
    );
    dispatch_return(query)?;
    selected
        .try_recv()
        .context("AppKit Return did not submit the exact fixture row")
}

pub(super) fn check_hidden(owner: &Owner) -> anyhow::Result<()> {
    let panel = owner.standby.panel();
    ensure!(
        !panel.isVisible() && !panel.isKeyWindow(),
        "fixture presented the panel"
    );
    Ok(())
}

fn type_and_return(owner: &Owner, mtm: MainThreadMarker, query: &str) -> anyhow::Result<()> {
    let panel = owner.standby.panel();
    let controls = owner.prepare_controls(mtm);
    owner.phase.set(Visibility::Open);
    controls.clear();
    // This fixture already has a dedicated framed observation channel.
    owner.edited.set(true);
    // SAFETY: nil is a valid sender when selecting a local field.
    unsafe { controls.field.selectText(None) };
    let editor = controls
        .field
        .currentEditor()
        .context("no native field editor")?;
    let query = NSString::from_str(query);
    // SAFETY: NSText accepts the NSString as input. This is a local editor, not a posted event.
    unsafe { editor.insertText(&query) };
    ensure!(
        *editor.string() == *query,
        "native editor did not receive fixture input"
    );
    let enter = ns_string!("\r");
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::empty(), 0.0,
        panel.windowNumber(), None, enter, enter, false, 36,
    ).context("could not build local Return event")?;
    editor.interpretKeyEvents(&NSArray::from_retained_slice(&[event]));
    owner.phase.set(Visibility::Idle);
    ensure!(
        panel.makeFirstResponder(None),
        "could not detach native field editor"
    );
    check_hidden(owner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_016_native_completion_dispatches_alias_only_for_current_editor() {
        let (accepted, selected) = mpsc::sync_channel(1);
        let selection = Selection {
            policy: Policy::Packaged {
                plugins: HashSet::from(["todo-legacy".into()]),
            },
            rendered: RefCell::default(),
            apps: RefCell::default(),
            accepted,
            busy: Cell::new(false),
            hide_after_submit: false,
        };
        let hit = LiteralAliasHit {
            plugin_id: "todo-legacy",
            feature_code: "todo",
            label: "ToDo",
            alias: "ToDo",
        };
        let mut rows = ResultRows::for_editor("tod".into());
        rows.push(completed_request(hit, "tod").map(Action::Plugin));
        selection.render(rows);
        assert!(selection.submit(ns_string!("ToDo"), 10).is_none()); // Aliases are not the displayed editor.
        assert!(selection.submit(ns_string!("todo list"), 10).is_none()); // Editing invalidates an old row.
        assert!(selected.try_recv().is_err());
        assert!(selection.submit(ns_string!("tod"), 11).is_some());
        let submission = selected.try_recv().unwrap();
        assert_eq!(submission.wake, 11);
        assert!(
            matches!(submission.into_plugin().unwrap().0, Request::Enter { plugin, feature, query } if plugin == "todo-legacy" && feature == "todo" && query == "ToDo")
        );
        assert!(
            matches!(completed_request(hit, "todo"), Some(Request::Enter { query, .. }) if query == "todo")
        );
        let oversized = "\"".repeat(600);
        assert!(completed_request(
            LiteralAliasHit {
                alias: &oversized,
                ..hit
            },
            "\""
        )
        .is_none());
    }

    #[test]
    fn spec_016_indexed_submission_keeps_epoch_and_waits_for_rearm() {
        let (accepted, selected) = mpsc::sync_channel(1);
        let selection = Selection {
            policy: Policy::IndexedPlugin {
                html_plugins: HashSet::from(["todo-legacy".into()]),
            },
            rendered: RefCell::default(),
            apps: RefCell::default(),
            accepted,
            busy: Cell::new(false),
            hide_after_submit: true,
        };
        let render = || {
            let mut rows = ResultRows::for_editor("todo".into());
            rows.push(Some(Action::Plugin(Request::Enter {
                plugin: "todo-legacy".into(),
                feature: "open".into(),
                query: "todo".into(),
            })));
            selection.render(rows);
        };
        let text = ns_string!("todo");
        render();
        assert!(selection
            .submit(ns_string!("stale editor value"), 3)
            .is_none());
        assert!(selection.submit(text, 4).is_some());
        let submitted = selected.try_recv().unwrap();
        assert_eq!(submitted.wake, 4);
        assert!(
            matches!(submitted.into_plugin().unwrap().0, Request::Enter { query, .. } if query == "todo")
        );
        render();
        assert!(selection.submit(text, 5).is_none());
        assert!(selected.try_recv().is_err());
        selection.rearm();
        assert!(selection.submit(text, 5).is_some());
        assert_eq!(selected.try_recv().unwrap().wake, 5);
    }
}

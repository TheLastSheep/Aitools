//! One installed preload action and its privately owned visible list snapshot.

use aitools_js_bridge::ListItem;
use tracing::info_span;

use crate::{
    plugin_launch::{enter_action, export_mode},
    LaunchResult, PluginError, PluginSessionManager,
};

const NATIVE_TEXT_ROWS: usize = 6;
const TITLE_BYTES: usize = 64;
const MESSAGE_BYTES: usize = 220;

/// Initial outcome of the private native text companion.
#[doc(hidden)]
pub enum NativeText<'a> {
    List(NativeList<'a>),
    Complete { message: Option<String> },
    Window { label: String },
}

/// Controls whether an indexed installed alias can open its declared main entry.
#[derive(Clone, Copy, PartialEq, Eq)]
#[doc(hidden)]
pub enum NativeRoute {
    TextOnly,
    Automatic,
}

/// Whether selection kept the existing list open.
#[doc(hidden)]
pub enum NativeSelection {
    Retained,
    Complete { message: Option<String> },
}

/// The companion is the sole holder of list identity and selectable payloads.
#[doc(hidden)]
pub struct NativeList<'a> {
    sessions: &'a PluginSessionManager,
    plugin: &'a str,
    feature: &'a str,
    trace_id: &'a str,
    session: Option<String>,
    revision: u64,
    items: Vec<ListItem>,
}

impl PluginSessionManager {
    /// Resolves an exact installed alias in the no-main companion.
    ///
    /// # Errors
    /// Rejects stale rows, Wasm, and features without an allowed explicit route.
    #[doc(hidden)]
    pub fn begin_companion_native_plugin<'a>(
        &'a self,
        plugin: &'a str,
        feature: &'a str,
        query: &str,
        trace_id: &'a str,
        route: NativeRoute,
    ) -> crate::Result<NativeText<'a>> {
        let _span = info_span!("native_text_enter", %trace_id, plugin_id = %plugin).entered();
        let installed = self.checked_companion_text(plugin, feature, query, true)?;
        self.begin_checked(installed, plugin, feature, query, trace_id, route)
    }

    /// Launches an installed matching regex action through the packaged owner/worker route.
    ///
    /// # Errors
    /// Rejects stale or non-regex actions, Wasm, and unavailable native companion routes.
    #[doc(hidden)]
    pub fn begin_companion_native_regex<'a>(
        &'a self,
        plugin: &'a str,
        feature: &'a str,
        query: &str,
        trace_id: &'a str,
    ) -> crate::Result<NativeText<'a>> {
        let _span = info_span!("native_regex_enter", %trace_id, plugin_id = %plugin).entered();
        let installed = self.checked_companion_regex(plugin, feature, query)?;
        self.begin_checked(
            installed,
            plugin,
            feature,
            query,
            trace_id,
            NativeRoute::Automatic,
        )
    }

    fn begin_checked<'a>(
        &'a self,
        installed: aitools_core::LoadedPlugin,
        plugin: &'a str,
        feature: &'a str,
        query: &str,
        trace_id: &'a str,
        route: NativeRoute,
    ) -> crate::Result<NativeText<'a>> {
        let _permit = self.plugin_enablement.enter(plugin)?;
        let unsupported =
            || PluginError::InvalidInput("no supported native companion route".into());
        if installed.wasm_entry.is_some() {
            return Err(unsupported());
        }
        let preload = if installed.v1.is_some() && installed.preload.is_some() {
            let (runtime, info) = self
                .get_or_load_preload_session(plugin)
                .map_err(|err| PluginError::Execution(err.message))?;
            match export_mode(&info, feature, None) {
                Some("list") => Some((runtime, true)),
                Some("none") => Some((runtime, false)),
                _ => None,
            }
        } else {
            None
        };
        let Some((runtime, is_list)) = preload else {
            if route != NativeRoute::Automatic
                || installed.main.is_none()
                || (installed.v1.is_none() && installed.preload.is_some())
            {
                return Err(unsupported());
            }
            let LaunchResult::OpenedWindow {
                plugin_id,
                window_label,
                ..
            } = self.launch_item(feature, plugin, query, None, Some(trace_id), None)?
            else {
                return Err(unsupported());
            };
            if plugin_id != plugin {
                return Err(unsupported());
            }
            return Ok(NativeText::Window {
                label: window_label,
            });
        };
        let action = enter_action(&installed, feature, query, None);
        match self.enter_headless(&installed, &runtime, action, is_list, None)? {
            LaunchResult::ListMode {
                session_id, items, ..
            } => Ok(NativeText::List(NativeList {
                sessions: self,
                plugin,
                feature,
                trace_id,
                session: Some(session_id),
                revision: 1,
                items: bounded(items),
            })),
            LaunchResult::ExecutedHeadless { message, .. } => Ok(NativeText::Complete {
                message: message.and_then(|s| plain(&s, MESSAGE_BYTES)),
            }),
            _ => Err(unsupported()),
        }
    }
}

impl NativeList<'_> {
    /// Returns the selectable revision and its ordered presentation titles.
    pub fn snapshot(&self) -> (u64, Vec<String>) {
        let titles = self
            .items
            .iter()
            .map(|item| plain(&item.title, TITLE_BYTES).unwrap_or_else(|| "Untitled result".into()))
            .collect();
        (self.revision, titles)
    }

    /// Replaces the current snapshot using the session's original action.
    pub fn filter(&mut self, query: &str) -> crate::Result<()> {
        if query.len() > 1_024 {
            return Err(PluginError::InvalidInput(
                "native filter exceeds limit".into(),
            ));
        }
        let _span =
            info_span!("native_text_filter", trace_id = %self.trace_id, plugin_id = %self.plugin)
                .entered();
        let session = self.session.as_deref().ok_or_else(inactive)?;
        self.items.clear();
        let result =
            self.sessions
                .search_list_mode(session, self.plugin, self.feature, query, None)?;
        self.replace(result.items)
    }

    /// Dispatches only the exact current snapshot row; no client payload is accepted.
    pub fn select(&mut self, revision: u64, index: usize) -> crate::Result<NativeSelection> {
        let session = self.session.as_deref().ok_or_else(inactive)?;
        let item = self
            .items
            .get(index)
            .filter(|_| revision == self.revision)
            .ok_or_else(inactive)?;
        let item = serde_json::to_value(item)?;
        self.items.clear();
        let _span =
            info_span!("native_text_select", trace_id = %self.trace_id, plugin_id = %self.plugin)
                .entered();
        let selected =
            self.sessions
                .select_list_item(session, self.plugin, self.feature, item, index)?;
        if selected.out_plugin == Some(true) || selected.hide_main == Some(true) {
            if selected.out_plugin == Some(true) {
                self.session.take();
            } else {
                self.dismiss()?;
            }
            Ok(NativeSelection::Complete {
                message: selected.message.and_then(|s| plain(&s, MESSAGE_BYTES)),
            })
        } else {
            self.replace(selected.items.unwrap_or_default())?;
            Ok(NativeSelection::Retained)
        }
    }

    /// Releases the exact session before normal worker exit.
    pub fn close(mut self) -> crate::Result<()> {
        self.dismiss()
    }

    fn dismiss(&mut self) -> crate::Result<()> {
        let _span =
            info_span!("native_text_dismiss", trace_id = %self.trace_id, plugin_id = %self.plugin)
                .entered();
        if let Some(session) = self.session.take() {
            if !self
                .sessions
                .dismiss_list_session(self.plugin, self.feature, &session)?
            {
                return Err(inactive());
            }
        }
        Ok(())
    }

    fn replace(&mut self, items: Vec<ListItem>) -> crate::Result<()> {
        self.revision = self.revision.checked_add(1).ok_or_else(inactive)?;
        self.items = bounded(items);
        Ok(())
    }
}

fn inactive() -> PluginError {
    PluginError::NotFound("native list snapshot is not selectable".into())
}

fn bounded(items: Vec<ListItem>) -> Vec<ListItem> {
    // Consume the source rather than keeping the capacity of a large plugin result.
    let mut visible = Vec::with_capacity(items.len().min(NATIVE_TEXT_ROWS));
    visible.extend(items.into_iter().take(NATIVE_TEXT_ROWS));
    visible
}

fn plain(value: &str, limit: usize) -> Option<String> {
    let mut text = String::new();
    for ch in value.trim().chars().filter(|ch| !ch.is_control() && !matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
        if text.len() + ch.len_utf8() > limit {
            break;
        }
        text.push(ch);
    }
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "companion_native_text/regex_tests.rs"]
mod regex_tests;

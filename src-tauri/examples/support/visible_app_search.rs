//! Off-main application completions and a one-slot, main-thread edit mailbox.

use std::{path::PathBuf, time::Instant};

use aitools_native::{
    app_catalog::{AppCatalog, LauncherApp},
    macos_application_action::InstalledApplication,
};

use crate::visible_panel::ROWS;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct AppQuery {
    pub wake: u64,
    pub editor: String,
    revision: u64,
}

#[derive(Default)]
pub(super) struct AppQueries {
    revision: u64,
    latest: Option<AppQuery>,
    pending: bool,
}

impl AppQueries {
    pub(super) fn edit(&mut self, wake: u64, editor: &str) -> bool {
        if editor.trim().is_empty() || editor.chars().any(char::is_control) {
            self.clear();
            return false;
        }
        if self
            .latest
            .as_ref()
            .is_some_and(|q| q.wake == wake && q.editor == editor)
        {
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        self.latest = Some(AppQuery {
            wake,
            editor: editor.into(),
            revision: self.revision,
        });
        self.pending = true;
        true
    }

    pub(super) fn take(&mut self) -> Option<AppQuery> {
        std::mem::take(&mut self.pending)
            .then(|| self.latest.clone())
            .flatten()
    }

    pub(super) fn accepts(&self, query: &AppQuery) -> bool {
        self.latest.as_ref() == Some(query)
    }

    pub(super) fn clear(&mut self) {
        self.latest = None;
        self.pending = false;
    }
}

pub(super) struct AppHit {
    pub label: String,
    pub target: InstalledApplication,
}

#[derive(Default)]
pub(super) struct AppSearch(Option<AppCatalog>);

impl AppSearch {
    pub(super) fn complete(&mut self, query: &AppQuery) -> Vec<AppHit> {
        let trace_id = format!("native-wake-{}-{}", std::process::id(), query.wake);
        let _span = tracing::info_span!("native_app_search", %trace_id, plugin_id = "system-apps")
            .entered();
        if self.0.is_none() {
            let Some(profile) = preview_home() else {
                return Vec::new();
            };
            self.0 = Some(AppCatalog::with_roots(vec![
                PathBuf::from("/Applications"),
                PathBuf::from("/System/Applications"),
                PathBuf::from("/System/Cryptexes/App/System/Applications"),
                profile.join("Applications"),
            ]));
        }
        let Some(Ok(apps)) = self
            .0
            .as_mut()
            .map(|catalog| catalog.snapshot(Instant::now()))
        else {
            return Vec::new();
        };
        completions(apps, &query.editor)
    }
}

fn preview_home() -> Option<PathBuf> {
    #[cfg(feature = "native-preview")]
    {
        crate::native_preview_entry::profile().ok()
    }
    #[cfg(not(feature = "native-preview"))]
    {
        None
    }
}

fn completions(apps: &[LauncherApp], editor: &str) -> Vec<AppHit> {
    let query = editor.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut matches: Vec<_> = apps
        .iter()
        .enumerate()
        .filter_map(|(ordinal, app)| {
            let rank = std::iter::once(&app.name)
                .chain(&app.aliases)
                .filter_map(|alias| rank(&alias.to_lowercase(), &query))
                .min()?;
            Some((rank, ordinal, app))
        })
        .collect();
    matches.sort_unstable_by_key(|&(rank, ordinal, _)| (rank, ordinal));
    matches
        .into_iter()
        .filter_map(|(_, _, app)| {
            let target = InstalledApplication::from_catalog(app)?;
            let label: String = app
                .name
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect();
            (!label.trim().is_empty()).then(|| AppHit {
                label: format!("{label} · 应用"),
                target,
            })
        })
        .take(ROWS)
        .collect()
}

fn rank(alias: &str, query: &str) -> Option<u8> {
    if alias == query {
        Some(0)
    } else if alias.starts_with(query) {
        Some(1)
    } else if alias.contains(query) {
        Some(2)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_016_app_results_are_scoped_to_committed_edit_and_wake() {
        let mut queries = AppQueries::default();
        assert!(!queries.edit(5, " "));
        assert!(queries.take().is_none());
        assert!(queries.edit(5, "Calc"));
        let original = queries.take().unwrap();
        assert!(!queries.edit(5, "Calc"));
        assert!(queries.accepts(&original));
        assert!(queries.edit(5, "Calendar"));
        assert!(queries.edit(5, "Calc"));
        assert!(!queries.accepts(&original));
        let same_text = queries.take().unwrap();
        assert_eq!(same_text.editor, "Calc");
        queries.clear(); // dismissal or marked text invalidates pending work
        assert!(!queries.accepts(&same_text));
        assert!(queries.edit(6, "Calc"));
        assert!(!queries.accepts(&same_text));
        let next_wake = queries.take().unwrap();
        assert!(queries.accepts(&next_wake));
    }

    #[test]
    fn spec_016_app_search_matches_catalog_names_not_paths() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let bundle = root.join("Not A Search Alias.app");
        std::fs::create_dir_all(bundle.join("Contents"))?;
        std::fs::write(bundle.join("Contents/Info.plist"), b"fixture")?;
        let apps = [LauncherApp {
            name: "计算器".into(),
            path: bundle.to_string_lossy().into_owned(),
            aliases: vec!["Calculator".into()],
            bundle_id: Some("dev.aitools.test.calc".into()),
            icon_path: None,
        }];
        for query in [" CALC ", "计算", "culator"] {
            assert_eq!(completions(&apps, query)[0].label, "计算器 · 应用");
        }
        assert!(completions(&apps, "Not A Search Alias").is_empty());
        assert!(completions(&apps, &apps[0].path).is_empty());
        Ok(())
    }
}

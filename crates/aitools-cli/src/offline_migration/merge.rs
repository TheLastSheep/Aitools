use super::{
    contract::{Counts, Snapshot},
    generation::{State, StatePlugin},
};
use crate::Result;

pub(super) fn merge(state: &State, snapshot: &Snapshot) -> Result<(State, Counts, Counts, Counts)> {
    let mut merged = state.clone();
    let mut additions = Counts::default();
    let mut identical = Counts::default();
    let mut conflicts = Counts::default();
    if let Some(theme) = &snapshot.settings.theme {
        match &merged.settings.theme {
            None => {
                merged.settings.theme = Some(theme.clone());
                additions.settings += 1;
            }
            Some(current) if current == theme => identical.settings += 1,
            Some(_) => conflicts.settings += 1,
        }
    }
    for selection in &snapshot.plugins {
        // A source namespace may not be silently remapped after its first import.
        let source_match = merged.plugins.iter().position(|p| {
            p.source == snapshot.source
                && p.selection.source_plugin_id == selection.source_plugin_id
        });
        let target_match = merged
            .plugins
            .iter()
            .position(|p| p.selection.target_plugin_id == selection.target_plugin_id);
        if let Some(index) = target_match {
            let target = &mut merged.plugins[index];
            if target.source != snapshot.source
                || target.selection.source_plugin_id != selection.source_plugin_id
                || source_match != Some(index)
            {
                conflicts.plugins += 1;
                continue;
            }
            identical.plugins += 1;
            for document in &selection.documents {
                match target
                    .selection
                    .documents
                    .iter()
                    .find(|d| d.id == document.id)
                {
                    // Revisions are provenance only. Keep original provenance on a value-identical no-op.
                    Some(current) if current.value == document.value => identical.documents += 1,
                    Some(_) => conflicts.documents += 1,
                    None => {
                        target.selection.documents.push(document.clone());
                        additions.documents += 1;
                    }
                }
            }
            for attachment in &selection.attachments {
                match target
                    .selection
                    .attachments
                    .iter()
                    .find(|a| a.id == attachment.id)
                {
                    Some(current) if current == attachment => identical.attachments += 1,
                    Some(_) => conflicts.attachments += 1,
                    None => {
                        target.selection.attachments.push(attachment.clone());
                        additions.attachments += 1;
                    }
                }
            }
        } else if source_match.is_some() {
            conflicts.plugins += 1;
        } else {
            additions.plugins += 1;
            additions.documents += selection.documents.len();
            additions.attachments += selection.attachments.len();
            merged.plugins.push(StatePlugin {
                source: snapshot.source.clone(),
                selection: selection.clone(),
            });
        }
    }
    merged.plugins.sort_by(|a, b| {
        a.selection
            .target_plugin_id
            .cmp(&b.selection.target_plugin_id)
    });
    for plugin in &mut merged.plugins {
        plugin.selection.documents.sort_by(|a, b| a.id.cmp(&b.id));
        plugin.selection.attachments.sort_by(|a, b| a.id.cmp(&b.id));
    }
    merged.validate()?;
    Ok((merged, additions, identical, conflicts))
}

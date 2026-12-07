//! Adapter for explicitly selected, offline zTools single-record JSON exports.
//! The selection manifest is aitools-defined; raw records follow the native export shape.

use std::{collections::BTreeSet, path::Path};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    contract::{
        validate_source_rev, SelectedDocument, Selection, Settings, Snapshot, Source, MAX_ITEMS,
        MAX_JSON, MAX_RECORD,
    },
    filesystem::{disjoint, new_path, read_bytes, regular_path},
    invalid, strict_json, write_payload, ExportReport,
};
use crate::Result;

const ADAPTER: &str = "ztools-single-record-exports";

/// Value-free adapter summary, with the existing R6 export fields flattened in JSON.
#[derive(Debug, Serialize)]
pub struct ZtoolsExportReport {
    /// Validated R6 counts, canonical payload digest/size and review warning.
    #[serde(flatten)]
    pub export: ExportReport,
    /// Identifies the native single-record adapter, not a full upstream backup format.
    pub adapter: &'static str,
    /// Number of selected raw records, excluding the selection manifest.
    pub input_files: usize,
    /// Number of unselected host `data` fields; names and values are never reported.
    pub omitted_settings_fields: usize,
    /// Always false: native attachment exports do not contain attachment bytes.
    pub attachments_supported: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    format: String,
    settings: Vec<HostSelection>,
    plugins: Vec<PluginSelection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostSelection {
    file: String,
    fields: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginSelection {
    source_plugin_id: String,
    target_plugin_id: String,
    data_class: String,
    documents: Vec<DocumentSelection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentSelection {
    file: String,
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostRecord {
    #[serde(rename = "_id")]
    id: String,
    #[serde(rename = "_rev")]
    rev: String,
    data: Map<String, Value>,
}

/// Converts reviewed native zTools single-record exports directly to an R6 bundle.
///
/// `selection` is an aitools-defined version-1 manifest listing portable ASCII leaf
/// filenames beside it. No directory discovery, database access, upstream code execution
/// or intermediate snapshot writes occur. Source values and plugin revisions are preserved;
/// only host theme is selected. Other host fields are omitted and counted. Inputs and their
/// parent directories must remain offline and stable, as with the R6 filesystem boundary.
///
/// # Errors
/// Refuses malformed/duplicate JSON, incomplete or unknown selection/envelope fields,
/// invalid IDs/revisions/mappings, sensitive-looking document keys, system metadata,
/// attachments, unsafe/repeated paths, links/special files and existing output. Bounds are
/// 16 MiB combined input, 256 KiB per raw file and 1000 total records plus mappings, with
/// R6 output limits retained. Errors never disclose record IDs, field names or values.
pub fn export_ztools(selection: &Path, output: &Path) -> Result<ZtoolsExportReport> {
    let selection = regular_path(selection, false)?;
    let output = new_path(output)?;
    disjoint(&selection, &output)?;
    let bytes = read_bytes(&selection, MAX_JSON)?;
    let mut total_bytes = bytes.len();
    let manifest: Manifest = strict_json::decode(&bytes)?;
    let (mut payload, input_files) = manifest.preflight(&selection)?;
    let parent = selection
        .parent()
        .ok_or_else(|| invalid("selection requires a parent directory"))?;

    let mut omitted_settings_fields = 0;
    for host in &manifest.settings {
        let record: HostRecord = read_record(parent, &host.file, &output, &mut total_bytes)?;
        if record.id != "ZTOOLS/settings-general" {
            return Err(invalid("host settings identity mismatch"));
        }
        validate_source_rev(&record.rev)?;
        let theme = record
            .data
            .get("theme")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("selected host theme must be present and a string"))?;
        payload.settings.theme = Some(theme.into());
        super::contract::validate_settings(&payload.settings)?;
        // The selected theme is known to be present; no other host fields enter the payload.
        omitted_settings_fields = record.data.len() - 1;
    }
    for (plugin, selected) in payload.plugins.iter_mut().zip(&manifest.plugins) {
        for (doc, selected_doc) in plugin.documents.iter_mut().zip(&selected.documents) {
            let mut fields: Map<String, Value> =
                read_record(parent, &selected_doc.file, &output, &mut total_bytes)?;
            let id = fields.remove("_id");
            let expected = format!("PLUGIN/{}/{}", plugin.source_plugin_id, doc.id);
            if id.as_ref().and_then(Value::as_str) != Some(expected.as_str()) {
                return Err(invalid(
                    "selected plugin record identity or namespace mismatch",
                ));
            }
            let rev = match fields.remove("_rev") {
                Some(Value::String(rev)) => rev,
                _ => return Err(invalid("native record requires source revision provenance")),
            };
            validate_source_rev(&rev)?;
            if fields.keys().any(|key| key.starts_with('_')) {
                return Err(invalid(
                    "native system metadata and attachment exports are unsupported",
                ));
            }
            // Strip ONLY native identity/revision. dbStorage's `value` wrapper is business data.
            doc.value = Value::Object(fields);
            doc.source_rev = Some(rev);
        }
    }
    Ok(ZtoolsExportReport {
        export: write_payload(payload, &output)?,
        adapter: ADAPTER,
        input_files,
        omitted_settings_fields,
        attachments_supported: false,
    })
}

impl Manifest {
    fn preflight(&self, selection: &Path) -> Result<(Snapshot, usize)> {
        if self.version != 1 || self.format != ADAPTER {
            return Err(invalid("unsupported ztools selection version or format"));
        }
        if self.settings.len() > 1 || self.settings.iter().any(|host| host.fields != ["theme"]) {
            return Err(invalid(
                "select at most one host record with exactly the theme field",
            ));
        }
        let mut total_items = self.settings.len();
        for plugin in &self.plugins {
            total_items = total_items
                .checked_add(1)
                .and_then(|n| n.checked_add(plugin.documents.len()))
                .ok_or_else(|| invalid("1000 total records/mappings limit exceeded"))?;
            if total_items > MAX_ITEMS {
                return Err(invalid("1000 total records/mappings limit exceeded"));
            }
            if plugin.documents.is_empty() {
                return Err(invalid(
                    "each selected plugin requires at least one document",
                ));
            }
        }
        let input_files = total_items - self.plugins.len();
        let mut refs = BTreeSet::new();
        if let Some(name) = selection.file_name().and_then(|name| name.to_str()) {
            refs.insert(name.to_ascii_lowercase());
        }
        for file in self.settings.iter().map(|host| &host.file).chain(
            self.plugins
                .iter()
                .flat_map(|plugin| plugin.documents.iter().map(|doc| &doc.file)),
        ) {
            validate_leaf(file)?;
            if !refs.insert(file.to_ascii_lowercase()) {
                return Err(invalid(
                    "duplicate reference or alias of the selection file",
                ));
            }
        }
        let payload = Snapshot {
            version: 1,
            source: Source::Ztools,
            settings: Settings::default(),
            plugins: self
                .plugins
                .iter()
                .map(|plugin| Selection {
                    source_plugin_id: plugin.source_plugin_id.clone(),
                    target_plugin_id: plugin.target_plugin_id.clone(),
                    data_class: plugin.data_class.clone(),
                    documents: plugin
                        .documents
                        .iter()
                        .map(|doc| SelectedDocument {
                            id: doc.id.clone(),
                            value: Value::Object(Map::new()),
                            source_rev: None,
                        })
                        .collect(),
                    attachments: Vec::new(),
                })
                .collect(),
        };
        // Validate even without settings, before reading ANY selected raw file. This reuses
        // R6 identifier, non_sensitive, duplicate mapping/ID and development namespace rules.
        payload.validate()?;
        Ok((payload, input_files))
    }
}

fn validate_leaf(file: &str) -> Result<()> {
    // ASCII plus Windows naming rules avoid platform-dependent resolution and normalization.
    // Interior spaces are portable; trailing spaces/dots and device aliases are not.
    let stem = file
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if file.is_empty()
        || file.len() > 255
        || file.contains("..")
        || file.ends_with(['.', ' '])
        || !file
            .bytes()
            .all(|b| (b.is_ascii_graphic() || b == b' ') && !b"/\\:<>\"|?*".contains(&b))
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        return Err(invalid(
            "raw reference must be a portable ASCII leaf filename",
        ));
    }
    Ok(())
}

fn read_record<T: DeserializeOwned>(
    parent: &Path,
    file: &str,
    output: &Path,
    total_bytes: &mut usize,
) -> Result<T> {
    let path = regular_path(&parent.join(file), false)?;
    disjoint(&path, output)?;
    // Prior bounded reads guarantee subtraction cannot underflow; take only the remaining budget.
    let bytes = read_bytes(&path, MAX_RECORD.min(MAX_JSON - *total_bytes))?;
    *total_bytes += bytes.len();
    strict_json::decode(&bytes)
}

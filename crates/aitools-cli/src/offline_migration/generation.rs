use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use aitools_core::{storage::AttachmentRecord, Document, StorageEngine};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    contract::{self, Counts, Selection, Settings, Source},
    filesystem::{
        entries, exact_entries, hash_file, read_bytes, read_json, require_kind, write_new,
        OwnedStage,
    },
    invalid,
};
use crate::Result;

pub(super) const MARKER: &str = ".aitools-migration-sandbox.json";
pub(super) const MARKER_BYTES: &[u8] =
    b"{\"kind\":\"aitools-offline-migration-sandbox\",\"version\":1}";
const MAX_GENERATIONS: usize = 128;
const ARTIFACTS: [&str; 4] = ["state.json", "settings.json", "db/data.mdb", "db/lock.mdb"];
static STAGING_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StatePlugin {
    pub source: Source,
    pub selection: Selection,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct State {
    pub version: u32,
    pub settings: Settings,
    pub plugins: Vec<StatePlugin>,
}

impl State {
    pub fn empty() -> Self {
        Self {
            version: 1,
            settings: Settings::default(),
            plugins: Vec::new(),
        }
    }
    pub fn counts(&self) -> Counts {
        Counts {
            settings: usize::from(self.settings.theme.is_some()),
            plugins: self.plugins.len(),
            documents: self
                .plugins
                .iter()
                .map(|p| p.selection.documents.len())
                .sum(),
            attachments: self
                .plugins
                .iter()
                .map(|p| p.selection.attachments.len())
                .sum(),
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(invalid("unsupported state version"));
        }
        contract::validate_settings(&self.settings)?;
        contract::validate_counts(&self.counts())?;
        let mut sources = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for plugin in &self.plugins {
            contract::validate_selection(&plugin.selection)?;
            let source = contract::encode(&(&plugin.source, &plugin.selection.source_plugin_id))?;
            if !sources.insert(source) || !targets.insert(&plugin.selection.target_plugin_id) {
                return Err(invalid("duplicate state plugin mapping"));
            }
        }
        contract::check_size(contract::encode(self)?.len())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seal {
    version: u32,
    previous_generation: Option<String>,
    files: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Current {
    version: u32,
    current_generation: String,
}

pub(super) struct Loaded {
    pub current_generation: String,
    pub previous_generation: Option<String>,
    pub state: State,
}

fn generation_id(id: &str) -> Result<()> {
    if id.len() != 66
        || !id.starts_with("g-")
        || !id[2..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(invalid("invalid generation identity"));
    }
    Ok(())
}

fn settings_bytes(state: &State) -> Result<Vec<u8>> {
    let mut local_storage = BTreeMap::new();
    if let Some(theme) = &state.settings.theme {
        local_storage.insert("aitools:theme", theme);
    }
    contract::encode(&json!({ "version": 1, "local_storage": local_storage }))
}

pub(super) fn verify_generation(generations: &Path, id: &str) -> Result<Loaded> {
    verify_generation_at(&generations.join(id), id)
}

fn verify_generation_at(root: &Path, id: &str) -> Result<Loaded> {
    generation_id(id)?;
    require_kind(root, true)?;
    exact_entries(root, &["state.json", "settings.json", "db", "seal.json"])?;
    exact_entries(&root.join("db"), &["data.mdb", "lock.mdb"])?;
    let seal_bytes = read_bytes(&root.join("seal.json"), 4096)?;
    if format!("g-{}", contract::digest(&seal_bytes)) != id {
        return Err(invalid("generation seal checksum mismatch"));
    }
    let seal: Seal = super::strict_json::decode(&seal_bytes)?;
    if seal.version != 1 || seal.files.len() != ARTIFACTS.len() {
        return Err(invalid("invalid generation seal contract"));
    }
    if let Some(previous) = &seal.previous_generation {
        generation_id(previous)?;
        if previous == id {
            return Err(invalid("generation cannot precede itself"));
        }
    }
    for artifact in ARTIFACTS {
        let expected = seal
            .files
            .get(artifact)
            .ok_or_else(|| invalid("undeclared generation artifact"))?;
        if hash_file(&root.join(artifact))? != *expected {
            return Err(invalid(
                "generation artifact modified; refusing to discard later edits",
            ));
        }
    }
    let state: State = read_json(&root.join("state.json"))?;
    state.validate()?;
    if read_bytes(&root.join("settings.json"), 1024)? != settings_bytes(&state)? {
        return Err(invalid("sandbox theme mapping differs from logical state"));
    }
    Ok(Loaded {
        current_generation: id.into(),
        previous_generation: seal.previous_generation,
        state,
    })
}

pub(super) fn load_sandbox(root: &Path, locked: bool) -> Result<Loaded> {
    let expected = if locked {
        vec![MARKER, "CURRENT", "generations", "LOCK"]
    } else {
        vec![MARKER, "CURRENT", "generations"]
    };
    exact_entries(root, &expected)?;
    if read_bytes(&root.join(MARKER), 1024)? != MARKER_BYTES {
        return Err(invalid("unrecognized sandbox marker"));
    }
    if locked {
        require_kind(&root.join("LOCK"), false)?;
    }
    let current: Current = super::strict_json::decode(&read_bytes(&root.join("CURRENT"), 1024)?)?;
    if current.version != 1 {
        return Err(invalid("unsupported CURRENT version"));
    }
    generation_id(&current.current_generation)?;
    let generations = root.join("generations");
    let ids = entries(&generations, MAX_GENERATIONS)?;
    if !ids.contains(&current.current_generation) {
        return Err(invalid("CURRENT references a missing generation"));
    }
    let mut active = None;
    // Retained, unreferenced backups are managed too: no hidden/foreign trees are accepted.
    for id in &ids {
        let verified = verify_generation(&generations, id)?;
        if verified
            .previous_generation
            .as_ref()
            .is_some_and(|previous| !ids.contains(previous))
        {
            return Err(invalid("recorded predecessor is missing"));
        }
        if *id == current.current_generation {
            active = Some(verified);
        }
    }
    active.ok_or_else(|| invalid("active generation missing"))
}

fn populate_database(root: &Path, state: &State) -> Result<()> {
    // Crucially this is a newly owned staging path, not a caller's/live/existing database.
    let database = StorageEngine::open(root.join("db"))
        .map_err(|_| invalid("sandbox database creation failed"))?;
    for plugin in &state.plugins {
        let selection = &plugin.selection;
        let target = &selection.target_plugin_id;
        for document in &selection.documents {
            let write = database
                .put_doc(
                    target,
                    Document {
                        id: document.id.clone(),
                        rev: None,
                        data: document.value.clone(),
                    },
                )
                .map_err(|_| invalid("sandbox document write failed"))?;
            if write.ok != Some(true) || write.rev.is_none() || write.error == Some(true) {
                return Err(invalid("sandbox document write was not successful"));
            }
            let readback = database
                .get_doc(target, &document.id)
                .map_err(|_| invalid("sandbox document readback failed"))?
                .ok_or_else(|| invalid("sandbox document missing after write"))?;
            if readback.id != document.id
                || readback.data != document.value
                || readback.rev != write.rev
                || !readback
                    .rev
                    .as_deref()
                    .is_some_and(|rev| rev.starts_with("1-"))
            {
                return Err(invalid("sandbox document readback mismatch"));
            }
        }
        for attachment in &selection.attachments {
            let record = AttachmentRecord {
                id: attachment.id.clone(),
                content_type: attachment.content_type.clone(),
                data: attachment.decode()?,
            };
            database
                .put_attachment(target, record.clone())
                .map_err(|_| invalid("sandbox attachment write failed"))?;
            if database
                .get_attachment(target, &attachment.id)
                .map_err(|_| invalid("sandbox attachment readback failed"))?
                != Some(record)
            {
                return Err(invalid("sandbox attachment readback mismatch"));
            }
        }
    }
    // Closing the last environment handle precedes hashing BOTH data.mdb and lock.mdb.
    drop(database);
    Ok(())
}

pub(super) fn publish(root: &Path, state: &State, previous: Option<&str>) -> Result<String> {
    publish_with(root, state, previous, |_| Ok(()))
}

fn publish_with(
    root: &Path,
    state: &State,
    previous: Option<&str>,
    before_pointer: impl FnOnce(&Path) -> Result<()>,
) -> Result<String> {
    state.validate()?;
    if let Some(id) = previous {
        generation_id(id)?;
    }
    let generations = root.join("generations");
    if entries(&generations, MAX_GENERATIONS)?.len() >= MAX_GENERATIONS {
        return Err(invalid(
            "128 generation budget exceeded; use a new rehearsal sandbox",
        ));
    }
    let stage_path = generations.join(format!(
        ".stage-{}-{}",
        std::process::id(),
        STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&stage_path)?;
    let stage = OwnedStage(stage_path);
    write_new(&stage.0.join("state.json"), &contract::encode(state)?)?;
    write_new(&stage.0.join("settings.json"), &settings_bytes(state)?)?;
    populate_database(&stage.0, state)?;
    let mut files = BTreeMap::new();
    for artifact in ARTIFACTS {
        files.insert(artifact.into(), hash_file(&stage.0.join(artifact))?);
    }
    let seal = contract::encode(&Seal {
        version: 1,
        previous_generation: previous.map(str::to_owned),
        files,
    })?;
    write_new(&stage.0.join("seal.json"), &seal)?;
    let id = format!("g-{}", contract::digest(&seal));
    // A final generation is never overwritten. Keep a successfully sealed but unpublished
    // generation if CURRENT publication fails; only our staging path is auto-cleaned.
    let final_path = generations.join(&id);
    if fs::symlink_metadata(&final_path).is_ok() {
        return Err(invalid("generation already exists"));
    }
    before_pointer(&stage.0)?;
    verify_generation_at(&stage.0, &id)?;
    fs::rename(&stage.0, &final_path)?;
    if let Some(previous) = previous {
        // Check again after potentially lengthy preparation: an external edit must not
        // be hidden by publishing a new active generation, even with our writer lock.
        let current = load_sandbox(root, true)?;
        if current.current_generation != previous {
            return Err(invalid("current generation changed during preparation"));
        }
    }
    switch_current(root, &id)?;
    Ok(id)
}

pub(super) fn switch_current(root: &Path, id: &str) -> Result<()> {
    generation_id(id)?;
    let path = root.join("CURRENT.next");
    write_new(
        &path,
        &contract::encode(&Current {
            version: 1,
            current_generation: id.into(),
        })?,
    )?;
    let result = fs::rename(&path, root.join("CURRENT"));
    if result.is_err() {
        let _ = fs::remove_file(&path);
    }
    result?;
    // No fallible work after the pointer changes. All data files were closed/synced first.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_012_r6_tampered_staging_never_becomes_a_generation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("sandbox");
        let initial = super::super::init_sandbox(&root).unwrap();
        let current = fs::read(root.join("CURRENT")).unwrap();
        let result = publish_with(
            &root,
            &State::empty(),
            Some(&initial.current_generation),
            |stage| {
                fs::write(stage.join("db/data.mdb"), b"modified")?;
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(root.join("CURRENT")).unwrap(), current);
        assert_eq!(entries(&root.join("generations"), 128).unwrap().len(), 1);
        load_sandbox(&root, false).unwrap();
    }

    #[test]
    fn spec_012_r6_external_edit_during_preparation_preserves_active_pointer() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("sandbox");
        let initial = super::super::init_sandbox(&root).unwrap();
        let current = fs::read(root.join("CURRENT")).unwrap();
        let _lock = super::super::filesystem::Lock::acquire(&root).unwrap();
        let result = publish_with(
            &root,
            &State::empty(),
            Some(&initial.current_generation),
            |_| {
                fs::write(
                    root.join("generations")
                        .join(&initial.current_generation)
                        .join("settings.json"),
                    b"later edit",
                )?;
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(root.join("CURRENT")).unwrap(), current);
        assert_eq!(
            fs::read(
                root.join("generations")
                    .join(initial.current_generation)
                    .join("settings.json")
            )
            .unwrap(),
            b"later edit"
        );
    }

    #[test]
    fn spec_012_r6_preparation_failure_preserves_current_and_cleans_only_owned_stage() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("sandbox");
        let initial = super::super::init_sandbox(&root).unwrap();
        let current = fs::read(root.join("CURRENT")).unwrap();
        let foreign = dir.path().join("unrelated");
        fs::write(&foreign, b"keep").unwrap();
        let result = publish_with(
            &root,
            &State::empty(),
            Some(&initial.current_generation),
            |_| Err(invalid("injected preparation failure")),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(root.join("CURRENT")).unwrap(), current);
        assert_eq!(entries(&root.join("generations"), 128).unwrap().len(), 1);
        assert_eq!(fs::read(foreign).unwrap(), b"keep");
        load_sandbox(&root, false).unwrap();
    }
}

//! Admission and persistence primitives for host-owned plugin enablement.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use aitools_core::StorageEngine;

use crate::{PluginError, Result};

const SETTING_KEY: &str = "indexed_plugin_disabled_ids";

#[derive(Default)]
pub(crate) struct EnablementState {
    pub disabled: HashSet<String>,
    pub builtin: HashSet<String>,
    pub sources: HashMap<String, crate::plugin_source::SourceStamp>,
    inflight: HashMap<String, usize>,
}

pub(crate) struct PluginEnablement {
    state: Mutex<EnablementState>,
}

impl PluginEnablement {
    pub fn load(storage: &StorageEngine) -> Result<Arc<Self>> {
        let disabled = match storage.get_setting(SETTING_KEY)? {
            Some(value) => serde_json::from_value(value)?,
            None => HashSet::new(),
        };
        Ok(Arc::new(Self {
            state: Mutex::new(EnablementState {
                disabled,
                ..Default::default()
            }),
        }))
    }

    pub fn lock(&self) -> Result<MutexGuard<'_, EnablementState>> {
        self.state
            .lock()
            .map_err(|_| PluginError::LockPoisoned("plugin_enablement"))
    }

    pub fn enter(self: &Arc<Self>, id: &str) -> Result<PluginPermit> {
        let mut state = self.lock()?;
        if state.disabled.contains(id) && !state.builtin.contains(id) {
            return Err(PluginError::InvalidInput(format!(
                "plugin '{id}' is disabled"
            )));
        }
        *state.inflight.entry(id.to_owned()).or_default() += 1;
        Ok(PluginPermit {
            owner: Arc::clone(self),
            id: id.to_owned(),
        })
    }

    pub fn reserve_transition(
        self: &Arc<Self>,
        state: &mut EnablementState,
        id: &str,
    ) -> PluginPermit {
        *state.inflight.entry(id.to_owned()).or_default() += 1;
        PluginPermit {
            owner: Arc::clone(self),
            id: id.to_owned(),
        }
    }

    pub fn is_busy(state: &EnablementState, id: &str) -> bool {
        state.inflight.get(id).copied().unwrap_or(0) != 0
    }

    /// Persist before publishing either the state or its derived index.
    pub fn commit<T>(
        state: &mut EnablementState,
        current_index: &mut T,
        disabled: HashSet<String>,
        next_index: T,
        persist: impl FnOnce(&HashSet<String>) -> Result<()>,
    ) -> Result<()> {
        persist(&disabled)?;
        state.disabled = disabled;
        *current_index = next_index;
        Ok(())
    }

    pub fn persist(storage: &StorageEngine, disabled: &HashSet<String>) -> Result<()> {
        let mut ids: Vec<_> = disabled.iter().collect();
        ids.sort();
        storage.set_setting(SETTING_KEY, &serde_json::to_value(ids)?)?;
        Ok(())
    }
}

/// Releases admission even on early returns and unwinding.
pub(crate) struct PluginPermit {
    owner: Arc<PluginEnablement>,
    id: String,
}

impl Drop for PluginPermit {
    fn drop(&mut self) {
        if let Ok(mut state) = self.owner.state.lock() {
            if let Some(count) = state.inflight.get_mut(&self.id) {
                *count -= 1;
                if *count == 0 {
                    state.inflight.remove(&self.id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_015_r9_failed_persistence_does_not_publish_state_or_index() {
        let mut state = EnablementState::default();
        let mut index = 1;
        let next = HashSet::from(["external".to_owned()]);
        let result = PluginEnablement::commit(&mut state, &mut index, next, 2, |_| {
            Err(PluginError::InvalidInput("storage failure".into()))
        });
        assert!(result.is_err());
        assert!(state.disabled.is_empty());
        assert_eq!(index, 1);
    }

    #[test]
    fn spec_015_r9_admission_and_raii_are_serialized() {
        let temp = tempfile::TempDir::new().unwrap();
        let storage = StorageEngine::open(temp.path()).unwrap();
        let gate = PluginEnablement::load(&storage).unwrap();
        let permit = gate.enter("external").unwrap();
        assert!(PluginEnablement::is_busy(&gate.lock().unwrap(), "external"));
        drop(permit);
        let mut state = gate.lock().unwrap();
        assert!(!PluginEnablement::is_busy(&state, "external"));
        let mut disabled = state.disabled.clone();
        disabled.insert("external".into());
        PluginEnablement::persist(&storage, &disabled).unwrap();
        state.disabled = disabled;
        drop(state);
        assert!(gate.enter("external").is_err());
        assert!(PluginEnablement::load(&storage)
            .unwrap()
            .enter("external")
            .is_err());
    }
}

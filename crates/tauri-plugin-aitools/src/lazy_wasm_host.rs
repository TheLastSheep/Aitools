//! Initialize the desktop Tier 3 engine only when a Wasm command needs it.

use std::sync::{Arc, Mutex};

use aitools_wasm_host::WasmPluginHost;

use crate::{PluginError, Result};

#[derive(Default)]
pub(crate) struct LazyWasmHost(Mutex<Option<Arc<WasmPluginHost>>>);

impl LazyWasmHost {
    /// Serializes only construction, not module compilation or execution.
    pub(crate) fn get_or_start(&self) -> Result<Arc<WasmPluginHost>> {
        let mut host = self
            .0
            .lock()
            .map_err(|_| PluginError::LockPoisoned("wasm_host"))?;
        if let Some(host) = host.as_ref() {
            return Ok(Arc::clone(host));
        }
        let created = Arc::new(WasmPluginHost::with_defaults()?);
        *host = Some(Arc::clone(&created));
        Ok(created)
    }

    #[cfg(test)]
    pub(crate) fn initialized_host(&self) -> Option<Arc<WasmPluginHost>> {
        self.0.lock().unwrap().clone()
    }
}

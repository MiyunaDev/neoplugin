//! WebAssembly (Wasmtime) runtime with fuel metering (CPU limit), memory limits,
//! and ADR-011 pre-instantiation capability validation.

pub mod validator;

pub use validator::{WasmCapabilityReport, WasmCapabilityValidator, WasmSecurityPolicy};

use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, RwLock};
use uee_broker::CapabilityBroker;
use uee_core::{ArtifactType, PluginManifest, UeeError, WorkerType};
use uee_runtime_manager::{ExtensionRuntime, LoadedPluginContext};
use wasmtime::{Config, Engine, Module, Store, StoreLimits, StoreLimitsBuilder};

const DEFAULT_FUEL_LIMIT: u64 = 1_000_000;
const DEFAULT_MEMORY_LIMIT_BYTES: usize = 16 * 1024 * 1024;

struct WasmState {
    limits: StoreLimits,
}

pub struct WasmRuntime {
    engine: Engine,
    modules: RwLock<HashMap<String, Module>>,
    fuel_limit: u64,
    memory_limit_bytes: usize,
    policy: WasmSecurityPolicy,
}

impl Default for WasmRuntime {
    fn default() -> Self {
        Self::new().expect("Wasmtime engine creation should succeed")
    }
}

impl WasmRuntime {
    pub fn new() -> Result<Self, UeeError> {
        Self::with_policy(WasmSecurityPolicy::default())
    }

    pub fn with_policy(policy: WasmSecurityPolicy) -> Result<Self, UeeError> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config)
            .map_err(|e| UeeError::Internal(format!("Failed initializing Wasmtime: {e}")))?;

        Ok(Self {
            engine,
            modules: RwLock::new(HashMap::new()),
            fuel_limit: policy.max_fuel.min(DEFAULT_FUEL_LIMIT).max(1),
            memory_limit_bytes: policy.max_memory_bytes.min(DEFAULT_MEMORY_LIMIT_BYTES),
            policy,
        })
    }
}

#[async_trait]
impl ExtensionRuntime for WasmRuntime {
    fn runtime_id(&self) -> &str {
        "wasmtime"
    }

    fn supports_manifest(&self, manifest: &PluginManifest) -> bool {
        manifest.artifact.artifact_type == ArtifactType::WasmModule
            || manifest
                .worker
                .as_ref()
                .is_some_and(|w| w.worker_type == WorkerType::WasmModule)
    }

    async fn initialize(&self, _broker: Arc<CapabilityBroker>) -> Result<(), UeeError> {
        Ok(())
    }

    async fn load(&self, ctx: &LoadedPluginContext) -> Result<(), UeeError> {
        let entry_rel = if ctx.manifest.artifact.artifact_type == ArtifactType::WasmModule {
            &ctx.manifest.artifact.entry
        } else if let Some(w) = &ctx.manifest.worker {
            &w.entry
        } else {
            return Err(UeeError::Validation("No WASM entry in manifest".into()));
        };

        let entry_path = ctx.install_dir.join(entry_rel);
        let bytes = fs::read(&entry_path).map_err(|e| {
            UeeError::NotFound(format!(
                "Failed reading WASM module '{}': {e}",
                entry_path.display()
            ))
        })?;

        let module = Module::from_binary(&self.engine, &bytes)
            .map_err(|e| UeeError::Validation(format!("Invalid WASM module: {e}")))?;

        WasmCapabilityValidator::validate_module(&module, &self.policy, self.fuel_limit)?;

        self.modules
            .write()
            .expect("modules lock poisoned")
            .insert(ctx.manifest.id.clone(), module);
        Ok(())
    }

    async fn invoke(&self, plugin_id: &str, operation: &str, args: Value) -> Result<Value, UeeError> {
        let module = self
            .modules
            .read()
            .expect("modules lock poisoned")
            .get(plugin_id)
            .cloned()
            .ok_or_else(|| UeeError::NotFound(format!("WASM plugin '{plugin_id}' not loaded")))?;

        let engine = self.engine.clone();
        let op = operation.to_string();
        let fuel = self.fuel_limit;
        let mem_limit = self.memory_limit_bytes;
        let policy = self.policy.clone();

        tokio::task::spawn_blocking(move || -> Result<Value, UeeError> {
            WasmCapabilityValidator::validate_module(&module, &policy, fuel)?;
            let limits = StoreLimitsBuilder::new()
                .memory_size(mem_limit)
                .build();
            let mut store = Store::new(&engine, WasmState { limits });
            store.limiter(|s| &mut s.limits);
            store
                .set_fuel(fuel)
                .map_err(|e| UeeError::Internal(format!("Failed setting WASM fuel: {e}")))?;

            let instance = wasmtime::Instance::new(&mut store, &module, &[])
                .map_err(|e| UeeError::Internal(format!("WASM instantiation failed: {e}")))?;

            if let Ok(func) = instance.get_typed_func::<i32, i32>(&mut store, &op) {
                let input = args.get("value").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let out = func
                    .call(&mut store, input)
                    .map_err(|e| UeeError::Timeout(format!("WASM trap or fuel exhausted: {e}")))?;
                return Ok(json!({ "result": out }));
            }

            Err(UeeError::Validation(format!(
                "WASM export function '{op}' not found"
            )))
        })
        .await
        .map_err(|e| UeeError::Internal(format!("WASM task join error: {e}")))?
    }

    async fn unload(&self, plugin_id: &str) -> Result<(), UeeError> {
        self.modules
            .write()
            .expect("modules lock poisoned")
            .remove(plugin_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use uee_network::NetworkClientManager;
    use uee_permissions::PermissionStore;
    use uee_runtime_manager::RuntimeManager;
    use uee_storage::UeeStorage;

    #[tokio::test]
    async fn executes_minimal_wasm_module_with_fuel_metering() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let broker = Arc::new(CapabilityBroker::with_core_providers(
            Arc::new(PermissionStore::new()),
            storage,
            Arc::new(NetworkClientManager::new()),
        ));

        let mgr = RuntimeManager::new(broker);
        mgr.register_runtime(Arc::new(WasmRuntime::new().unwrap()))
            .await
            .unwrap();

        // Minimal valid WASM module: (module (func (export "double") (param i32) (result i32) local.get 0 i32.const 2 i32.mul))
        let wasm_bytes: &[u8] = &[
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x06, 0x01, 0x60, 0x01, 0x7f,
            0x01, 0x7f, 0x03, 0x02, 0x01, 0x00, 0x07, 0x0a, 0x01, 0x06, 0x64, 0x6f, 0x75, 0x62,
            0x6c, 0x65, 0x00, 0x00, 0x0a, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x41, 0x02, 0x6c,
            0x0b,
        ];

        let plugin_dir = dir.path().join("wasm-plugin");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();
        fs::write(plugin_dir.join("dist/mod.wasm"), wasm_bytes).unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.wasm-demo",
                "name": "WASM Demo",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "wasm-module", "entry": "dist/mod.wasm" }
            }"#,
        )
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let res = mgr
            .invoke("org.miyunadev.wasm-demo", "double", json!({ "value": 21 }))
            .await
            .unwrap();
        assert_eq!(res["result"], 42);
    }

    #[tokio::test]
    async fn load_rejects_wasm_module_exceeding_memory_limit_before_instantiation() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let broker = Arc::new(CapabilityBroker::with_core_providers(
            Arc::new(PermissionStore::new()),
            storage,
            Arc::new(NetworkClientManager::new()),
        ));

        let mut policy = WasmSecurityPolicy::default();
        policy.max_memory_bytes = 65_536; // 1 page max
        let mgr = RuntimeManager::new(broker);
        mgr.register_runtime(Arc::new(WasmRuntime::with_policy(policy).unwrap()))
            .await
            .unwrap();

        // WASM binary declaring 2 pages of memory (128 KiB > 64 KiB policy).
        let wasm_bytes: &[u8] = &[
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
            0x05, 0x03, 0x01, 0x00, 0x02, // memory section: 1 memory, min 2 pages
            0x07, 0x07, 0x01, 0x03, 0x6d, 0x65, 0x6d, 0x02, 0x00, // export "mem"
        ];

        let plugin_dir = dir.path().join("wasm-oom");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();
        fs::write(plugin_dir.join("dist/mod.wasm"), wasm_bytes).unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.wasm-oom",
                "name": "WASM OOM",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "wasm-module", "entry": "dist/mod.wasm" }
            }"#,
        )
        .unwrap();

        let err = mgr.activate(manifest, plugin_dir).await.unwrap_err();
        assert!(matches!(err, UeeError::QuotaExceeded(_)));
    }
}

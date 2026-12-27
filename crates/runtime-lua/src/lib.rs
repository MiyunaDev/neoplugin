//! Sandboxed Lua 5.4 runtime (`ExtensionRuntime`) with isolated `Require()`, memory/instruction limits, and `miyuna.broker.invoke`.

use async_trait::async_trait;
use mlua::{
    Function, HookTriggers, Lua, LuaOptions, LuaSerdeExt, RegistryKey, StdLib,
    Value as LuaValue,
};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use uee_broker::CapabilityBroker;
use uee_core::{PluginManifest, UeeError};
use uee_runtime_manager::{ExtensionRuntime, LoadedPluginContext};

const DEFAULT_MEMORY_LIMIT_BYTES: usize = 32 * 1024 * 1024;
const DEFAULT_TIMEOUT_SECS: u64 = 10;
const DEFAULT_HOOK_INTERVAL: u32 = 10_000;
const TIMEOUT_MARKER: &str = "__MIYUNA_LUA_TIMEOUT__";

struct LoadedLuaPlugin {
    source: String,
    entry_name: String,
    libs: Arc<HashMap<String, String>>,
    cancel_token: CancellationToken,
}

/// Sandboxed Lua 5.4 runtime implementing `ExtensionRuntime`.
pub struct LuaRuntime {
    broker: RwLock<Option<Arc<CapabilityBroker>>>,
    plugins: RwLock<HashMap<String, LoadedLuaPlugin>>,
    memory_limit_bytes: usize,
    timeout: Duration,
    hook_instruction_interval: u32,
}

impl Default for LuaRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl LuaRuntime {
    /// Creates a new `LuaRuntime` with default 32 MiB memory limit and 10s timeout.
    pub fn new() -> Self {
        Self {
            broker: RwLock::new(None),
            plugins: RwLock::new(HashMap::new()),
            memory_limit_bytes: DEFAULT_MEMORY_LIMIT_BYTES,
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
            hook_instruction_interval: DEFAULT_HOOK_INTERVAL,
        }
    }

    /// Creates a new `LuaRuntime` with custom memory limit and execution timeout.
    pub fn with_limits(memory_limit_bytes: usize, timeout: Duration) -> Self {
        Self {
            broker: RwLock::new(None),
            plugins: RwLock::new(HashMap::new()),
            memory_limit_bytes,
            timeout,
            hook_instruction_interval: DEFAULT_HOOK_INTERVAL,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_in_sandbox(
        broker: Arc<CapabilityBroker>,
        plugin_id: String,
        source: String,
        entry_name: String,
        libs: Arc<HashMap<String, String>>,
        operation: String,
        args: Value,
        memory_limit_bytes: usize,
        timeout: Duration,
        hook_instruction_interval: u32,
        cancel_token: CancellationToken,
    ) -> Result<Value, UeeError> {
        let stdlib =
            StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8;
        let lua = Lua::new_with(stdlib, LuaOptions::default())
            .map_err(|e| UeeError::Internal(format!("Failed creating Lua 5.4 VM: {e}")))?;

        lua.set_memory_limit(memory_limit_bytes)
            .map_err(|e| UeeError::Internal(format!("Failed setting Lua memory limit: {e}")))?;

        let deadline = Instant::now() + timeout;
        let tok = cancel_token.clone();
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(hook_instruction_interval),
            move |_lua, _debug| {
                if tok.is_cancelled() || Instant::now() > deadline {
                    Err(mlua::Error::RuntimeError(TIMEOUT_MARKER.to_string()))
                } else {
                    Ok(mlua::VmState::Continue)
                }
            },
        );

        let globals = lua.globals();
        // Explicitly clear any dangerous globals for defense in depth.
        for blocked in ["os", "io", "package", "debug", "dofile", "loadfile", "require"] {
            globals
                .set(blocked, LuaValue::Nil)
                .map_err(|e| UeeError::Internal(format!("Failed sandboxing '{blocked}': {e}")))?;
        }

        // Bind Shosetsu-style Require(lib_name) strictly from the isolated lib/ map.
        let lib_cache: Rc<RefCell<HashMap<String, RegistryKey>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let require_fn = lua
            .create_function(move |lua_ctx, name: String| {
                let normalized = normalize_lib_name(&name).map_err(mlua::Error::RuntimeError)?;
                if let Some(key) = lib_cache.borrow().get(&normalized) {
                    return lua_ctx.registry_value::<LuaValue>(key);
                }

                let lib_src = libs.get(&normalized).ok_or_else(|| {
                    mlua::Error::RuntimeError(format!(
                        "Library '{name}' not found in isolated lib/ directory"
                    ))
                })?;

                let chunk_name = format!("@lib/{normalized}.lua");
                let val: LuaValue = lua_ctx.load(lib_src.as_str()).set_name(&chunk_name).eval()?;
                let reg_key = lua_ctx.create_registry_value(val.clone())?;
                lib_cache.borrow_mut().insert(normalized, reg_key);
                Ok(val)
            })
            .map_err(|e| UeeError::Internal(format!("Failed binding Require: {e}")))?;
        globals
            .set("Require", require_fn)
            .map_err(|e| UeeError::Internal(format!("Failed setting Require global: {e}")))?;

        // Bind miyuna.broker.invoke(capability, operation, args)
        let tokio_handle = Handle::current();
        let broker_inv = broker;
        let pid_inv = plugin_id;
        let invoke_fn = lua
            .create_function(
                move |lua_ctx, (cap, op, lua_args): (String, String, Option<LuaValue>)| {
                    let json_args = match lua_args {
                        Some(v) if !matches!(v, LuaValue::Nil) => lua_ctx.from_value(v)?,
                        _ => Value::Object(Default::default()),
                    };
                    let res = tokio_handle.block_on(async {
                        broker_inv
                            .invoke_capability(&pid_inv, &cap, &op, json_args)
                            .await
                    });
                    match res {
                        Ok(val) => lua_ctx.to_value(&val),
                        Err(err) => Err(mlua::Error::RuntimeError(err.to_string())),
                    }
                },
            )
            .map_err(|e| UeeError::Internal(format!("Failed binding miyuna.broker.invoke: {e}")))?;

        let broker_tbl = lua
            .create_table()
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        broker_tbl
            .set("invoke", invoke_fn)
            .map_err(|e| UeeError::Internal(e.to_string()))?;

        let miyuna_tbl = lua
            .create_table()
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        miyuna_tbl
            .set("broker", broker_tbl)
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        globals
            .set("miyuna", miyuna_tbl)
            .map_err(|e| UeeError::Internal(e.to_string()))?;

        // Evaluate the extension script.
        let chunk_name = format!("@{entry_name}");
        let eval_res: LuaValue = lua
            .load(source.as_str())
            .set_name(&chunk_name)
            .eval()
            .map_err(|e| map_lua_error(e, deadline, &cancel_token, "Lua script evaluation error"))?;

        let handler_tbl = match eval_res {
            LuaValue::Table(tbl) => tbl,
            _ => match globals.get::<LuaValue>("__miyunaHandler") {
                Ok(LuaValue::Table(tbl)) => tbl,
                _ => {
                    return Err(UeeError::Validation(
                        "Lua plugin must return a handler table or define __miyunaHandler".into(),
                    ))
                }
            },
        };

        let args_lua = lua
            .to_value(&args)
            .map_err(|e| UeeError::Internal(format!("Failed converting args to Lua: {e}")))?;

        let out_lua: LuaValue = if let Ok(invoke_method) = handler_tbl.get::<Function>("invoke") {
            invoke_method
                .call((operation.as_str(), args_lua))
                .map_err(|e| map_lua_error(e, deadline, &cancel_token, "Lua invoke error"))?
        } else if let Ok(op_method) = handler_tbl.get::<Function>(operation.as_str()) {
            op_method
                .call(args_lua)
                .map_err(|e| map_lua_error(e, deadline, &cancel_token, "Lua operation error"))?
        } else {
            return Err(UeeError::CapabilityUnsupported(format!(
                "Lua plugin does not implement operation '{operation}' or 'invoke'"
            )));
        };

        lua.from_value(out_lua)
            .map_err(|e| UeeError::Internal(format!("Failed serializing Lua return value: {e}")))
    }
}

#[async_trait]
impl ExtensionRuntime for LuaRuntime {
    fn runtime_id(&self) -> &str {
        "lua"
    }

    fn supports_manifest(&self, manifest: &PluginManifest) -> bool {
        manifest
            .artifact
            .entry
            .to_ascii_lowercase()
            .ends_with(".lua")
    }

    async fn initialize(&self, broker: Arc<CapabilityBroker>) -> Result<(), UeeError> {
        *self.broker.write().expect("broker lock poisoned") = Some(broker);
        Ok(())
    }

    async fn load(&self, ctx: &LoadedPluginContext) -> Result<(), UeeError> {
        let entry_path = ctx.install_dir.join(&ctx.manifest.artifact.entry);
        let source = fs::read_to_string(&entry_path).map_err(|e| {
            UeeError::NotFound(format!(
                "Failed reading Lua entry '{}': {e}",
                entry_path.display()
            ))
        })?;

        let libs = load_isolated_libs(&ctx.install_dir)?;

        self.plugins.write().expect("plugins lock poisoned").insert(
            ctx.manifest.id.clone(),
            LoadedLuaPlugin {
                source,
                entry_name: ctx.manifest.artifact.entry.clone(),
                libs: Arc::new(libs),
                cancel_token: ctx.cancel_token.clone(),
            },
        );
        Ok(())
    }

    async fn invoke(&self, plugin_id: &str, operation: &str, args: Value) -> Result<Value, UeeError> {
        let broker = self
            .broker
            .read()
            .expect("broker lock poisoned")
            .clone()
            .ok_or_else(|| UeeError::Internal("LuaRuntime not initialized".into()))?;

        let (source, entry_name, libs, cancel_token) = {
            let guard = self.plugins.read().expect("plugins lock poisoned");
            let plugin = guard
                .get(plugin_id)
                .ok_or_else(|| UeeError::NotFound(format!("Lua plugin '{plugin_id}' not loaded")))?;
            (
                plugin.source.clone(),
                plugin.entry_name.clone(),
                plugin.libs.clone(),
                plugin.cancel_token.clone(),
            )
        };

        let pid = plugin_id.to_string();
        let op = operation.to_string();
        let mem_limit = self.memory_limit_bytes;
        let timeout = self.timeout;
        let hook_interval = self.hook_instruction_interval;

        tokio::task::spawn_blocking(move || {
            Self::execute_in_sandbox(
                broker,
                pid,
                source,
                entry_name,
                libs,
                op,
                args,
                mem_limit,
                timeout,
                hook_interval,
                cancel_token,
            )
        })
        .await
        .map_err(|e| UeeError::Internal(format!("Lua worker task panicked: {e}")))?
    }

    async fn unload(&self, plugin_id: &str) -> Result<(), UeeError> {
        self.plugins
            .write()
            .expect("plugins lock poisoned")
            .remove(plugin_id);
        Ok(())
    }
}

fn map_lua_error(
    err: mlua::Error,
    deadline: Instant,
    cancel_token: &CancellationToken,
    context: &str,
) -> UeeError {
    let msg = err.to_string();
    if msg.contains(TIMEOUT_MARKER) || Instant::now() > deadline || cancel_token.is_cancelled() {
        UeeError::Timeout("Lua execution timed out or was cancelled".into())
    } else {
        UeeError::Internal(format!("{context}: {msg}"))
    }
}

fn normalize_lib_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
        || trimmed.contains('\0')
    {
        return Err(format!("Invalid library name '{name}'"));
    }
    let without_ext = trimmed.strip_suffix(".lua").unwrap_or(trimmed);
    Ok(without_ext.replace('.', "/"))
}

fn load_isolated_libs(install_dir: &Path) -> Result<HashMap<String, String>, UeeError> {
    let lib_dir = install_dir.join("lib");
    let mut libs = HashMap::new();
    if !lib_dir.exists() {
        return Ok(libs);
    }
    let meta = fs::symlink_metadata(&lib_dir).map_err(|e| {
        UeeError::Internal(format!(
            "Failed inspecting lib directory '{}': {e}",
            lib_dir.display()
        ))
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(UeeError::Security(
            "Plugin lib/ directory must be a real directory, not a symlink".into(),
        ));
    }

    collect_lua_files(&lib_dir, &lib_dir, &mut libs)?;
    Ok(libs)
}

fn collect_lua_files(
    root: &Path,
    dir: &Path,
    out: &mut HashMap<String, String>,
) -> Result<(), UeeError> {
    let entries = fs::read_dir(dir).map_err(|e| {
        UeeError::Internal(format!("Failed reading lib dir '{}': {e}", dir.display()))
    })?;

    for entry in entries {
        let entry = entry.map_err(|e| UeeError::Internal(e.to_string()))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| UeeError::Internal(e.to_string()))?;
        if meta.file_type().is_symlink() {
            return Err(UeeError::Security(format!(
                "Symlinks are forbidden in plugin lib/: '{}'",
                path.display()
            )));
        }
        if meta.is_dir() {
            collect_lua_files(root, &path, out)?;
        } else if path.extension().and_then(|s| s.to_str()) == Some("lua") {
            let rel: PathBuf = path
                .strip_prefix(root)
                .map_err(|e| UeeError::Internal(e.to_string()))?
                .to_path_buf();
            let rel_str = rel
                .to_string_lossy()
                .replace('\\', "/")
                .strip_suffix(".lua")
                .unwrap_or("")
                .to_string();
            let content = fs::read_to_string(&path).map_err(|e| {
                UeeError::Internal(format!("Failed reading lib '{}': {e}", path.display()))
            })?;
            out.insert(rel_str, content);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;
    use uee_broker::CapabilityProvider;
    use uee_permissions::{PermissionGrant, PermissionStore};

    struct EchoProvider;

    #[async_trait]
    impl CapabilityProvider for EchoProvider {
        fn capability_id(&self) -> &str {
            "test.echo"
        }

        fn supported_operations(&self) -> Vec<String> {
            vec!["ping".to_string()]
        }

        async fn invoke(
            &self,
            _plugin_id: &str,
            operation: &str,
            args: Value,
            _grant: &PermissionGrant,
        ) -> Result<Value, UeeError> {
            Ok(json!({ "op": operation, "args": args }))
        }
    }

    fn test_lua_manifest(id: &str) -> PluginManifest {
        PluginManifest::parse_json(&json!({
            "id": id,
            "name": "Test Lua Plugin",
            "version": "1.0.0",
            "engines": { "miyuna": "^1.0.0" },
            "artifact": { "type": "native-adapter", "entry": "source.lua" },
            "capabilities": []
        })
        .to_string())
        .unwrap()
    }

    fn test_broker() -> Arc<CapabilityBroker> {
        let perms = Arc::new(PermissionStore::new());
        let broker = Arc::new(CapabilityBroker::new(perms));
        broker.register_provider(Arc::new(EchoProvider));
        broker
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn shosetsu_style_require_and_execution() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("lib")).unwrap();
        fs::write(
            dir.path().join("lib").join("helper.lua"),
            r#"
            local M = {}
            function M.formatTitle(raw)
                return "[Lua] " .. raw
            end
            return M
            "#,
        )
        .unwrap();

        fs::write(
            dir.path().join("source.lua"),
            r#"
            local helper = Require("helper")
            return {
                name = "DemoNovel",
                parseNovel = function(args)
                    return {
                        title = helper.formatTitle(args.title),
                        chapters = { "Ch 1", "Ch 2" }
                    }
                end
            }
            "#,
        )
        .unwrap();

        let broker = test_broker();
        let runtime = LuaRuntime::new();
        runtime.initialize(broker).await.unwrap();

        let manifest = test_lua_manifest("com.example.lua.shosetsu");
        assert!(runtime.supports_manifest(&manifest));

        let ctx = LoadedPluginContext {
            manifest,
            install_dir: dir.path().to_path_buf(),
            cancel_token: CancellationToken::new(),
        };
        runtime.load(&ctx).await.unwrap();

        let res = runtime
            .invoke(
                "com.example.lua.shosetsu",
                "parseNovel",
                json!({"title": "Mushoku Tensei"}),
            )
            .await
            .unwrap();
        assert_eq!(res["title"], "[Lua] Mushoku Tensei");
        assert_eq!(res["chapters"][0], "Ch 1");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sandbox_blocks_os_execute_and_path_traversal() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("source.lua"),
            r#"
            return {
                checkSandbox = function()
                    local has_os = (os ~= nil)
                    local has_io = (io ~= nil)
                    local has_pkg = (package ~= nil)
                    local ok_req, err_req = pcall(function() return Require("../secret") end)
                    return {
                        has_os = has_os,
                        has_io = has_io,
                        has_pkg = has_pkg,
                        traversal_blocked = not ok_req,
                    }
                end
            }
            "#,
        )
        .unwrap();

        let broker = test_broker();
        let runtime = LuaRuntime::new();
        runtime.initialize(broker).await.unwrap();

        let ctx = LoadedPluginContext {
            manifest: test_lua_manifest("com.example.lua.sandbox"),
            install_dir: dir.path().to_path_buf(),
            cancel_token: CancellationToken::new(),
        };
        runtime.load(&ctx).await.unwrap();

        let res = runtime
            .invoke("com.example.lua.sandbox", "checkSandbox", json!({}))
            .await
            .unwrap();
        assert_eq!(res["has_os"], false);
        assert_eq!(res["has_io"], false);
        assert_eq!(res["has_pkg"], false);
        assert_eq!(res["traversal_blocked"], true);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn infinite_loop_triggers_instruction_hook_timeout() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("source.lua"),
            r#"
            return {
                hang = function()
                    while true do end
                end
            }
            "#,
        )
        .unwrap();

        let broker = test_broker();
        let runtime = LuaRuntime::with_limits(8 * 1024 * 1024, Duration::from_millis(150));
        runtime.initialize(broker).await.unwrap();

        let ctx = LoadedPluginContext {
            manifest: test_lua_manifest("com.example.lua.loop"),
            install_dir: dir.path().to_path_buf(),
            cancel_token: CancellationToken::new(),
        };
        runtime.load(&ctx).await.unwrap();

        let err = runtime
            .invoke("com.example.lua.loop", "hang", json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(err, UeeError::Timeout(_)),
            "expected Timeout, got {err:?}"
        );
    }
}

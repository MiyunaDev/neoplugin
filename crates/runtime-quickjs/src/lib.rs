//! QuickJS headless JavaScript runtime with memory limits, execution timeout, and miyuna.broker bridge.

pub mod module_resolver;

pub use module_resolver::QuickJsModuleResolver;

use async_trait::async_trait;
use rquickjs::{Context, Function, Runtime};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use uee_broker::CapabilityBroker;
use uee_core::{ArtifactType, PluginManifest, UeeError, WorkerType};
use uee_package_manager::Lockfile;
use uee_runtime_manager::{ExtensionRuntime, LoadedPluginContext};

const DEFAULT_MEMORY_LIMIT_BYTES: usize = 128 * 1024 * 1024;
const DEFAULT_TIMEOUT_SECS: u64 = 10;

struct LoadedScript {
    source: String,
    entry_path: PathBuf,
    module_resolver: Arc<QuickJsModuleResolver>,
    cancel_token: CancellationToken,
}

pub struct QuickJsRuntime {
    broker: RwLock<Option<Arc<CapabilityBroker>>>,
    scripts: RwLock<HashMap<String, LoadedScript>>,
    memory_limit_bytes: usize,
    timeout: Duration,
}

impl Default for QuickJsRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickJsRuntime {
    pub fn new() -> Self {
        Self {
            broker: RwLock::new(None),
            scripts: RwLock::new(HashMap::new()),
            memory_limit_bytes: DEFAULT_MEMORY_LIMIT_BYTES,
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
        }
    }

    pub fn with_limits(memory_limit_bytes: usize, timeout: Duration) -> Self {
        Self {
            broker: RwLock::new(None),
            scripts: RwLock::new(HashMap::new()),
            memory_limit_bytes,
            timeout,
        }
    }

    /// Resolves a module specifier for a loaded plugin using its isolated `QuickJsModuleResolver`.
    pub fn resolve_module_specifier(
        &self,
        plugin_id: &str,
        importer: Option<&Path>,
        specifier: &str,
    ) -> Result<PathBuf, UeeError> {
        let guard = self.scripts.read().expect("scripts lock poisoned");
        let script = guard
            .get(plugin_id)
            .ok_or_else(|| UeeError::NotFound(format!("Plugin '{plugin_id}' not loaded")))?;
        script.module_resolver.resolve_specifier(importer, specifier)
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_in_sandbox(
        broker: Arc<CapabilityBroker>,
        plugin_id: String,
        source: String,
        entry_path: PathBuf,
        module_resolver: Arc<QuickJsModuleResolver>,
        operation: String,
        args: Value,
        memory_limit_bytes: usize,
        timeout: Duration,
        cancel_token: CancellationToken,
    ) -> Result<Value, UeeError> {
        let rt = Runtime::new()
            .map_err(|e| UeeError::Internal(format!("Failed creating QuickJS runtime: {e}")))?;
        rt.set_memory_limit(memory_limit_bytes);

        let deadline = Instant::now() + timeout;
        let tok = cancel_token.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            tok.is_cancelled() || Instant::now() > deadline
        })));

        let ctx = Context::full(&rt)
            .map_err(|e| UeeError::Internal(format!("Failed creating QuickJS context: {e}")))?;

        let tokio_handle = Handle::current();
        let args_json = serde_json::to_string(&args).unwrap_or_else(|_| "{}".into());

        let result = (|| -> Result<Value, UeeError> {
            ctx.with(|ctx| -> Result<(), UeeError> {
            let globals = ctx.globals();

            // Inject __miyunaInvoke(cap, op, argsJson) -> jsonString
            let broker_inv = broker.clone();
            let pid_inv = plugin_id.clone();
            let h_inv = tokio_handle.clone();
            let invoke_fn = Function::new(
                ctx.clone(),
                move |cap: String, op: String, args_str: String| -> rquickjs::Result<String> {
                    let parsed_args: Value =
                        serde_json::from_str(&args_str).unwrap_or(Value::Object(Default::default()));
                    let res = h_inv.block_on(async {
                        broker_inv
                            .invoke_capability(&pid_inv, &cap, &op, parsed_args)
                            .await
                    });
                    match res {
                        Ok(val) => Ok(serde_json::json!({ "ok": true, "result": val }).to_string()),
                        Err(err) => Ok(serde_json::json!({
                            "ok": false,
                            "error": { "code": err.to_broker_code().as_i32(), "message": err.to_string() }
                        })
                        .to_string()),
                    }
                },
            )
            .map_err(|e| UeeError::Internal(format!("Failed binding __miyunaInvoke: {e}")))?;

            let broker_caps = broker.clone();
            let caps_fn = Function::new(ctx.clone(), move || -> rquickjs::Result<String> {
                let caps = broker_caps.list_capabilities();
                Ok(serde_json::json!({ "capabilities": caps }).to_string())
            })
            .map_err(|e| UeeError::Internal(format!("Failed binding __miyunaCaps: {e}")))?;

            let mod_resolver = module_resolver.clone();
            let mod_importer = entry_path.clone();
            let read_mod_fn = Function::new(
                ctx.clone(),
                move |specifier: String| -> rquickjs::Result<String> {
                    match mod_resolver.load_module_source(Some(&mod_importer), &specifier) {
                        Ok((resolved, code)) => Ok(serde_json::json!({
                            "ok": true,
                            "id": resolved.to_string_lossy(),
                            "code": code
                        })
                        .to_string()),
                        Err(err) => Ok(serde_json::json!({
                            "ok": false,
                            "error": err.to_string()
                        })
                        .to_string()),
                    }
                },
            )
            .map_err(|e| UeeError::Internal(format!("Failed binding __miyunaReadModule: {e}")))?;

            globals
                .set("__miyunaInvoke", invoke_fn)
                .map_err(|e| UeeError::Internal(e.to_string()))?;
            globals
                .set("__miyunaCaps", caps_fn)
                .map_err(|e| UeeError::Internal(e.to_string()))?;
            globals
                .set("__miyunaReadModule", read_mod_fn)
                .map_err(|e| UeeError::Internal(e.to_string()))?;

            // Bootstrap globalThis.miyuna.broker and isolated require(specifier)
            let bootstrap = r#"
                const __moduleCache = {};
                globalThis.require = function(specifier) {
                    const raw = __miyunaReadModule(String(specifier));
                    const res = JSON.parse(raw);
                    if (!res.ok) {
                        throw new Error(res.error || ("Cannot resolve module: " + specifier));
                    }
                    if (__moduleCache[res.id]) {
                        return __moduleCache[res.id].exports;
                    }
                    const module = { exports: {} };
                    __moduleCache[res.id] = module;
                    const fn = new Function("exports", "require", "module", res.code);
                    fn(module.exports, globalThis.require, module);
                    return module.exports;
                };
                globalThis.miyuna = {
                    broker: {
                        invoke(capability, operation, args) {
                            const raw = __miyunaInvoke(capability, operation, JSON.stringify(args || {}));
                            const parsed = JSON.parse(raw);
                            if (!parsed.ok) {
                                throw new Error(parsed.error?.message || "Broker invoke failed");
                            }
                            return parsed.result;
                        },
                        getCapabilities() {
                            return JSON.parse(__miyunaCaps()).capabilities;
                        }
                    }
                };
            "#;
            ctx.eval::<(), _>(bootstrap).map_err(|e| {
                UeeError::Internal(format!(
                    "QuickJS bootstrap failed: {}",
                    format_quickjs_error(&ctx, e)
                ))
            })?;

            ctx.eval::<(), _>(source.as_str()).map_err(|e| {
                if Instant::now() > deadline || cancel_token.is_cancelled() {
                    UeeError::Timeout("QuickJS execution timed out or was cancelled".into())
                } else {
                    UeeError::Validation(format!(
                        "QuickJS script evaluation error: {}",
                        format_quickjs_error(&ctx, e)
                    ))
                }
            })?;

            let call_js = format!(
                r#"
                (function() {{
                    globalThis.__miyunaPendingResult = null;
                    globalThis.__miyunaPendingError = null;
                    globalThis.__miyunaPendingDone = false;
                    const handler = globalThis.__miyunaHandler || (globalThis.module && globalThis.module.exports);
                    if (!handler || typeof handler.invoke !== 'function') {{
                        throw new Error("Plugin must define globalThis.__miyunaHandler.invoke(operation, args)");
                    }}
                    const res = handler.invoke({op_json}, {args_json});
                    if (res && typeof res.then === "function") {{
                        res.then(
                            function(v) {{
                                globalThis.__miyunaPendingResult = JSON.stringify(v === undefined ? null : v);
                                globalThis.__miyunaPendingDone = true;
                            }},
                            function(e) {{
                                globalThis.__miyunaPendingError = (e && typeof e === "object")
                                    ? ((e.name ? e.name + ": " : "") + (e.message || String(e)) + (e.stack ? "\n" + e.stack : ""))
                                    : String(e);
                                globalThis.__miyunaPendingDone = true;
                            }}
                        );
                    }} else {{
                        globalThis.__miyunaPendingResult = JSON.stringify(res === undefined ? null : res);
                        globalThis.__miyunaPendingDone = true;
                    }}
                }})()
                "#,
                op_json = serde_json::to_string(&operation).unwrap(),
                args_json = args_json
            );

            ctx.eval::<(), _>(call_js.as_str()).map_err(|e| {
                if Instant::now() > deadline || cancel_token.is_cancelled() {
                    UeeError::Timeout("QuickJS invocation timed out or was cancelled".into())
                } else {
                    UeeError::Internal(format!(
                        "QuickJS invoke error: {}",
                        format_quickjs_error(&ctx, e)
                    ))
                }
            })?;

            Ok(())
        })?;

        loop {
            let done = ctx.with(|ctx| {
                ctx.globals()
                    .get::<_, bool>("__miyunaPendingDone")
                    .unwrap_or(false)
            });
            if done {
                break;
            }
            if Instant::now() > deadline || cancel_token.is_cancelled() {
                return Err(UeeError::Timeout(
                    "QuickJS invocation timed out or was cancelled".into(),
                ));
            }
            if rt.is_job_pending() {
                if let Err(err_ctx) = rt.execute_pending_job() {
                    let msg = err_ctx.0.with(|c| {
                        format_quickjs_error(&c, rquickjs::Error::Exception)
                    });
                    return Err(UeeError::Internal(format!("QuickJS job error: {msg}")));
                }
            } else {
                break;
            }
        }

        ctx.with(|ctx| -> Result<Value, UeeError> {
            let globals = ctx.globals();
            let done = globals
                .get::<_, bool>("__miyunaPendingDone")
                .unwrap_or(false);
            if let Ok(Some(err_msg)) = globals.get::<_, Option<String>>("__miyunaPendingError") {
                return Err(UeeError::Internal(format!(
                    "QuickJS invoke error: {err_msg}"
                )));
            }
            if !done {
                return Err(UeeError::Internal(
                    "QuickJS invoke promise did not settle".into(),
                ));
            }
            let out_str = globals
                .get::<_, Option<String>>("__miyunaPendingResult")
                .map_err(|e| UeeError::Internal(format!("Failed reading QuickJS result: {e}")))?
                .unwrap_or_else(|| "null".into());
            serde_json::from_str(&out_str)
                .map_err(|e| UeeError::Internal(format!("Invalid JSON returned from QuickJS: {e}")))
            })
        })();

        // Ensure deterministic teardown: disable limits/interrupts, drop Context before Runtime, and run GC.
        rt.set_interrupt_handler(None);
        rt.set_memory_limit(usize::MAX);
        drop(ctx);
        rt.run_gc();
        drop(rt);

        result
    }
}

fn format_error_parts(name: &str, message: &str, stack: &str) -> String {
    let header = match (name.is_empty(), message.is_empty()) {
        (false, false) => format!("{name}: {message}"),
        (true, false) => message.to_string(),
        (false, true) => name.to_string(),
        (true, true) => "Exception".to_string(),
    };
    if stack.is_empty() {
        header
    } else {
        format!("{header}\n{stack}")
    }
}

/// Extracts a human-readable message and stack trace from a QuickJS error/exception.
fn format_quickjs_error(ctx: &rquickjs::Ctx<'_>, err: rquickjs::Error) -> String {
    if !matches!(err, rquickjs::Error::Exception) {
        return err.to_string();
    }
    let val = ctx.catch();
    if let Some(exc) = val.as_exception() {
        let name = exc
            .get::<_, Option<String>>("name")
            .ok()
            .flatten()
            .unwrap_or_default();
        let message = exc.message().unwrap_or_default();
        let stack = exc.stack().unwrap_or_default();
        return format_error_parts(&name, &message, &stack);
    }
    if let Some(obj) = val.as_object() {
        let name = obj
            .get::<_, Option<String>>("name")
            .ok()
            .flatten()
            .unwrap_or_default();
        let message = obj
            .get::<_, Option<String>>("message")
            .ok()
            .flatten()
            .unwrap_or_default();
        let stack = obj
            .get::<_, Option<String>>("stack")
            .ok()
            .flatten()
            .unwrap_or_default();
        if !name.is_empty() || !message.is_empty() || !stack.is_empty() {
            return format_error_parts(&name, &message, &stack);
        }
    }
    if let Some(s) = val.as_string().and_then(|s| s.to_string().ok()) {
        return s;
    }
    if let Ok(to_str) = ctx.globals().get::<_, Function<'_>>("String") {
        if let Ok(s) = to_str.call::<_, String>((val.clone(),)) {
            return s;
        }
    }
    format!("{val:?}")
}

#[async_trait]
impl ExtensionRuntime for QuickJsRuntime {
    fn runtime_id(&self) -> &str {
        "quickjs"
    }

    fn supports_manifest(&self, manifest: &PluginManifest) -> bool {
        manifest.artifact.artifact_type == ArtifactType::QuickjsModule
            || manifest
                .worker
                .as_ref()
                .is_some_and(|w| w.worker_type == WorkerType::QuickjsModule)
    }

    async fn initialize(&self, broker: Arc<CapabilityBroker>) -> Result<(), UeeError> {
        *self.broker.write().expect("broker lock poisoned") = Some(broker);
        Ok(())
    }

    async fn load(&self, ctx: &LoadedPluginContext) -> Result<(), UeeError> {
        let entry_rel = if ctx.manifest.artifact.artifact_type == ArtifactType::QuickjsModule {
            &ctx.manifest.artifact.entry
        } else if let Some(w) = &ctx.manifest.worker {
            &w.entry
        } else {
            return Err(UeeError::Validation("No QuickJS entry in manifest".into()));
        };

        let entry_path = ctx.install_dir.join(entry_rel);
        let source = fs::read_to_string(&entry_path).map_err(|e| {
            UeeError::NotFound(format!(
                "Failed reading QuickJS entry '{}': {e}",
                entry_path.display()
            ))
        })?;

        let module_resolver = build_module_resolver(ctx)?;

        self.scripts.write().expect("scripts lock poisoned").insert(
            ctx.manifest.id.clone(),
            LoadedScript {
                source,
                entry_path,
                module_resolver: Arc::new(module_resolver),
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
            .ok_or_else(|| UeeError::Internal("QuickJsRuntime not initialized".into()))?;

        let (source, entry_path, module_resolver, cancel_token) = {
            let guard = self.scripts.read().expect("scripts lock poisoned");
            let script = guard
                .get(plugin_id)
                .ok_or_else(|| UeeError::NotFound(format!("Plugin '{plugin_id}' not loaded")))?;
            (
                script.source.clone(),
                script.entry_path.clone(),
                script.module_resolver.clone(),
                script.cancel_token.clone(),
            )
        };

        let pid = plugin_id.to_string();
        let op = operation.to_string();
        let mem = self.memory_limit_bytes;
        let timeout = self.timeout;

        tokio::task::spawn_blocking(move || {
            Self::execute_in_sandbox(
                broker,
                pid,
                source,
                entry_path,
                module_resolver,
                op,
                args,
                mem,
                timeout,
                cancel_token,
            )
        })
        .await
        .map_err(|e| UeeError::Internal(format!("QuickJS task join error: {e}")))?
    }

    async fn unload(&self, plugin_id: &str) -> Result<(), UeeError> {
        self.scripts
            .write()
            .expect("scripts lock poisoned")
            .remove(plugin_id);
        Ok(())
    }
}

fn build_module_resolver(ctx: &LoadedPluginContext) -> Result<QuickJsModuleResolver, UeeError> {
    let nested_lock = ctx.install_dir.join("dependencies/dependencies.lock.json");
    if nested_lock.exists() {
        let lockfile = Lockfile::read_from_file(&nested_lock)?;
        let deps_dir = ctx.install_dir.join("dependencies/installed");
        return QuickJsModuleResolver::from_lockfile(&ctx.install_dir, &deps_dir, &lockfile);
    }

    let root_lock = ctx.install_dir.join("dependencies.lock.json");
    if root_lock.exists() {
        let lockfile = Lockfile::read_from_file(&root_lock)?;
        let deps_dir = ctx.install_dir.join("dependencies");
        return QuickJsModuleResolver::from_lockfile(&ctx.install_dir, &deps_dir, &lockfile);
    }

    QuickJsModuleResolver::isolated(&ctx.manifest.id, &ctx.install_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use uee_network::NetworkClientManager;
    use uee_permissions::{PermissionConstraints, PermissionGrant, PermissionStatus, PermissionStore};
    use uee_runtime_manager::RuntimeManager;
    use uee_storage::UeeStorage;

    #[tokio::test]
    async fn executes_js_and_calls_broker_storage() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let permissions = Arc::new(PermissionStore::new());
        permissions.grant(PermissionGrant {
            plugin_id: "org.miyunadev.qjs".into(),
            capability: "storage.local".into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints::default(),
        });
        let broker = Arc::new(CapabilityBroker::with_core_providers(
            permissions,
            storage,
            Arc::new(NetworkClientManager::new()),
        ));

        let mgr = RuntimeManager::new(broker);
        mgr.register_runtime(Arc::new(QuickJsRuntime::new()))
            .await
            .unwrap();

        let plugin_dir = dir.path().join("plugin");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();
        fs::write(
            plugin_dir.join("dist/worker.js"),
            r#"
            globalThis.__miyunaHandler = {
                invoke(op, args) {
                    if (op === "ping") {
                        miyuna.broker.invoke("storage.local", "setItem", { key: "k", value: args.msg });
                        return miyuna.broker.invoke("storage.local", "getItem", { key: "k" });
                    }
                    return null;
                }
            };
            "#,
        )
        .unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.qjs",
                "name": "QJS Test",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "quickjs-module", "entry": "dist/worker.js" }
            }"#,
        )
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let res = mgr
            .invoke(
                "org.miyunadev.qjs",
                "ping",
                serde_json::json!({ "msg": "hello-qjs" }),
            )
            .await
            .unwrap();
        assert_eq!(res["value"], "hello-qjs");
    }

    #[tokio::test]
    async fn resolves_bare_and_relative_modules_isolated_per_extension() {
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
        mgr.register_runtime(Arc::new(QuickJsRuntime::new()))
            .await
            .unwrap();

        let plugin_dir = dir.path().join("plugin-deps");
        let installed_parser = plugin_dir.join("dependencies/installed/example-parser-2.1.4");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();
        fs::create_dir_all(&installed_parser).unwrap();

        fs::write(
            installed_parser.join("index.js"),
            r#"exports.parse = function(s) { return "parsed:" + s; };"#,
        )
        .unwrap();
        fs::write(
            plugin_dir.join("dist/helper.js"),
            r#"exports.wrap = function(s) { return "[" + s + "]"; };"#,
        )
        .unwrap();
        fs::write(
            plugin_dir.join("dist/worker.js"),
            r#"
            const parser = require("example-parser");
            const helper = require("./helper.js");
            globalThis.__miyunaHandler = {
                invoke(op, args) {
                    if (op === "parse") {
                        return { out: helper.wrap(parser.parse(args.text)) };
                    }
                    if (op === "escape") {
                        return require("../../outside.js");
                    }
                    return null;
                }
            };
            "#,
        )
        .unwrap();

        let lockfile = Lockfile::new(
            "org.miyunadev.qjs-deps",
            "1.0.0",
            None,
            vec![uee_package_manager::LockedDependency {
                name: "example-parser".into(),
                version: "2.1.4".into(),
                source: "official-registry".into(),
                integrity: "sha256-0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
                scope: uee_package_manager::DependencyScope::Extension,
                entry: Some("index.js".into()),
                license: Some("MIT".into()),
            }],
        );
        lockfile
            .write_atomic(&plugin_dir.join("dependencies/dependencies.lock.json"))
            .unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.qjs-deps",
                "name": "QJS Deps Test",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "quickjs-module", "entry": "dist/worker.js" }
            }"#,
        )
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let res = mgr
            .invoke(
                "org.miyunadev.qjs-deps",
                "parse",
                serde_json::json!({ "text": "adr011" }),
            )
            .await
            .unwrap();
        assert_eq!(res["out"], "[parsed:adr011]");

        // Path traversal via require must fail safely inside QuickJS without leaking host files.
        let escape_err = mgr
            .invoke("org.miyunadev.qjs-deps", "escape", serde_json::json!({}))
            .await
            .unwrap_err();
        assert!(matches!(escape_err, UeeError::Internal(_)));
    }

    #[tokio::test]
    async fn resolves_async_promise_from_handler_invoke() {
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
        mgr.register_runtime(Arc::new(QuickJsRuntime::new()))
            .await
            .unwrap();

        let plugin_dir = dir.path().join("plugin-async");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();
        fs::write(
            plugin_dir.join("dist/worker.js"),
            r#"
            globalThis.__miyunaHandler = {
                async invoke(op, args) {
                    if (op === "asyncAdd") {
                        const a = await Promise.resolve(args.a);
                        const b = await Promise.resolve(args.b);
                        return { sum: a + b };
                    }
                    if (op === "asyncReject") {
                        throw new Error("async-boom");
                    }
                    return null;
                }
            };
            "#,
        )
        .unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.qjs-async",
                "name": "QJS Async Test",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "quickjs-module", "entry": "dist/worker.js" }
            }"#,
        )
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let res = mgr
            .invoke(
                "org.miyunadev.qjs-async",
                "asyncAdd",
                serde_json::json!({ "a": 19, "b": 23 }),
            )
            .await
            .unwrap();
        assert_eq!(res["sum"], 42);

        let rej = mgr
            .invoke("org.miyunadev.qjs-async", "asyncReject", serde_json::json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(rej, UeeError::Internal(ref msg) if msg.contains("async-boom")),
            "expected async rejection to include 'async-boom', got: {rej:?}"
        );
    }

    #[tokio::test]
    async fn formats_thrown_js_error_message_instead_of_generic_exception() {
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
        mgr.register_runtime(Arc::new(QuickJsRuntime::new()))
            .await
            .unwrap();

        let plugin_dir = dir.path().join("plugin-err");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();
        fs::write(
            plugin_dir.join("dist/worker.js"),
            r#"throw new Error("boom");"#,
        )
        .unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.qjs-err",
                "name": "QJS Err Test",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "quickjs-module", "entry": "dist/worker.js" }
            }"#,
        )
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let err = mgr
            .invoke("org.miyunadev.qjs-err", "ping", serde_json::json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(err, UeeError::Validation(ref msg) if msg.contains("boom")),
            "expected UeeError::Validation containing 'boom', got: {err:?}"
        );
    }
}

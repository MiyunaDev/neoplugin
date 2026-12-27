//! JVM sidecar runtime (`ExtensionRuntime`) communicating via NDJSON over `stdin`/`stdout`.

pub mod config;
pub mod sidecar;

pub use config::{parse_java_major_version, verify_java_version, JvmSidecarConfig};
pub use sidecar::SidecarProcess;

use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::RwLock as AsyncRwLock;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use uee_broker::CapabilityBroker;
use uee_core::{ArtifactType, PluginManifest, UeeError};
use uee_runtime_manager::{ExtensionRuntime, LoadedPluginContext};

#[derive(Debug, Clone)]
struct JvmSourceMeta {
    source_id: String,
}

#[derive(Clone)]
struct LoadedProcess {
    process: Arc<SidecarProcess>,
    cancel_token: CancellationToken,
    source_meta: Option<JvmSourceMeta>,
}

/// Discovers the standalone UEE JVM bridge JAR (`uee-jvm-bridge.jar` or `aniyomi-bridge.jar`).
pub fn find_jvm_bridge_jar(install_dir: &Path) -> Option<PathBuf> {
    for env_key in ["UEE_JVM_BRIDGE_JAR", "UEE_ANIYOMI_BRIDGE_JAR"] {
        if let Some(env_path) = std::env::var_os(env_key) {
            let p = PathBuf::from(env_path);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    const BRIDGE_NAMES: &[&str] = &["uee-jvm-bridge.jar", "aniyomi-bridge.jar"];
    for name in BRIDGE_NAMES {
        let candidate = install_dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            for name in BRIDGE_NAMES {
                for candidate in [
                    exe_dir.join(name),
                    exe_dir.parent().map(|p| p.join("jvm").join(name)).unwrap_or_default(),
                    exe_dir
                        .parent()
                        .and_then(|p| p.parent())
                        .map(|p| p.join("jvm").join(name))
                        .unwrap_or_default(),
                ] {
                    if !candidate.as_os_str().is_empty() && candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }

    for ancestor in install_dir.ancestors().skip(1) {
        for name in BRIDGE_NAMES {
            for sub in [
                ancestor.join("runtime").join(name),
                ancestor.join("jvm").join(name),
                ancestor.join(name),
            ] {
                if sub.is_file() {
                    return Some(sub);
                }
            }
        }
    }

    None
}

fn parse_if_json_string(val: Value) -> Value {
    if let Value::String(ref s) = val {
        if let Ok(parsed) = serde_json::from_str::<Value>(s) {
            return parsed;
        }
    }
    val
}

fn build_media_arg(args: &Value) -> Value {
    if let Some(media) = args.get("media") {
        if media.is_object() {
            return media.clone();
        }
        if let Some(s) = media.as_str() {
            if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                if parsed.is_object() {
                    return parsed;
                }
            }
        }
    }

    let mut out = Map::new();
    let url = args
        .get("url")
        .or_else(|| args.get("id"))
        .or_else(|| args.get("mangaId"))
        .or_else(|| args.get("mediaId"))
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    let title = args
        .get("title")
        .or_else(|| args.get("name"))
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    out.insert("url".into(), url);
    out.insert("title".into(), title);

    if let Some(cover) = args
        .get("cover")
        .or_else(|| args.get("thumbnail_url"))
        .or_else(|| args.get("poster"))
    {
        out.insert("thumbnail_url".into(), cover.clone());
    }
    Value::Object(out)
}

fn build_episode_arg(args: &Value) -> Value {
    if let Some(ep) = args.get("episode").or_else(|| args.get("chapter")) {
        if ep.is_object() {
            return ep.clone();
        }
        if let Some(s) = ep.as_str() {
            if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                if parsed.is_object() {
                    return parsed;
                }
            }
        }
    }

    let mut out = Map::new();
    let url = args
        .get("url")
        .or_else(|| args.get("id"))
        .or_else(|| args.get("chapterId"))
        .or_else(|| args.get("episodeId"))
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    let name = args
        .get("name")
        .or_else(|| args.get("title"))
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    out.insert("url".into(), url);
    out.insert("name".into(), name);
    Value::Object(out)
}

fn translate_jvm_op<'a>(
    meta: &JvmSourceMeta,
    operation: &'a str,
    args: Value,
) -> (&'a str, Value) {
    let page = args.get("page").and_then(|v| v.as_i64()).unwrap_or(1);
    let source_id = args
        .get("sourceId")
        .and_then(|v| v.as_str())
        .unwrap_or(&meta.source_id);
    match operation {
        "getPopular" => (
            "getPopular",
            json!({
                "sourceId": source_id,
                "page": page
            }),
        ),
        "getLatestUpdates" | "getLatest" => (
            "getLatestUpdates",
            json!({
                "sourceId": source_id,
                "page": page
            }),
        ),
        "search" => {
            let query = args
                .get("query")
                .or_else(|| args.get("searchTerm"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            (
                "search",
                json!({
                    "sourceId": source_id,
                    "query": query,
                    "page": page,
                    "filters": args.get("filters").cloned().unwrap_or_else(|| json!([]))
                }),
            )
        }
        "getDetail" | "getDetails" | "getChapters" => (
            "getDetail",
            json!({
                "sourceId": source_id,
                "media": build_media_arg(&args)
            }),
        ),
        "getPageList" | "getContent" => (
            "getPageList",
            json!({
                "sourceId": source_id,
                "episode": build_episode_arg(&args)
            }),
        ),
        "getVideoList" => (
            "getVideoList",
            json!({
                "sourceId": source_id,
                "episode": build_episode_arg(&args)
            }),
        ),
        "getFilterList" | "getFilters" => (
            "getFilterList",
            json!({
                "sourceId": source_id
            }),
        ),
        other => (other, args),
    }
}

fn ensure_id_and_title(item: Value) -> Value {
    let Value::Object(mut map) = item else {
        return item;
    };
    let has_id = map.get("id").is_some_and(|v| !v.is_null());
    if !has_id {
        if let Some(url) = map.get("url").cloned() {
            map.insert("id".into(), url);
        }
    }
    let has_title = map.get("title").is_some_and(|v| !v.is_null());
    if !has_title {
        if let Some(name) = map.get("name").cloned() {
            map.insert("title".into(), name);
        }
    }
    Value::Object(map)
}

/// Normalizes JVM sidecar JSON responses into the standard UEE shape.
pub fn normalize_jvm_response(val: Value) -> Value {
    let val = parse_if_json_string(val);
    match val {
        Value::Object(mut map) => {
            if let Some(list) = map.get("list").and_then(|v| v.as_array()).cloned() {
                let items: Vec<Value> = list.into_iter().map(ensure_id_and_title).collect();
                map.insert("items".into(), Value::Array(items));
            }
            if let Some(chapters) = map.get("chapters").and_then(|v| v.as_array()).cloned() {
                let normalized: Vec<Value> = chapters.into_iter().map(ensure_id_and_title).collect();
                map.insert("chapters".into(), Value::Array(normalized));
            } else if let Some(episodes) = map.get("episodes").and_then(|v| v.as_array()).cloned() {
                let normalized: Vec<Value> = episodes
                    .into_iter()
                    .map(|ep| {
                        let Value::Object(mut ep_map) = ensure_id_and_title(ep) else {
                            return Value::Null;
                        };
                        let has_number = ep_map.get("number").is_some_and(|v| !v.is_null());
                        if !has_number {
                            if let Some(n) = ep_map
                                .get("episode_number")
                                .or_else(|| ep_map.get("chapterNumber"))
                                .cloned()
                            {
                                ep_map.insert("number".into(), n);
                            }
                        }
                        Value::Object(ep_map)
                    })
                    .collect();
                map.insert("chapters".into(), Value::Array(normalized));
            }
            Value::Object(map)
        }
        Value::Array(items) => {
            let normalized: Vec<Value> = items
                .into_iter()
                .map(|item| {
                    let Value::Object(mut map) = item else {
                        return item;
                    };
                    let has_image_url = map.get("imageUrl").is_some_and(|v| !v.is_null());
                    if !has_image_url {
                        if let Some(url) = map.get("url").cloned() {
                            map.insert("imageUrl".into(), url);
                        }
                    }
                    let has_url = map.get("url").is_some_and(|v| !v.is_null());
                    if !has_url {
                        if let Some(image_url) = map.get("imageUrl").cloned() {
                            map.insert("url".into(), image_url);
                        }
                    }
                    Value::Object(map)
                })
                .collect();
            Value::Array(normalized)
        }
        other => other,
    }
}

/// `ExtensionRuntime` implementation that isolates each JVM extension in a dedicated sidecar subprocess.
pub struct JvmRuntime {
    config: JvmSidecarConfig,
    broker: RwLock<Option<Arc<CapabilityBroker>>>,
    processes: AsyncRwLock<HashMap<String, LoadedProcess>>,
    network_config: RwLock<JvmNetworkConfig>,
}

#[derive(Debug, Clone)]
struct JvmNetworkConfig {
    doh_url: Option<String>,
    proxy_url: Option<String>,
    user_agent: Option<String>,
}

impl JvmNetworkConfig {
    fn from_env() -> Self {
        let doh_url = match std::env::var("UEE_DOH_URL") {
            Ok(v) if v.trim().eq_ignore_ascii_case("off") || v.trim().is_empty() => None,
            Ok(v) => Some(v.trim().to_string()),
            Err(_) => Some("https://cloudflare-dns.com/dns-query".to_string()),
        };
        let proxy_url = std::env::var("UEE_PROXY_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let user_agent = std::env::var("UEE_USER_AGENT")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        Self {
            doh_url,
            proxy_url,
            user_agent,
        }
    }

    fn to_init_client_json(&self) -> String {
        json!({
            "dns": self.doh_url.as_deref().unwrap_or(""),
            "proxy": self.proxy_url,
            "userAgent": self.user_agent,
        })
        .to_string()
    }
}

impl Default for JvmRuntime {
    fn default() -> Self {
        Self::new(JvmSidecarConfig::default())
    }
}

impl JvmRuntime {
    /// Creates a new `JvmRuntime` with the given sidecar configuration.
    pub fn new(config: JvmSidecarConfig) -> Self {
        Self {
            config,
            broker: RwLock::new(None),
            processes: AsyncRwLock::new(HashMap::new()),
            network_config: RwLock::new(JvmNetworkConfig::from_env()),
        }
    }

    /// Returns a reference to the sidecar configuration.
    pub fn config(&self) -> &JvmSidecarConfig {
        &self.config
    }

    /// Returns recent stderr/lifecycle log lines for a loaded JVM plugin.
    pub async fn get_logs(&self, plugin_id: &str) -> Vec<String> {
        let guard = self.processes.read().await;
        guard
            .get(plugin_id)
            .map(|lp| lp.process.recent_logs())
            .unwrap_or_default()
    }

    /// Returns recent stderr/lifecycle log lines for all loaded JVM plugins.
    pub async fn all_logs(&self) -> Vec<(String, Vec<String>)> {
        let guard = self.processes.read().await;
        guard
            .iter()
            .map(|(id, lp)| (id.clone(), lp.process.recent_logs()))
            .collect()
    }

    /// Updates DoH/proxy/User-Agent configuration and pushes `initClient` to active Aniyomi sidecars.
    pub async fn update_network_config(
        &self,
        doh_url: Option<String>,
        proxy_url: Option<String>,
        user_agent: Option<String>,
    ) {
        let payload = {
            let mut cfg = self.network_config.write().expect("network_config lock poisoned");
            if let Some(doh) = doh_url {
                cfg.doh_url = if doh.trim().eq_ignore_ascii_case("off") || doh.trim().is_empty() {
                    None
                } else {
                    Some(doh.trim().to_string())
                };
            }
            if let Some(proxy) = proxy_url {
                cfg.proxy_url = if proxy.trim().is_empty() {
                    None
                } else {
                    Some(proxy.trim().to_string())
                };
            }
            if let Some(ua) = user_agent {
                cfg.user_agent = if ua.trim().is_empty() {
                    None
                } else {
                    Some(ua.trim().to_string())
                };
            }
            cfg.to_init_client_json()
        };

        let targets: Vec<(String, LoadedProcess)> = {
            let guard = self.processes.read().await;
            guard
                .iter()
                .filter(|(_, lp)| lp.source_meta.is_some())
                .map(|(id, lp)| (id.clone(), lp.clone()))
                .collect()
        };

        for (plugin_id, lp) in targets {
            if let Err(err) = lp
                .process
                .invoke(
                    "initClient",
                    json!({ "data": payload }),
                    Duration::from_secs(15),
                    &lp.cancel_token,
                )
                .await
            {
                warn!(plugin_id = %plugin_id, error = %err, "Failed updating Aniyomi sidecar initClient");
            }
        }
    }
}

#[async_trait]
impl ExtensionRuntime for JvmRuntime {
    fn runtime_id(&self) -> &str {
        "jvm"
    }

    fn supports_manifest(&self, manifest: &PluginManifest) -> bool {
        manifest.artifact.artifact_type == ArtifactType::JvmModule
    }

    async fn initialize(&self, broker: Arc<CapabilityBroker>) -> Result<(), UeeError> {
        *self.broker.write().expect("broker lock poisoned") = Some(broker);
        Ok(())
    }

    async fn load(&self, ctx: &LoadedPluginContext) -> Result<(), UeeError> {
        let entry_path = ctx.install_dir.join(&ctx.manifest.artifact.entry);
        let is_apk = self.config.use_jvm_flags
            && entry_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("apk"));

        let bridge_jar = if is_apk {
            Some(find_jvm_bridge_jar(&ctx.install_dir).ok_or_else(|| {
                UeeError::Validation(
                    "Aniyomi/Tachiyomi .apk extensions require a UEE JVM bridge JAR (uee-jvm-bridge.jar or aniyomi-bridge.jar) and Java 21+ on desktop.".into(),
                )
            })?)
        } else {
            None
        };

        if self.config.use_jvm_flags && !entry_path.exists() {
            return Err(UeeError::NotFound(format!(
                "JVM entry artifact not found: '{}'",
                entry_path.display()
            )));
        }

        // Replace any existing sidecar for this plugin_id cleanly.
        if let Some(old) = self.processes.write().await.remove(&ctx.manifest.id) {
            old.process.shutdown().await;
        }

        let spawn_target = bridge_jar.as_deref().unwrap_or(&entry_path);
        let spawn_args = self.config.build_spawn_args(spawn_target);
        let process = Arc::new(SidecarProcess::spawn(
            ctx.manifest.id.clone(),
            &self.config.command,
            &spawn_args,
            &ctx.install_dir,
        )?);

        info!(
            plugin_id = %ctx.manifest.id,
            command = %self.config.command,
            is_aniyomi_apk = is_apk,
            "Spawned JVM sidecar process"
        );

        let source_meta = if is_apk
            || entry_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
        {
            let source_id = ctx
                .manifest
                .id
                .strip_prefix("org.aniyomi.")
                .or_else(|| ctx.manifest.id.strip_prefix("org.koitharu.kotatsu."))
                .unwrap_or(&ctx.manifest.id)
                .to_string();

            if is_apk {
                let init_client_data = self
                    .network_config
                    .read()
                    .expect("network_config lock poisoned")
                    .to_init_client_json();
                if let Err(err) = process
                    .invoke(
                        "initClient",
                        json!({ "data": init_client_data }),
                        Duration::from_secs(15),
                        &ctx.cancel_token,
                    )
                    .await
                {
                    warn!(
                        plugin_id = %ctx.manifest.id,
                        error = %err,
                        "Failed configuring JVM sidecar network via initClient"
                    );
                }
            }

            Some(JvmSourceMeta { source_id })
        } else {
            None
        };

        self.processes.write().await.insert(
            ctx.manifest.id.clone(),
            LoadedProcess {
                process,
                cancel_token: ctx.cancel_token.clone(),
                source_meta,
            },
        );

        Ok(())
    }

    async fn invoke(&self, plugin_id: &str, operation: &str, args: Value) -> Result<Value, UeeError> {
        let _broker = self
            .broker
            .read()
            .expect("broker lock poisoned")
            .clone()
            .ok_or_else(|| UeeError::Internal("JvmRuntime not initialized".into()))?;

        let loaded = {
            let guard = self.processes.read().await;
            guard.get(plugin_id).cloned().ok_or_else(|| {
                UeeError::NotFound(format!("JVM plugin '{plugin_id}' is not loaded"))
            })?
        };

        let timeout = Duration::from_secs(self.config.invocation_timeout_secs);
        if let Some(ref meta) = loaded.source_meta {
            let (mapped_op, mapped_args) = translate_jvm_op(meta, operation, args);
            let raw = loaded
                .process
                .invoke(mapped_op, mapped_args, timeout, &loaded.cancel_token)
                .await?;
            Ok(normalize_jvm_response(raw))
        } else {
            loaded
                .process
                .invoke(operation, args, timeout, &loaded.cancel_token)
                .await
        }
    }

    async fn unload(&self, plugin_id: &str) -> Result<(), UeeError> {
        if let Some(loaded) = self.processes.write().await.remove(plugin_id) {
            loaded.process.shutdown().await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;
    use uee_permissions::PermissionStore;

    fn test_manifest(id: &str) -> PluginManifest {
        PluginManifest::parse_json(&json!({
            "id": id,
            "name": "Test JVM Plugin",
            "version": "1.0.0",
            "engines": { "miyuna": "^1.0.0" },
            "artifact": { "type": "jvm-module", "entry": "plugin.jar" },
            "capabilities": []
        })
        .to_string())
        .unwrap()
    }

    fn echo_sidecar_config() -> JvmSidecarConfig {
        #[cfg(windows)]
        {
            let script = r#"
$ErrorActionPreference = 'Stop'
while ($null -ne ($line = [Console]::In.ReadLine())) {
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    $req = $line | ConvertFrom-Json
    $resp = @{
        id = $req.id
        success = $true
        data = @{
            echoMethod = $req.method
            echoArgs = $req.args
        }
    } | ConvertTo-Json -Compress -Depth 10
    [Console]::Out.WriteLine($resp)
    [Console]::Out.Flush()
}
"#;
            JvmSidecarConfig::custom(
                "powershell",
                vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    script.into(),
                ],
            )
        }
        #[cfg(not(windows))]
        {
            let script = r#"
while IFS= read -r line; do
    [ -z "$line" ] && continue
    id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    method=$(printf '%s\n' "$line" | sed -n 's/.*"method":"\([^"]*\)".*/\1/p')
    printf '{"id":%s,"success":true,"data":{"echoMethod":"%s","echoArgs":{}}}\n' "$id" "$method"
done
"#;
            JvmSidecarConfig::custom("sh", vec!["-c".into(), script.into()])
        }
    }

    fn slow_sidecar_config() -> JvmSidecarConfig {
        #[cfg(windows)]
        {
            JvmSidecarConfig::custom(
                "powershell",
                vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    "Start-Sleep -Seconds 10".into(),
                ],
            )
        }
        #[cfg(not(windows))]
        {
            JvmSidecarConfig::custom("sh", vec!["-c".into(), "sleep 10".into()])
        }
    }

    fn crash_sidecar_config() -> JvmSidecarConfig {
        #[cfg(windows)]
        {
            JvmSidecarConfig::custom(
                "powershell",
                vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    "exit 1".into(),
                ],
            )
        }
        #[cfg(not(windows))]
        {
            JvmSidecarConfig::custom("sh", vec!["-c".into(), "exit 1".into()])
        }
    }

    #[test]
    fn parses_java_major_versions() {
        assert_eq!(
            parse_java_major_version("openjdk version \"21.0.4\" 2024-07-16\nOpenJDK Runtime Environment"),
            Some(21)
        );
        assert_eq!(
            parse_java_major_version("java version \"17.0.1\" 2021-10-19 LTS"),
            Some(17)
        );
        assert_eq!(
            parse_java_major_version("java version \"1.8.0_412\""),
            Some(8)
        );
        assert_eq!(parse_java_major_version("openjdk version \"22-ea\""), Some(22));
        assert_eq!(parse_java_major_version("no version here"), None);
    }

    #[test]
    fn default_config_matches_spec() {
        let cfg = JvmSidecarConfig::default();
        assert_eq!(cfg.command, "java");
        assert_eq!(cfg.min_java_version, 21);
        assert_eq!(cfg.min_heap_mb, 128);
        assert_eq!(cfg.max_heap_mb, 3072);
        assert_eq!(cfg.invocation_timeout_secs, 120);
        let args = cfg.build_spawn_args(std::path::Path::new("ext/plugin.jar"));
        assert!(args.contains(&"-Xms128m".to_string()));
        assert!(args.contains(&"-Xmx3072m".to_string()));
        assert!(args.contains(&"-jar".to_string()));
    }

    #[tokio::test]
    async fn ndjson_sidecar_end_to_end_and_unload() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("plugin.jar"), b"dummy").unwrap();

        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let runtime = JvmRuntime::new(echo_sidecar_config());
        runtime.initialize(broker).await.unwrap();

        let manifest = test_manifest("com.example.jvm.echo");
        assert!(runtime.supports_manifest(&manifest));

        let ctx = LoadedPluginContext {
            manifest: manifest.clone(),
            install_dir: dir.path().to_path_buf(),
            cancel_token: CancellationToken::new(),
        };
        runtime.load(&ctx).await.unwrap();

        let res = runtime
            .invoke("com.example.jvm.echo", "search", json!({"query": "one piece"}))
            .await
            .unwrap();
        assert_eq!(res["echoMethod"], "search");

        runtime.unload("com.example.jvm.echo").await.unwrap();
        let err = runtime
            .invoke("com.example.jvm.echo", "search", json!({}))
            .await
            .unwrap_err();
        assert!(matches!(err, UeeError::NotFound(_)));
    }

    #[tokio::test]
    async fn sidecar_enforces_invocation_timeout() {
        let dir = tempdir().unwrap();
        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let mut cfg = slow_sidecar_config();
        cfg.invocation_timeout_secs = 1;

        let runtime = JvmRuntime::new(cfg);
        runtime.initialize(broker).await.unwrap();

        let ctx = LoadedPluginContext {
            manifest: test_manifest("com.example.jvm.slow"),
            install_dir: dir.path().to_path_buf(),
            cancel_token: CancellationToken::new(),
        };
        runtime.load(&ctx).await.unwrap();

        let err = runtime
            .invoke("com.example.jvm.slow", "hang", json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(err, UeeError::Timeout(_)),
            "expected Timeout, got {err:?}"
        );
        runtime.unload("com.example.jvm.slow").await.unwrap();
    }

    #[tokio::test]
    async fn sidecar_detects_unexpected_exit() {
        let dir = tempdir().unwrap();
        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let runtime = JvmRuntime::new(crash_sidecar_config());
        runtime.initialize(broker).await.unwrap();

        let ctx = LoadedPluginContext {
            manifest: test_manifest("com.example.jvm.crash"),
            install_dir: dir.path().to_path_buf(),
            cancel_token: CancellationToken::new(),
        };
        runtime.load(&ctx).await.unwrap();

        // Give the child process a brief moment to exit with status 1
        tokio::time::sleep(Duration::from_millis(250)).await;

        let err = runtime
            .invoke("com.example.jvm.crash", "ping", json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(err, UeeError::Internal(_)),
            "expected Internal error on crashed sidecar, got {err:?}"
        );
        runtime.unload("com.example.jvm.crash").await.unwrap();
    }

    #[tokio::test]
    async fn load_rejects_apk_when_use_jvm_flags_enabled() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("ext.apk"), b"dummy").unwrap();

        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let runtime = JvmRuntime::new(JvmSidecarConfig::default());
        runtime.initialize(broker).await.unwrap();

        let mut manifest = test_manifest("com.example.jvm.apk");
        manifest.artifact.entry = "ext.apk".to_string();

        let ctx = LoadedPluginContext {
            manifest,
            install_dir: dir.path().to_path_buf(),
            cancel_token: CancellationToken::new(),
        };
        let err = runtime.load(&ctx).await.unwrap_err();
        assert!(
            matches!(
                err,
                UeeError::Validation(ref msg)
                    if msg.contains("uee-jvm-bridge.jar")
                        && msg.contains("aniyomi-bridge.jar")
                        && msg.contains("Java 21+")
            ),
            "expected Validation error for .apk, got {err:?}"
        );
    }

    #[test]
    fn find_jvm_bridge_jar_discovers_install_dir_and_ancestor_runtime() {
        let root = tempdir().unwrap();
        let install_dir = root.path().join("plugins").join("ext");
        fs::create_dir_all(&install_dir).unwrap();

        // Ancestor <root>/runtime/uee-jvm-bridge.jar
        let runtime_dir = root.path().join("runtime");
        fs::create_dir_all(&runtime_dir).unwrap();
        let ancestor_jar = runtime_dir.join("uee-jvm-bridge.jar");
        fs::write(&ancestor_jar, b"jar").unwrap();
        assert_eq!(find_jvm_bridge_jar(&install_dir), Some(ancestor_jar));

        // Direct install_dir takes precedence over ancestor
        let direct_jar = install_dir.join("uee-jvm-bridge.jar");
        fs::write(&direct_jar, b"jar").unwrap();
        assert_eq!(find_jvm_bridge_jar(&install_dir), Some(direct_jar));
    }

    #[test]
    fn normalize_jvm_response_maps_list_to_items_and_chapters() {
        let input = json!({
            "list": [
                { "title": "Solo", "url": "/manga/solo", "cover": "https://img/solo.jpg" },
                { "name": "Tower", "url": "/manga/tower" }
            ],
            "hasNextPage": true
        });
        let out = normalize_jvm_response(input);
        assert_eq!(out["hasNextPage"], true);
        let items = out["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["id"], "/manga/solo");
        assert_eq!(items[0]["title"], "Solo");
        assert_eq!(items[1]["id"], "/manga/tower");
        assert_eq!(items[1]["title"], "Tower");

        // JSON string input + chapters normalization
        let chapters_str = Value::String(
            json!({
                "title": "Solo",
                "chapters": [
                    { "name": "Ch 1", "url": "/ch/1" }
                ]
            })
            .to_string(),
        );
        let ch_out = normalize_jvm_response(chapters_str);
        assert_eq!(ch_out["chapters"][0]["id"], "/ch/1");
        assert_eq!(ch_out["chapters"][0]["title"], "Ch 1");

        // Page array normalization
        let pages_out = normalize_jvm_response(json!([
            { "url": "https://cdn/1.jpg", "index": 0 }
        ]));
        assert_eq!(pages_out[0]["imageUrl"], "https://cdn/1.jpg");
    }

    #[test]
    fn translate_jvm_op_maps_methods_and_args() {
        let meta = JvmSourceMeta {
            source_id: "12345".into(),
        };
        let (op, args) = translate_jvm_op(
            &meta,
            "search",
            json!({ "searchTerm": "naruto", "page": 2 }),
        );
        assert_eq!(op, "search");
        assert_eq!(args["sourceId"], "12345");
        assert_eq!(args["query"], "naruto");
        assert_eq!(args["page"], 2);
        assert_eq!(args["filters"], json!([]));

        let (op_det, args_det) = translate_jvm_op(
            &meta,
            "getChapters",
            json!({ "id": "/manga/1", "title": "Naruto" }),
        );
        assert_eq!(op_det, "getDetail");
        assert_eq!(args_det["media"]["url"], "/manga/1");
        assert_eq!(args_det["media"]["title"], "Naruto");
    }

    #[test]
    fn sidecar_spawn_missing_command_returns_clear_error() {
        let dir = tempdir().unwrap();
        let err = match SidecarProcess::spawn(
            "com.example.missing".into(),
            "definitely-nonexistent-java-binary-xyz",
            &[],
            dir.path(),
        ) {
            Ok(_) => panic!("expected spawn to fail for missing binary"),
            Err(e) => e,
        };
        assert!(
            matches!(err, UeeError::Internal(ref msg) if msg.contains("was not found on PATH")),
            "expected clear NotFound message, got {err:?}"
        );
    }
}

//! Capability Provider & Declarative Loader for `theme-bundle` extensions (zero code execution).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, RwLock};
use uee_broker::{CapabilityBroker, CapabilityProvider};
use uee_core::{is_safe_relative_path, ArtifactType, PluginManifest, UeeError};
use uee_permissions::PermissionGrant;
use uee_runtime_manager::{ExtensionRuntime, LoadedPluginContext};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeBundle {
    pub name: String,
    pub mode: Option<String>,
    pub colors: HashMap<String, String>,
    #[serde(default)]
    pub typography: HashMap<String, Value>,
    #[serde(default)]
    pub spacing: HashMap<String, Value>,
    #[serde(default)]
    pub assets: HashMap<String, String>,
}

impl ThemeBundle {
    pub fn validate(&self) -> Result<(), UeeError> {
        if self.name.trim().is_empty() {
            return Err(UeeError::Validation("Theme bundle 'name' cannot be empty".into()));
        }
        if self.colors.is_empty() {
            return Err(UeeError::Validation("Theme bundle must define at least one color token".into()));
        }
        for (asset_key, rel_path) in &self.assets {
            if !is_safe_relative_path(rel_path) {
                return Err(UeeError::Security(format!(
                    "Unsafe theme asset path for '{asset_key}': '{rel_path}'"
                )));
            }
            let lower = rel_path.to_ascii_lowercase();
            if lower.ends_with(".js") || lower.ends_with(".html") || lower.ends_with(".exe") {
                return Err(UeeError::Security(format!(
                    "Executable or script asset forbidden in theme-bundle: '{rel_path}'"
                )));
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct ThemeRegistry {
    themes: RwLock<HashMap<String, ThemeBundle>>,
    active_theme: RwLock<Option<String>>,
}

impl ThemeRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, plugin_id: &str, bundle: ThemeBundle) {
        self.themes
            .write()
            .expect("themes lock poisoned")
            .insert(plugin_id.to_string(), bundle);
    }

    pub fn unregister(&self, plugin_id: &str) {
        self.themes
            .write()
            .expect("themes lock poisoned")
            .remove(plugin_id);
    }

    pub fn get(&self, plugin_id: &str) -> Option<ThemeBundle> {
        self.themes
            .read()
            .expect("themes lock poisoned")
            .get(plugin_id)
            .cloned()
    }

    pub fn set_active(&self, plugin_id: &str) -> Result<(), UeeError> {
        if !self
            .themes
            .read()
            .expect("themes lock poisoned")
            .contains_key(plugin_id)
        {
            return Err(UeeError::NotFound(format!("Theme '{plugin_id}' is not loaded")));
        }
        *self.active_theme.write().expect("active_theme lock poisoned") = Some(plugin_id.to_string());
        Ok(())
    }
}

pub struct ThemeRuntime {
    registry: Arc<ThemeRegistry>,
}

impl ThemeRuntime {
    pub fn new(registry: Arc<ThemeRegistry>) -> Self {
        Self { registry }
    }
}

#[async_trait]
impl ExtensionRuntime for ThemeRuntime {
    fn runtime_id(&self) -> &str {
        "declarative-theme"
    }

    fn supports_manifest(&self, manifest: &PluginManifest) -> bool {
        manifest.artifact.artifact_type == ArtifactType::ThemeBundle
    }

    async fn initialize(&self, _broker: Arc<CapabilityBroker>) -> Result<(), UeeError> {
        Ok(())
    }

    async fn load(&self, ctx: &LoadedPluginContext) -> Result<(), UeeError> {
        let entry_path = ctx.install_dir.join(&ctx.manifest.artifact.entry);
        let raw = fs::read_to_string(&entry_path).map_err(|e| {
            UeeError::NotFound(format!(
                "Failed reading theme bundle '{}': {e}",
                entry_path.display()
            ))
        })?;
        let bundle: ThemeBundle = serde_json::from_str(&raw)
            .map_err(|e| UeeError::Validation(format!("Invalid theme tokens JSON: {e}")))?;
        bundle.validate()?;
        self.registry.register(&ctx.manifest.id, bundle);
        Ok(())
    }

    async fn invoke(&self, plugin_id: &str, operation: &str, _args: Value) -> Result<Value, UeeError> {
        match operation {
            "getTokens" | "theme.getTokens" => {
                let bundle = self
                    .registry
                    .get(plugin_id)
                    .ok_or_else(|| UeeError::NotFound(format!("Theme '{plugin_id}' not loaded")))?;
                serde_json::to_value(bundle).map_err(|e| UeeError::Internal(e.to_string()))
            }
            "apply" | "theme.apply" => {
                self.registry.set_active(plugin_id)?;
                Ok(json!({ "applied": true, "pluginId": plugin_id }))
            }
            other => Err(UeeError::Validation(format!(
                "Unsupported theme operation: '{other}'"
            ))),
        }
    }

    async fn unload(&self, plugin_id: &str) -> Result<(), UeeError> {
        self.registry.unregister(plugin_id);
        Ok(())
    }
}

pub struct ThemeCapabilityProvider {
    registry: Arc<ThemeRegistry>,
}

impl ThemeCapabilityProvider {
    pub fn new(registry: Arc<ThemeRegistry>) -> Self {
        Self { registry }
    }
}

#[async_trait]
impl CapabilityProvider for ThemeCapabilityProvider {
    fn capability_id(&self) -> &str {
        "theme.tokens"
    }

    fn supported_operations(&self) -> Vec<String> {
        vec!["getTokens".into(), "apply".into()]
    }

    async fn invoke(
        &self,
        plugin_id: &str,
        operation: &str,
        args: Value,
        _grant: &PermissionGrant,
    ) -> Result<Value, UeeError> {
        let target_id = args
            .get("pluginId")
            .and_then(|v| v.as_str())
            .unwrap_or(plugin_id);
        match operation {
            "getTokens" | "theme.getTokens" => {
                let bundle = self
                    .registry
                    .get(target_id)
                    .ok_or_else(|| UeeError::NotFound(format!("Theme '{target_id}' not loaded")))?;
                serde_json::to_value(bundle).map_err(|e| UeeError::Internal(e.to_string()))
            }
            "apply" | "theme.apply" => {
                self.registry.set_active(target_id)?;
                Ok(json!({ "applied": true, "pluginId": target_id }))
            }
            other => Err(UeeError::Validation(format!(
                "Unsupported theme.tokens operation: '{other}'"
            ))),
        }
    }
}

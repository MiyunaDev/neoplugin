//! Hierarchical 8-scope Configuration Resolver with merge strategies and security override protection (ADR-019 Sections 4 & 5).

use crate::schema::{ConfigSchema, MergeStrategy};
use crate::secrets::SecretReferenceManager;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Configuration scope (ADR-019 Section 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigScope {
    EngineDefault,
    HostApplication,
    Extension,
    Source,
    SourceInstance,
    Account,
    Session,
    /// Separate Core-controlled runtime scope bounded by security policy.
    Runtime,
}

impl ConfigScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EngineDefault => "engine_default",
            Self::HostApplication => "host_application",
            Self::Extension => "extension",
            Self::Source => "source",
            Self::SourceInstance => "source_instance",
            Self::Account => "account",
            Self::Session => "session",
            Self::Runtime => "runtime",
        }
    }
}

/// Precedence chain from lowest to highest priority (ADR-019 Section 5).
pub const INHERITANCE_PRECEDENCE: &[ConfigScope] = &[
    ConfigScope::EngineDefault,
    ConfigScope::HostApplication,
    ConfigScope::Extension,
    ConfigScope::Source,
    ConfigScope::SourceInstance,
    ConfigScope::Account,
    ConfigScope::Session,
];

/// Security-critical keys that child scopes may never weaken or override.
const SECURITY_PROTECTED_KEYS: &[&str] = &[
    "tlsVerification",
    "permissions",
    "networkRestrictions",
];

/// Context identifying the scope IDs to resolve for a given request/extension.
#[derive(Debug, Clone, Default)]
pub struct ResolutionContext {
    pub namespace: String,
    pub engine_id: Option<String>,
    pub host_id: Option<String>,
    pub runtime_id: Option<String>,
    pub extension_id: Option<String>,
    pub source_id: Option<String>,
    pub source_instance_id: Option<String>,
    pub account_id: Option<String>,
    pub session_id: Option<String>,
}

impl ResolutionContext {
    pub fn scope_id(&self, scope: ConfigScope) -> &str {
        match scope {
            ConfigScope::EngineDefault => self.engine_id.as_deref().unwrap_or("default"),
            ConfigScope::HostApplication => self.host_id.as_deref().unwrap_or("default"),
            ConfigScope::Runtime => self.runtime_id.as_deref().unwrap_or("default"),
            ConfigScope::Extension => self.extension_id.as_deref().unwrap_or("default"),
            ConfigScope::Source => self.source_id.as_deref().unwrap_or("default"),
            ConfigScope::SourceInstance => self.source_instance_id.as_deref().unwrap_or("default"),
            ConfigScope::Account => self.account_id.as_deref().unwrap_or("default"),
            ConfigScope::Session => self.session_id.as_deref().unwrap_or("default"),
        }
    }
}

/// Resolves effective configuration across all 8 scopes using schema-defined merge strategies.
pub struct ConfigurationResolver;

impl ConfigurationResolver {
    /// Resolves effective configuration from `layers` ordered by scope.
    ///
    /// - Applies schema defaults as the base layer.
    /// - Walks `EngineDefault -> HostApplication -> Extension -> Source -> SourceInstance -> Account -> Session`.
    /// - Applies `Runtime` as a bounded Core-controlled layer.
    /// - Enforces `Immutable`, `OverrideOnly`, `DeepMerge`, `Append`, `SetUnion`, `Replace`.
    /// - Never resolves `secret://credential/...` to plaintext.
    pub fn resolve(
        layers: &HashMap<ConfigScope, Map<String, Value>>,
        schema: Option<&ConfigSchema>,
    ) -> Map<String, Value> {
        let mut effective = schema.map(|s| s.defaults()).unwrap_or_default();

        for &scope in INHERITANCE_PRECEDENCE {
            if let Some(layer) = layers.get(&scope) {
                Self::merge_layer(&mut effective, layer, scope, schema);
            }
        }

        // Runtime scope is Core-controlled; merge after defaults/host, respecting security locks.
        if let Some(runtime_layer) = layers.get(&ConfigScope::Runtime) {
            Self::merge_layer(&mut effective, runtime_layer, ConfigScope::Runtime, schema);
        }

        // Guarantee no plaintext secret resolution in effective view.
        let sanitized = SecretReferenceManager::sanitize_for_external_view(&Value::Object(effective));
        sanitized.as_object().cloned().unwrap_or_default()
    }

    fn merge_layer(
        target: &mut Map<String, Value>,
        layer: &Map<String, Value>,
        scope: ConfigScope,
        schema: Option<&ConfigSchema>,
    ) {
        let is_child_scope = !matches!(
            scope,
            ConfigScope::EngineDefault | ConfigScope::HostApplication | ConfigScope::Runtime
        );

        for (key, child_val) in layer {
            // Security override protection: child scopes cannot override security-protected keys.
            if is_child_scope && SECURITY_PROTECTED_KEYS.contains(&key.as_str()) {
                continue;
            }

            // Secrets cannot be inherited from non-Account scopes into Account or vice-versa unexpectedly;
            // and child scopes cannot override security_locked schema fields.
            let policy = schema.map(|s| s.field_policy(key)).unwrap_or_default();
            if is_child_scope && policy.security_locked && target.contains_key(key) {
                continue;
            }

            let Some(parent_val) = target.get(key).cloned() else {
                if policy.merge_strategy == MergeStrategy::OverrideOnly && is_child_scope {
                    // OverrideOnly requires key to exist in parent.
                    continue;
                }
                target.insert(key.clone(), child_val.clone());
                continue;
            };

            let merged = Self::apply_strategy(policy.merge_strategy, parent_val, child_val.clone());
            target.insert(key.clone(), merged);
        }
    }

    /// Applies a single `MergeStrategy` to combine `parent` and `child` values.
    pub fn apply_strategy(strategy: MergeStrategy, parent: Value, child: Value) -> Value {
        match strategy {
            MergeStrategy::Replace => child,
            MergeStrategy::Immutable => parent,
            MergeStrategy::OverrideOnly => {
                if let (Value::Object(mut p_map), Value::Object(c_map)) = (parent.clone(), child.clone()) {
                    for (k, v) in c_map {
                        if p_map.contains_key(&k) {
                            p_map.insert(k, v);
                        }
                    }
                    Value::Object(p_map)
                } else {
                    child
                }
            }
            MergeStrategy::DeepMerge => Self::deep_merge(parent, child),
            MergeStrategy::Append => {
                if let (Value::Array(mut p_arr), Value::Array(c_arr)) = (parent, child.clone()) {
                    p_arr.extend(c_arr);
                    Value::Array(p_arr)
                } else {
                    child
                }
            }
            MergeStrategy::SetUnion => {
                if let (Value::Array(mut p_arr), Value::Array(c_arr)) = (parent, child.clone()) {
                    for item in c_arr {
                        if !p_arr.contains(&item) {
                            p_arr.push(item);
                        }
                    }
                    Value::Array(p_arr)
                } else {
                    child
                }
            }
        }
    }

    fn deep_merge(parent: Value, child: Value) -> Value {
        match (parent, child) {
            (Value::Object(mut p_map), Value::Object(c_map)) => {
                for (k, v) in c_map {
                    if let Some(p_existing) = p_map.remove(&k) {
                        p_map.insert(k, Self::deep_merge(p_existing, v));
                    } else {
                        p_map.insert(k, v);
                    }
                }
                Value::Object(p_map)
            }
            (_, c) => c,
        }
    }
}

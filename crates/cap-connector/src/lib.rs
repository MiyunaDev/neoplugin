//! Capability Providers for Service Connectors (`auth.secureKeyring`, `auth.session`,
//! and `host.configuration`) with per-plugin and per-source-instance isolation.

pub mod config;
pub use config::*;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use uee_broker::CapabilityProvider;
use uee_core::UeeError;
use uee_permissions::PermissionGrant;

/// Supported authentication mechanisms across extension runtimes (ADR-006 §11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthenticationMethod {
    None,
    UsernamePassword,
    Cookie,
    Token,
    Oauth2,
    Custom,
}

/// Non-secret authentication status exposed to extensions and host applications (ADR-006 §11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticationState {
    pub authenticated: bool,
    pub method: AuthenticationMethod,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl Default for AuthenticationState {
    fn default() -> Self {
        Self {
            authenticated: false,
            method: AuthenticationMethod::None,
            account_id: None,
            expires_at: None,
        }
    }
}

fn auth_credential_key(source_instance_id: &str) -> String {
    format!("__auth__:{source_instance_id}")
}

#[derive(Default)]
pub struct SecureKeyringProvider {
    secrets: RwLock<HashMap<(String, String), String>>,
    auth_states: RwLock<HashMap<(String, String), AuthenticationState>>,
}

impl SecureKeyringProvider {
    pub fn new() -> Self {
        Self::default()
    }

    /// Host-only helper to resolve a secret for outbound request injection (never exposed to plugins).
    pub fn resolve_secret_for_host(&self, plugin_id: &str, credential_id: &str) -> Option<String> {
        self.secrets
            .read()
            .expect("keyring lock poisoned")
            .get(&(plugin_id.to_string(), credential_id.to_string()))
            .cloned()
    }

    /// Records authentication state for `(plugin_id, source_instance_id)` and optionally stores
    /// serialized credentials in the isolated keyring without exposing plaintext secrets.
    pub fn authenticate_instance(
        &self,
        plugin_id: &str,
        source_instance_id: &str,
        state: AuthenticationState,
        secret_payload: Option<&str>,
    ) {
        if let Some(secret) = secret_payload {
            self.secrets.write().expect("keyring lock poisoned").insert(
                (plugin_id.to_string(), auth_credential_key(source_instance_id)),
                secret.to_string(),
            );
        }
        self.auth_states
            .write()
            .expect("auth state lock poisoned")
            .insert((plugin_id.to_string(), source_instance_id.to_string()), state);
    }

    /// Returns the current `AuthenticationState` for `(plugin_id, source_instance_id)`.
    pub fn get_auth_state(&self, plugin_id: &str, source_instance_id: &str) -> AuthenticationState {
        self.auth_states
            .read()
            .expect("auth state lock poisoned")
            .get(&(plugin_id.to_string(), source_instance_id.to_string()))
            .cloned()
            .unwrap_or_default()
    }

    /// Clears authentication state and any stored credential for `(plugin_id, source_instance_id)`.
    pub fn logout_instance(&self, plugin_id: &str, source_instance_id: &str) {
        self.auth_states
            .write()
            .expect("auth state lock poisoned")
            .remove(&(plugin_id.to_string(), source_instance_id.to_string()));
        self.secrets
            .write()
            .expect("keyring lock poisoned")
            .remove(&(plugin_id.to_string(), auth_credential_key(source_instance_id)));
    }

    /// Host-only helper to resolve stored auth credentials for `(plugin_id, source_instance_id)`.
    pub fn resolve_instance_auth_secret(
        &self,
        plugin_id: &str,
        source_instance_id: &str,
    ) -> Option<String> {
        self.resolve_secret_for_host(plugin_id, &auth_credential_key(source_instance_id))
    }
}

#[async_trait]
impl CapabilityProvider for SecureKeyringProvider {
    fn capability_id(&self) -> &str {
        "auth.secureKeyring"
    }

    fn supported_operations(&self) -> Vec<String> {
        vec![
            "storeSecret".into(),
            "hasSecret".into(),
            "deleteSecret".into(),
        ]
    }

    async fn invoke(
        &self,
        plugin_id: &str,
        operation: &str,
        args: Value,
        _grant: &PermissionGrant,
    ) -> Result<Value, UeeError> {
        let cred_id = args
            .get("credentialId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| UeeError::Validation("Missing 'credentialId'".into()))?;

        match operation {
            "storeSecret" => {
                let secret = args
                    .get("secret")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing 'secret'".into()))?;
                self.secrets
                    .write()
                    .expect("keyring lock poisoned")
                    .insert((plugin_id.to_string(), cred_id.to_string()), secret.to_string());
                Ok(json!({ "stored": true, "credentialId": cred_id }))
            }
            "hasSecret" => {
                let has = self
                    .secrets
                    .read()
                    .expect("keyring lock poisoned")
                    .contains_key(&(plugin_id.to_string(), cred_id.to_string()));
                Ok(json!({ "hasSecret": has, "credentialId": cred_id }))
            }
            "deleteSecret" => {
                let removed = self
                    .secrets
                    .write()
                    .expect("keyring lock poisoned")
                    .remove(&(plugin_id.to_string(), cred_id.to_string()))
                    .is_some();
                Ok(json!({ "deleted": removed, "credentialId": cred_id }))
            }
            other => Err(UeeError::Validation(format!(
                "Unsupported auth.secureKeyring operation: '{other}'"
            ))),
        }
    }
}

/// Standard Authentication Capability Provider (`auth.session`) per ADR-006 §11.
pub struct AuthCapabilityProvider {
    keyring: Arc<SecureKeyringProvider>,
}

impl AuthCapabilityProvider {
    /// Creates an `AuthCapabilityProvider` backed by the shared `SecureKeyringProvider`.
    pub fn new(keyring: Arc<SecureKeyringProvider>) -> Self {
        Self { keyring }
    }
}

#[async_trait]
impl CapabilityProvider for AuthCapabilityProvider {
    fn capability_id(&self) -> &str {
        "auth.session"
    }

    fn supported_operations(&self) -> Vec<String> {
        vec![
            "getAuthenticationState".into(),
            "authenticate".into(),
            "logout".into(),
        ]
    }

    async fn invoke(
        &self,
        plugin_id: &str,
        operation: &str,
        args: Value,
        _grant: &PermissionGrant,
    ) -> Result<Value, UeeError> {
        let instance_id = args
            .get("sourceInstanceId")
            .and_then(|v| v.as_str())
            .unwrap_or("default");

        match operation {
            "getAuthenticationState" => {
                let state = self.keyring.get_auth_state(plugin_id, instance_id);
                serde_json::to_value(state)
                    .map_err(|e| UeeError::Internal(format!("Auth state serialization error: {e}")))
            }
            "authenticate" => {
                let method: AuthenticationMethod = args
                    .get("method")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|e| UeeError::Validation(format!("Invalid 'method': {e}")))?
                    .unwrap_or(AuthenticationMethod::Token);

                if method == AuthenticationMethod::None {
                    return Err(UeeError::Validation(
                        "Cannot authenticate with method 'none'".into(),
                    ));
                }

                let credentials = args
                    .get("credentials")
                    .ok_or_else(|| UeeError::Validation("Missing 'credentials'".into()))?;
                let secret_json = serde_json::to_string(credentials).map_err(|e| {
                    UeeError::Internal(format!("Credential serialization error: {e}"))
                })?;

                let account_id = args
                    .get("accountId")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let expires_at = args
                    .get("expiresAt")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);

                let state = AuthenticationState {
                    authenticated: true,
                    method,
                    account_id,
                    expires_at,
                };
                self.keyring.authenticate_instance(
                    plugin_id,
                    instance_id,
                    state.clone(),
                    Some(&secret_json),
                );
                serde_json::to_value(state)
                    .map_err(|e| UeeError::Internal(format!("Auth state serialization error: {e}")))
            }
            "logout" => {
                self.keyring.logout_instance(plugin_id, instance_id);
                let state = self.keyring.get_auth_state(plugin_id, instance_id);
                serde_json::to_value(state)
                    .map_err(|e| UeeError::Internal(format!("Auth state serialization error: {e}")))
            }
            other => Err(UeeError::Validation(format!(
                "Unsupported auth.session operation: '{other}'"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use uee_permissions::{PermissionConstraints, PermissionStatus};

    fn dummy_grant(capability: &str) -> PermissionGrant {
        PermissionGrant {
            plugin_id: "com.example.src".into(),
            capability: capability.into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints::default(),
        }
    }

    fn block_on_ready<F: std::future::Future>(fut: F) -> F::Output {
        use std::pin::Pin;
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        const VTABLE: RawWakerVTable = RawWakerVTable::new(
            |p| RawWaker::new(p, &VTABLE),
            |_| {},
            |_| {},
            |_| {},
        );
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut pinned = Box::pin(fut);
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(out) => out,
            Poll::Pending => panic!("future was not immediately ready"),
        }
    }

    #[test]
    fn configuration_provider_redacts_passwords_and_merges_defaults() {
        let called = Arc::new(AtomicBool::new(false));
        let called_clone = Arc::clone(&called);

        let provider = ConfigurationProvider::new().with_on_change(Arc::new(
            move |_plugin_id, _instance_id, redacted| {
                called_clone.store(true, Ordering::SeqCst);
                assert_eq!(redacted.get("apiPassword"), Some(&json!("[REDACTED]")));
                assert_eq!(redacted.get("mirror"), Some(&json!("eu")));
            },
        ));

        provider.register_schema(
            "com.example.src",
            vec![
                ConfigurationField {
                    id: "mirror".into(),
                    label: "Mirror".into(),
                    field_type: ConfigurationFieldType::Select,
                    default_value: Some(json!("us")),
                    options: Some(vec![
                        ConfigurationOption {
                            label: "US".into(),
                            value: "us".into(),
                        },
                        ConfigurationOption {
                            label: "EU".into(),
                            value: "eu".into(),
                        },
                    ]),
                },
                ConfigurationField {
                    id: "apiPassword".into(),
                    label: "API Password".into(),
                    field_type: ConfigurationFieldType::Password,
                    default_value: None,
                    options: None,
                },
            ],
        );

        let initial = provider.get_configuration("com.example.src", "inst-1");
        assert_eq!(initial.get("mirror"), Some(&json!("us")));

        provider
            .update_configuration(
                "com.example.src",
                "inst-1",
                HashMap::from([
                    ("mirror".into(), json!("eu")),
                    ("apiPassword".into(), json!("hunter2")),
                ]),
            )
            .unwrap();

        assert!(called.load(Ordering::SeqCst));
        let redacted = provider.get_redacted_configuration("com.example.src", "inst-1");
        assert_eq!(redacted.get("apiPassword"), Some(&json!("[REDACTED]")));
        assert_eq!(redacted.get("mirror"), Some(&json!("eu")));

        // Raw config still retains actual value for host execution, isolated from inst-2.
        let raw = provider.get_configuration("com.example.src", "inst-1");
        assert_eq!(raw.get("apiPassword"), Some(&json!("hunter2")));
        let inst2 = provider.get_configuration("com.example.src", "inst-2");
        assert_eq!(inst2.get("mirror"), Some(&json!("us")));
        assert!(!inst2.contains_key("apiPassword"));
    }

    #[test]
    fn configuration_capability_invoke_roundtrip() {
        let provider = ConfigurationProvider::new();
        let grant = dummy_grant("host.configuration");

        let res = block_on_ready(provider.invoke(
            "com.example.src",
            "updateConfiguration",
            json!({
                "sourceInstanceId": "profile-a",
                "values": { "timeoutMs": 5000 }
            }),
            &grant,
        ))
        .unwrap();
        assert_eq!(res["updated"], json!(true));

        let cfg = block_on_ready(provider.invoke(
            "com.example.src",
            "getConfiguration",
            json!({ "sourceInstanceId": "profile-a" }),
            &grant,
        ))
        .unwrap();
        assert_eq!(cfg["timeoutMs"], json!(5000));
    }

    #[test]
    fn auth_capability_isolates_instances_and_hides_secrets() {
        let keyring = Arc::new(SecureKeyringProvider::new());
        let auth = AuthCapabilityProvider::new(Arc::clone(&keyring));
        let grant = dummy_grant("auth.session");

        let initial: AuthenticationState = serde_json::from_value(
            block_on_ready(auth.invoke(
                "com.example.src",
                "getAuthenticationState",
                json!({ "sourceInstanceId": "acct-1" }),
                &grant,
            ))
            .unwrap(),
        )
        .unwrap();
        assert!(!initial.authenticated);
        assert_eq!(initial.method, AuthenticationMethod::None);

        let authed_val = block_on_ready(auth.invoke(
            "com.example.src",
            "authenticate",
            json!({
                "sourceInstanceId": "acct-1",
                "method": "username_password",
                "accountId": "alice",
                "credentials": { "username": "alice", "password": "s3cr3t-value" }
            }),
            &grant,
        ))
        .unwrap();

        let authed_json = serde_json::to_string(&authed_val).unwrap();
        assert!(!authed_json.contains("s3cr3t-value"));

        let authed: AuthenticationState = serde_json::from_value(authed_val).unwrap();
        assert!(authed.authenticated);
        assert_eq!(authed.method, AuthenticationMethod::UsernamePassword);
        assert_eq!(authed.account_id.as_deref(), Some("alice"));

        // Different instance remains unauthenticated.
        let other = keyring.get_auth_state("com.example.src", "acct-2");
        assert!(!other.authenticated);

        // Host can resolve stored secret, but logout removes both state and secret.
        assert!(keyring
            .resolve_instance_auth_secret("com.example.src", "acct-1")
            .is_some());

        block_on_ready(auth.invoke(
            "com.example.src",
            "logout",
            json!({ "sourceInstanceId": "acct-1" }),
            &grant,
        ))
        .unwrap();

        assert!(!keyring.get_auth_state("com.example.src", "acct-1").authenticated);
        assert!(keyring
            .resolve_instance_auth_secret("com.example.src", "acct-1")
            .is_none());
    }
}

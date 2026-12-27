//! JSON-RPC 2.0 Capability Broker, Provider Registry, and ADR-018 Event & Inter-Extension System.

pub mod bridge;
pub mod bus;
pub mod dispatcher;
pub mod events;
pub mod inter_extension;
pub mod journal;
pub mod policy;
pub mod subscription;

pub use bridge::{HostEventBridge, InMemoryHostEventBridge};
pub use bus::{EventBusMetrics, InternalEventBus};
pub use dispatcher::{DispatchOutcome, EventDispatcher};
pub use events::{
    validate_event_type, DeliveryMode, EventDelivery, EventSource, EventTarget, UeeEvent,
};
pub use inter_extension::{
    ExtensionServiceDescriptor, IncomingExtensionMessage, InterExtensionBroker, MessageOptions,
    ServiceRegistry, PERM_MESSAGING_BROADCAST, PERM_MESSAGING_RECEIVE, PERM_MESSAGING_REQUEST,
    PERM_MESSAGING_SEND,
};
pub use journal::{
    InMemoryEventJournal, JournalEntry, PersistentEventJournal, JOURNAL_SQLITE_SCHEMA,
};
pub use policy::{
    EventPolicyConfig, EventPolicyManager, EventPublisherKind, RESERVED_EVENT_NAMESPACES,
};
pub use subscription::{
    EventFilter, EventSubscription, EventSubscriptionManager, SubscriptionOwner, SubscriptionScope,
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;
use uee_core::{BrokerErrorCode, UeeError};
use uee_network::{NetworkClientManager, NetworkFetchRequest};
use uee_permissions::{PermissionGrant, PermissionStore};
use uee_storage::UeeStorage;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    String(String),
    Number(i64),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: RequestId,
    pub method: String,
    #[serde(default)]
    pub params: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: Option<RequestId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    pub fn success(id: RequestId, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id: Some(id),
            result: Some(result),
            error: None,
        }
    }

    pub fn error(id: Option<RequestId>, code: BrokerErrorCode, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            result: None,
            error: Some(JsonRpcError {
                code: code.as_i32(),
                message: message.into(),
                data: None,
            }),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct BrokerInvokeParams {
    pub capability: String,
    pub operation: Option<String>,
    pub action: Option<String>,
    #[serde(default)]
    pub args: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitySummary {
    pub name: String,
    pub available: bool,
    pub supported_actions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerEvent {
    pub topic: String,
    pub publisher_plugin_id: String,
    pub payload: Value,
}

#[async_trait]
pub trait CapabilityProvider: Send + Sync {
    fn capability_id(&self) -> &str;
    fn supported_operations(&self) -> Vec<String>;
    async fn invoke(
        &self,
        plugin_id: &str,
        operation: &str,
        args: Value,
        grant: &PermissionGrant,
    ) -> Result<Value, UeeError>;
}

pub struct CapabilityBroker {
    permissions: Arc<PermissionStore>,
    providers: RwLock<HashMap<String, Arc<dyn CapabilityProvider>>>,
    event_tx: broadcast::Sender<BrokerEvent>,
    subscriptions: RwLock<HashMap<String, (String, String)>>,
}

impl CapabilityBroker {
    pub fn new(permissions: Arc<PermissionStore>) -> Self {
        let (event_tx, _) = broadcast::channel(256);
        Self {
            permissions,
            providers: RwLock::new(HashMap::new()),
            event_tx,
            subscriptions: RwLock::new(HashMap::new()),
        }
    }

    pub fn with_core_providers(
        permissions: Arc<PermissionStore>,
        storage: Arc<UeeStorage>,
        network: Arc<NetworkClientManager>,
    ) -> Self {
        let broker = Self::new(permissions);
        broker.register_provider(Arc::new(StorageCapabilityProvider { storage }));
        broker.register_provider(Arc::new(NetworkCapabilityProvider { network }));
        broker
    }

    pub fn register_provider(&self, provider: Arc<dyn CapabilityProvider>) {
        let mut guard = self.providers.write().expect("providers lock poisoned");
        guard.insert(provider.capability_id().to_string(), provider);
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<BrokerEvent> {
        self.event_tx.subscribe()
    }

    pub fn list_capabilities(&self) -> Vec<CapabilitySummary> {
        let guard = self.providers.read().expect("providers lock poisoned");
        guard
            .values()
            .map(|p| CapabilitySummary {
                name: p.capability_id().to_string(),
                available: true,
                supported_actions: p.supported_operations(),
            })
            .collect()
    }

    pub async fn invoke_capability(
        &self,
        plugin_id: &str,
        capability: &str,
        operation: &str,
        args: Value,
    ) -> Result<Value, UeeError> {
        let grant = self
            .permissions
            .check(plugin_id, capability, Some(operation))?;

        let provider = {
            let guard = self.providers.read().expect("providers lock poisoned");
            guard.get(capability).cloned()
        }
        .ok_or_else(|| {
            UeeError::CapabilityUnsupported(format!(
                "Capability '{capability}' is not registered on this host"
            ))
        })?;

        provider.invoke(plugin_id, operation, args, &grant).await
    }

    pub async fn handle_rpc(&self, plugin_id: &str, req: JsonRpcRequest) -> JsonRpcResponse {
        if req.jsonrpc != "2.0" {
            return JsonRpcResponse::error(
                Some(req.id),
                BrokerErrorCode::InvalidRequest,
                "jsonrpc must be '2.0'",
            );
        }

        match req.method.as_str() {
            "broker.getCapabilities" => {
                let caps = self.list_capabilities();
                JsonRpcResponse::success(req.id, json!({ "capabilities": caps }))
            }
            "broker.invoke" => {
                let Some(raw_params) = req.params else {
                    return JsonRpcResponse::error(
                        Some(req.id),
                        BrokerErrorCode::InvalidParams,
                        "Missing params for broker.invoke",
                    );
                };
                let parsed: BrokerInvokeParams = match serde_json::from_value(raw_params) {
                    Ok(p) => p,
                    Err(e) => {
                        return JsonRpcResponse::error(
                            Some(req.id),
                            BrokerErrorCode::InvalidParams,
                            format!("Invalid broker.invoke params: {e}"),
                        );
                    }
                };
                let Some(op) = parsed.operation.or(parsed.action) else {
                    return JsonRpcResponse::error(
                        Some(req.id),
                        BrokerErrorCode::InvalidParams,
                        "Missing 'operation' or 'action' in broker.invoke params",
                    );
                };

                match self
                    .invoke_capability(plugin_id, &parsed.capability, &op, parsed.args)
                    .await
                {
                    Ok(result) => JsonRpcResponse::success(req.id, result),
                    Err(err) => {
                        JsonRpcResponse::error(Some(req.id), err.to_broker_code(), err.to_string())
                    }
                }
            }
            "broker.subscribe" => {
                let topic = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("topic"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let Some(topic) = topic else {
                    return JsonRpcResponse::error(
                        Some(req.id),
                        BrokerErrorCode::InvalidParams,
                        "Missing 'topic' for broker.subscribe",
                    );
                };
                let sub_id = Uuid::new_v4().to_string();
                self.subscriptions
                    .write()
                    .expect("subscriptions lock poisoned")
                    .insert(sub_id.clone(), (plugin_id.to_string(), topic));
                JsonRpcResponse::success(req.id, json!({ "subscriptionId": sub_id }))
            }
            "broker.unsubscribe" => {
                let sub_id = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("subscriptionId"))
                    .and_then(|v| v.as_str());
                let Some(sub_id) = sub_id else {
                    return JsonRpcResponse::error(
                        Some(req.id),
                        BrokerErrorCode::InvalidParams,
                        "Missing 'subscriptionId' for broker.unsubscribe",
                    );
                };
                let removed = self
                    .subscriptions
                    .write()
                    .expect("subscriptions lock poisoned")
                    .remove(sub_id)
                    .is_some();
                JsonRpcResponse::success(req.id, json!({ "unsubscribed": removed }))
            }
            "broker.publish" => {
                let topic = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("topic"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let payload = req
                    .params
                    .as_ref()
                    .and_then(|p| p.get("payload"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let Some(topic) = topic else {
                    return JsonRpcResponse::error(
                        Some(req.id),
                        BrokerErrorCode::InvalidParams,
                        "Missing 'topic' for broker.publish",
                    );
                };
                let _ = self.event_tx.send(BrokerEvent {
                    topic,
                    publisher_plugin_id: plugin_id.to_string(),
                    payload,
                });
                JsonRpcResponse::success(req.id, json!({ "published": true }))
            }
            other => JsonRpcResponse::error(
                Some(req.id),
                BrokerErrorCode::MethodNotFound,
                format!("Unknown broker method: '{other}'"),
            ),
        }
    }
}

struct StorageCapabilityProvider {
    storage: Arc<UeeStorage>,
}

#[async_trait]
impl CapabilityProvider for StorageCapabilityProvider {
    fn capability_id(&self) -> &str {
        "storage.local"
    }

    fn supported_operations(&self) -> Vec<String> {
        vec![
            "getItem".into(),
            "setItem".into(),
            "removeItem".into(),
            "getUsage".into(),
        ]
    }

    async fn invoke(
        &self,
        plugin_id: &str,
        operation: &str,
        args: Value,
        grant: &PermissionGrant,
    ) -> Result<Value, UeeError> {
        let quota = grant.constraints.quota_bytes.unwrap_or(10 * 1024 * 1024);
        match operation {
            "getItem" => {
                let key = args
                    .get("key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing 'key'".into()))?;
                let val = self.storage.kv_get(plugin_id, key).await?;
                Ok(json!({ "value": val }))
            }
            "setItem" => {
                let key = args
                    .get("key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing 'key'".into()))?;
                let val = args.get("value").cloned().unwrap_or(Value::Null);
                self.storage.kv_set(plugin_id, key, &val, quota).await?;
                Ok(json!({ "ok": true }))
            }
            "removeItem" => {
                let key = args
                    .get("key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing 'key'".into()))?;
                self.storage.kv_remove(plugin_id, key).await?;
                Ok(json!({ "ok": true }))
            }
            "getUsage" => {
                let usage = self.storage.kv_usage(plugin_id, quota).await?;
                serde_json::to_value(usage).map_err(|e| UeeError::Internal(e.to_string()))
            }
            other => Err(UeeError::Validation(format!(
                "Unsupported storage.local operation: '{other}'"
            ))),
        }
    }
}

struct NetworkCapabilityProvider {
    network: Arc<NetworkClientManager>,
}

#[async_trait]
impl CapabilityProvider for NetworkCapabilityProvider {
    fn capability_id(&self) -> &str {
        "network.fetch"
    }

    fn supported_operations(&self) -> Vec<String> {
        vec!["fetch".into()]
    }

    async fn invoke(
        &self,
        plugin_id: &str,
        operation: &str,
        args: Value,
        grant: &PermissionGrant,
    ) -> Result<Value, UeeError> {
        if operation != "fetch" {
            return Err(UeeError::Validation(format!(
                "Unsupported network.fetch operation: '{operation}'"
            )));
        }
        let req: NetworkFetchRequest = serde_json::from_value(args)
            .map_err(|e| UeeError::Validation(format!("Invalid network.fetch args: {e}")))?;
        let allowed_domains = grant
            .constraints
            .allowed_domains
            .clone()
            .unwrap_or_default();
        let resp = self
            .network
            .fetch(
                plugin_id,
                req,
                &allowed_domains,
                grant.constraints.allow_local_network,
            )
            .await?;
        serde_json::to_value(resp).map_err(|e| UeeError::Internal(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use uee_permissions::{PermissionConstraints, PermissionStatus};

    #[tokio::test]
    async fn dispatches_storage_and_denies_ungranted_capabilities() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let permissions = Arc::new(PermissionStore::new());
        permissions.grant(PermissionGrant {
            plugin_id: "org.miyunadev.worker".into(),
            capability: "storage.local".into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints::default(),
        });
        let broker = CapabilityBroker::with_core_providers(
            permissions,
            storage,
            Arc::new(NetworkClientManager::new()),
        );

        let set_resp = broker
            .handle_rpc(
                "org.miyunadev.worker",
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: RequestId::String("1".into()),
                    method: "broker.invoke".into(),
                    params: Some(json!({
                        "capability": "storage.local",
                        "operation": "setItem",
                        "args": { "key": "greeting", "value": "hello" }
                    })),
                },
            )
            .await;
        assert!(set_resp.error.is_none());

        let denied_resp = broker
            .handle_rpc(
                "org.miyunadev.worker",
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: RequestId::String("2".into()),
                    method: "broker.invoke".into(),
                    params: Some(json!({
                        "capability": "network.fetch",
                        "operation": "fetch",
                        "args": { "url": "https://example.com" }
                    })),
                },
            )
            .await;
        assert_eq!(
            denied_resp.error.unwrap().code,
            BrokerErrorCode::PermissionDenied.as_i32()
        );
    }
}

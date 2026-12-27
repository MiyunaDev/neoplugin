//! Inter-Extension Message Broker and Service Registry (ADR-018 Sections 13 & 14).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use uee_core::UeeError;
use uee_permissions::PermissionStore;
use uuid::Uuid;

/// Capability names for inter-extension messaging (ADR-018 Section 13.4).
pub const PERM_MESSAGING_SEND: &str = "extension.messaging.send";
pub const PERM_MESSAGING_RECEIVE: &str = "extension.messaging.receive";
pub const PERM_MESSAGING_REQUEST: &str = "extension.messaging.request";
pub const PERM_MESSAGING_BROADCAST: &str = "extension.messaging.broadcast";

/// Service metadata registered by an extension for discovery (ADR-018 Section 14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionServiceDescriptor {
    pub service_id: String,
    pub extension_id: String,
    pub service_version: String,
    pub capabilities: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Registry for extension-provided services; discovery never bypasses messaging authorization.
#[derive(Debug, Default)]
pub struct ServiceRegistry {
    services: RwLock<HashMap<String, ExtensionServiceDescriptor>>,
}

impl ServiceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, descriptor: ExtensionServiceDescriptor) -> Result<(), UeeError> {
        if descriptor.service_id.is_empty() || descriptor.extension_id.is_empty() {
            return Err(UeeError::Validation(
                "service_id and extension_id must not be empty".into(),
            ));
        }
        self.services
            .write()
            .expect("service registry lock poisoned")
            .insert(descriptor.service_id.clone(), descriptor);
        Ok(())
    }

    pub fn unregister_extension(&self, extension_id: &str) -> usize {
        let mut guard = self.services.write().expect("service registry lock poisoned");
        let before = guard.len();
        guard.retain(|_, s| s.extension_id != extension_id);
        before - guard.len()
    }

    pub fn discover(&self, capability: Option<&str>) -> Vec<ExtensionServiceDescriptor> {
        let guard = self.services.read().expect("service registry lock poisoned");
        guard
            .values()
            .filter(|s| {
                capability
                    .map(|cap| s.capabilities.iter().any(|c| c == cap))
                    .unwrap_or(true)
            })
            .cloned()
            .collect()
    }

    pub fn get_service(&self, service_id: &str) -> Option<ExtensionServiceDescriptor> {
        self.services
            .read()
            .expect("service registry lock poisoned")
            .get(service_id)
            .cloned()
    }
}

/// Options controlling request-response messaging.
#[derive(Debug, Clone)]
pub struct MessageOptions {
    pub timeout_ms: u64,
    pub max_response_bytes: usize,
}

impl Default for MessageOptions {
    fn default() -> Self {
        Self {
            timeout_ms: 5_000,
            max_response_bytes: 1024 * 1024,
        }
    }
}

/// Message delivered to a target extension's mailbox.
#[derive(Debug)]
pub struct IncomingExtensionMessage {
    pub message_id: String,
    pub correlation_id: Option<String>,
    pub from_extension_id: String,
    pub target_extension_id: String,
    pub message_type: String,
    pub payload: Value,
    pub reply_tx: Option<oneshot::Sender<Result<Value, UeeError>>>,
}

/// Broker mediating permission-checked fire-and-forget, request-response, and broadcast messaging.
pub struct InterExtensionBroker {
    permissions: Arc<PermissionStore>,
    registry: Arc<ServiceRegistry>,
    mailboxes: RwLock<HashMap<String, mpsc::Sender<IncomingExtensionMessage>>>,
}

impl InterExtensionBroker {
    pub fn new(permissions: Arc<PermissionStore>, registry: Arc<ServiceRegistry>) -> Self {
        Self {
            permissions,
            registry,
            mailboxes: RwLock::new(HashMap::new()),
        }
    }

    pub fn registry(&self) -> &Arc<ServiceRegistry> {
        &self.registry
    }

    /// Registers a bounded mailbox for an active extension.
    pub fn register_mailbox(
        &self,
        extension_id: impl Into<String>,
        capacity: usize,
    ) -> mpsc::Receiver<IncomingExtensionMessage> {
        let (tx, rx) = mpsc::channel(capacity.max(1));
        self.mailboxes
            .write()
            .expect("mailboxes lock poisoned")
            .insert(extension_id.into(), tx);
        rx
    }

    /// Removes an extension's mailbox and unregisters its services on unload.
    pub fn unregister_extension(&self, extension_id: &str) {
        self.mailboxes
            .write()
            .expect("mailboxes lock poisoned")
            .remove(extension_id);
        self.registry.unregister_extension(extension_id);
    }

    fn check_send_permission(
        &self,
        from_ext: &str,
        target_ext: &str,
        sender_cap: &str,
    ) -> Result<(), UeeError> {
        self.permissions
            .check(from_ext, sender_cap, Some(target_ext))?;
        self.permissions
            .check(target_ext, PERM_MESSAGING_RECEIVE, None)?;
        Ok(())
    }

    fn get_mailbox(&self, target_ext: &str) -> Result<mpsc::Sender<IncomingExtensionMessage>, UeeError> {
        self.mailboxes
            .read()
            .expect("mailboxes lock poisoned")
            .get(target_ext)
            .cloned()
            .ok_or_else(|| UeeError::NotFound(format!("Target extension '{target_ext}' is unavailable")))
    }

    /// Sends a fire-and-forget message after verifying `send` and `receive` permissions.
    pub async fn send(
        &self,
        from_ext: &str,
        target_ext: &str,
        message_type: impl Into<String>,
        payload: Value,
    ) -> Result<String, UeeError> {
        self.check_send_permission(from_ext, target_ext, PERM_MESSAGING_SEND)?;
        let mailbox = self.get_mailbox(target_ext)?;
        let message_id = Uuid::new_v4().to_string();

        mailbox
            .try_send(IncomingExtensionMessage {
                message_id: message_id.clone(),
                correlation_id: None,
                from_extension_id: from_ext.to_string(),
                target_extension_id: target_ext.to_string(),
                message_type: message_type.into(),
                payload,
                reply_tx: None,
            })
            .map_err(|e| match e {
                mpsc::error::TrySendError::Full(_) => {
                    UeeError::QuotaExceeded(format!("Target extension '{target_ext}' mailbox full"))
                }
                mpsc::error::TrySendError::Closed(_) => {
                    UeeError::NotFound(format!("Target extension '{target_ext}' is unavailable"))
                }
            })?;

        Ok(message_id)
    }

    /// Sends a request and awaits a response with timeout, correlation ID, and response size limit.
    pub async fn request(
        &self,
        from_ext: &str,
        target_ext: &str,
        message_type: impl Into<String>,
        payload: Value,
        options: MessageOptions,
    ) -> Result<Value, UeeError> {
        self.check_send_permission(from_ext, target_ext, PERM_MESSAGING_REQUEST)?;
        let mailbox = self.get_mailbox(target_ext)?;
        let message_id = Uuid::new_v4().to_string();
        let correlation_id = Uuid::new_v4().to_string();
        let (reply_tx, reply_rx) = oneshot::channel();

        mailbox
            .try_send(IncomingExtensionMessage {
                message_id,
                correlation_id: Some(correlation_id),
                from_extension_id: from_ext.to_string(),
                target_extension_id: target_ext.to_string(),
                message_type: message_type.into(),
                payload,
                reply_tx: Some(reply_tx),
            })
            .map_err(|e| match e {
                mpsc::error::TrySendError::Full(_) => {
                    UeeError::QuotaExceeded(format!("Target extension '{target_ext}' mailbox full"))
                }
                mpsc::error::TrySendError::Closed(_) => {
                    UeeError::NotFound(format!("Target extension '{target_ext}' is unavailable"))
                }
            })?;

        let response = tokio::time::timeout(Duration::from_millis(options.timeout_ms), reply_rx)
            .await
            .map_err(|_| {
                UeeError::Timeout(format!(
                    "Inter-extension request to '{target_ext}' timed out after {}ms",
                    options.timeout_ms
                ))
            })?
            .map_err(|_| {
                UeeError::Internal(format!(
                    "Target extension '{target_ext}' dropped response channel"
                ))
            })??;

        let resp_size = serde_json::to_vec(&response)
            .map(|v| v.len())
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        if resp_size > options.max_response_bytes {
            return Err(UeeError::QuotaExceeded(format!(
                "Response size {resp_size} bytes exceeds limit of {} bytes",
                options.max_response_bytes
            )));
        }

        Ok(response)
    }

    /// Broadcasts a message to an explicit target group after verifying `extension.messaging.broadcast`.
    pub async fn broadcast(
        &self,
        from_ext: &str,
        target_extensions: &[String],
        message_type: impl Into<String>,
        payload: Value,
    ) -> Result<Vec<(String, Result<String, UeeError>)>, UeeError> {
        self.permissions
            .check(from_ext, PERM_MESSAGING_BROADCAST, None)?;
        let msg_type = message_type.into();
        let mut results = Vec::with_capacity(target_extensions.len());
        for target in target_extensions {
            if self
                .permissions
                .check(target, PERM_MESSAGING_RECEIVE, None)
                .is_err()
            {
                results.push((
                    target.clone(),
                    Err(UeeError::PermissionDenied(format!(
                        "Target '{target}' lacks {PERM_MESSAGING_RECEIVE}"
                    ))),
                ));
                continue;
            }
            let res = match self.get_mailbox(target) {
                Ok(mailbox) => {
                    let msg_id = Uuid::new_v4().to_string();
                    mailbox
                        .try_send(IncomingExtensionMessage {
                            message_id: msg_id.clone(),
                            correlation_id: None,
                            from_extension_id: from_ext.to_string(),
                            target_extension_id: target.clone(),
                            message_type: msg_type.clone(),
                            payload: payload.clone(),
                            reply_tx: None,
                        })
                        .map(|_| msg_id)
                        .map_err(|_| UeeError::NotFound(format!("Target '{target}' unavailable")))
                }
                Err(e) => Err(e),
            };
            results.push((target.clone(), res));
        }
        Ok(results)
    }
}

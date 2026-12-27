//! ExtensionRuntime trait and ADR-016 lifecycle/scheduling/resource orchestrator.

pub mod background;
pub mod cancellation;
pub mod context;
pub mod lifecycle;
pub mod resources;
pub mod scheduler;
pub mod shutdown;
pub mod supervisor;

pub use background::*;
pub use cancellation::*;
pub use context::*;
pub use lifecycle::*;
pub use resources::*;
pub use scheduler::*;
pub use shutdown::*;
pub use supervisor::*;

use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tokio_util::sync::CancellationToken;
use uee_broker::CapabilityBroker;
use uee_core::{PluginManifest, PluginState, UeeError};

#[derive(Debug, Clone)]
pub struct LoadedPluginContext {
    pub manifest: PluginManifest,
    pub install_dir: PathBuf,
    pub cancel_token: CancellationToken,
}

#[async_trait]
pub trait ExtensionRuntime: Send + Sync {
    fn runtime_id(&self) -> &str;
    fn supports_manifest(&self, manifest: &PluginManifest) -> bool;

    async fn initialize(&self, broker: Arc<CapabilityBroker>) -> Result<(), UeeError>;
    async fn load(&self, ctx: &LoadedPluginContext) -> Result<(), UeeError>;
    async fn invoke(&self, plugin_id: &str, operation: &str, args: Value) -> Result<Value, UeeError>;
    async fn unload(&self, plugin_id: &str) -> Result<(), UeeError>;
}

pub struct RuntimeManager {
    broker: Arc<CapabilityBroker>,
    runtimes: RwLock<Vec<Arc<dyn ExtensionRuntime>>>,
    states: RwLock<HashMap<String, (PluginState, CancellationToken)>>,
    active_runtimes: RwLock<HashMap<String, Arc<dyn ExtensionRuntime>>>,
    lifecycle: Arc<ExtensionLifecycleManager>,
    source_instances: Arc<SourceInstanceManager>,
    resources: Arc<ResourceManager>,
    cancellation: Arc<CancellationManager>,
    scheduler: Arc<TaskScheduler>,
    background: Arc<BackgroundTaskManager>,
    supervisor: Arc<RuntimeSupervisor>,
    shutdown_coordinator: Arc<ShutdownCoordinator>,
}

impl RuntimeManager {
    pub fn new(broker: Arc<CapabilityBroker>) -> Self {
        let resources = Arc::new(ResourceManager::default());
        let cancellation = Arc::new(CancellationManager::new());
        let scheduler = Arc::new(TaskScheduler::new(32, resources.clone(), cancellation.clone()));
        let background = Arc::new(BackgroundTaskManager::new(cancellation.clone()));
        Self {
            broker,
            runtimes: RwLock::new(Vec::new()),
            states: RwLock::new(HashMap::new()),
            active_runtimes: RwLock::new(HashMap::new()),
            lifecycle: Arc::new(ExtensionLifecycleManager::new()),
            source_instances: Arc::new(SourceInstanceManager::new()),
            resources,
            cancellation,
            scheduler,
            background,
            supervisor: Arc::new(RuntimeSupervisor::new()),
            shutdown_coordinator: Arc::new(ShutdownCoordinator::new()),
        }
    }

    pub fn lifecycle(&self) -> &Arc<ExtensionLifecycleManager> {
        &self.lifecycle
    }

    pub fn source_instances(&self) -> &Arc<SourceInstanceManager> {
        &self.source_instances
    }

    pub fn resources(&self) -> &Arc<ResourceManager> {
        &self.resources
    }

    pub fn cancellation(&self) -> &Arc<CancellationManager> {
        &self.cancellation
    }

    pub fn scheduler(&self) -> &Arc<TaskScheduler> {
        &self.scheduler
    }

    pub fn background(&self) -> &Arc<BackgroundTaskManager> {
        &self.background
    }

    pub fn supervisor(&self) -> &Arc<RuntimeSupervisor> {
        &self.supervisor
    }

    pub fn shutdown_coordinator(&self) -> &Arc<ShutdownCoordinator> {
        &self.shutdown_coordinator
    }

    pub async fn register_runtime(&self, runtime: Arc<dyn ExtensionRuntime>) -> Result<(), UeeError> {
        runtime.initialize(self.broker.clone()).await?;
        let rt_id = runtime.runtime_id().to_string();
        self.supervisor
            .register(rt_id, RestartPolicy::OnFailure, BackoffConfig::default());
        self.runtimes
            .write()
            .expect("runtimes lock poisoned")
            .push(runtime);
        Ok(())
    }

    pub async fn activate(
        &self,
        manifest: PluginManifest,
        install_dir: PathBuf,
    ) -> Result<(), UeeError> {
        let runtime = {
            let guard = self.runtimes.read().expect("runtimes lock poisoned");
            guard
                .iter()
                .find(|r| r.supports_manifest(&manifest))
                .cloned()
        }
        .ok_or_else(|| {
            UeeError::CapabilityUnsupported(format!(
                "No runtime registered for artifact '{:?}' of plugin '{}'",
                manifest.artifact.artifact_type, manifest.id
            ))
        })?;

        let cancel_token = CancellationToken::new();
        self.lifecycle
            .set_initial(manifest.id.clone(), ExtensionLifecycleState::Initializing);
        {
            let mut guard = self.states.write().expect("states lock poisoned");
            guard.insert(
                manifest.id.clone(),
                (PluginState::Activating, cancel_token.clone()),
            );
        }

        let ctx = LoadedPluginContext {
            manifest: manifest.clone(),
            install_dir,
            cancel_token: cancel_token.clone(),
        };

        if let Err(err) = runtime.load(&ctx).await {
            let _ = self
                .lifecycle
                .transition(&manifest.id, ExtensionLifecycleState::Failed);
            self.states
                .write()
                .expect("states lock poisoned")
                .insert(manifest.id, (PluginState::Error, cancel_token));
            return Err(err);
        }

        let _ = self
            .lifecycle
            .transition(&manifest.id, ExtensionLifecycleState::Ready);
        self.states
            .write()
            .expect("states lock poisoned")
            .insert(manifest.id.clone(), (PluginState::Active, cancel_token));
        self.active_runtimes
            .write()
            .expect("active_runtimes lock poisoned")
            .insert(manifest.id, runtime);
        Ok(())
    }

    pub async fn invoke(
        &self,
        plugin_id: &str,
        operation: &str,
        args: Value,
    ) -> Result<Value, UeeError> {
        let state = self.get_state(plugin_id);
        if state != Some(PluginState::Active) {
            return Err(UeeError::Validation(format!(
                "Plugin '{plugin_id}' is not Active (state: {state:?})"
            )));
        }
        self.resources.try_acquire_request(plugin_id)?;
        let runtime = self
            .active_runtimes
            .read()
            .expect("active_runtimes lock poisoned")
            .get(plugin_id)
            .cloned();
        let res = match runtime {
            Some(rt) => rt.invoke(plugin_id, operation, args).await,
            None => Err(UeeError::NotFound(format!(
                "No active runtime for '{plugin_id}'"
            ))),
        };
        self.resources.release_request(plugin_id);
        res
    }

    pub async fn deactivate(&self, plugin_id: &str) -> Result<(), UeeError> {
        let token = {
            let mut guard = self.states.write().expect("states lock poisoned");
            if let Some((state, tok)) = guard.get_mut(plugin_id) {
                *state = state.transition(PluginState::Deactivating)?;
                tok.cancel();
                Some(tok.clone())
            } else {
                None
            }
        };

        if let Some(tok) = token {
            let _ = self
                .lifecycle
                .transition(plugin_id, ExtensionLifecycleState::Unloading);
            self.background.cancel_for_extension(plugin_id);
            self.cancellation.cancel_extension(plugin_id);
            self.source_instances.dispose_extension_instances(plugin_id);
            self.active_runtimes
                .write()
                .expect("active_runtimes lock poisoned")
                .remove(plugin_id);
            let runtimes = self.runtimes.read().expect("runtimes lock poisoned").clone();
            for rt in runtimes {
                let _ = rt.unload(plugin_id).await;
            }
            let _ = self
                .lifecycle
                .transition(plugin_id, ExtensionLifecycleState::Installed);
            self.states
                .write()
                .expect("states lock poisoned")
                .insert(plugin_id.to_string(), (PluginState::Inactive, tok));
        }
        Ok(())
    }

    pub fn get_state(&self, plugin_id: &str) -> Option<PluginState> {
        self.states
            .read()
            .expect("states lock poisoned")
            .get(plugin_id)
            .map(|(s, _)| *s)
    }

    /// Gracefully shuts down all scheduled tasks and unloads active plugins.
    pub async fn shutdown(&self, mode: ShutdownMode) -> ShutdownReport {
        let plugin_ids: Vec<String> = self
            .active_runtimes
            .read()
            .expect("active_runtimes lock poisoned")
            .keys()
            .cloned()
            .collect();
        let runtimes = self.runtimes.read().expect("runtimes lock poisoned").clone();
        self.shutdown_coordinator
            .shutdown(
                mode,
                &self.scheduler,
                &self.background,
                &self.cancellation,
                || {
                    Box::pin(async move {
                        for pid in plugin_ids {
                            for rt in &runtimes {
                                let _ = rt.unload(&pid).await;
                            }
                        }
                    })
                },
            )
            .await
    }
}

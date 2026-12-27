//! Hierarchical Configuration Management & Extension Settings (ADR-019).

pub mod error;
pub mod manager;
pub mod migration;
pub mod resolver;
pub mod schema;
pub mod secrets;
pub mod watcher;

pub use error::{ConfigError, ConfigErrorCode};
pub use manager::{
    ConfigRecord, ConfigurationManager, ConfigurationProfile, ConflictStrategy, ExportBundle,
    UpdateResult,
};
pub use migration::{ConfigMigration, ConfigurationMigrationManager, MigratableConfig};
pub use resolver::{
    ConfigScope, ConfigurationResolver, ResolutionContext, INHERITANCE_PRECEDENCE,
};
pub use schema::{ConfigSchema, ConfigurationRegistry, FieldPolicy, MergeStrategy};
pub use secrets::{
    InMemorySecretVault, SecretEntry, SecretReferenceManager, SecretVaultProvider,
    SECRET_REF_PREFIX,
};
pub use watcher::{
    ConfigurationChangedEvent, ConfigurationSnapshot, ConfigurationWatcher, ReloadStrategy,
};

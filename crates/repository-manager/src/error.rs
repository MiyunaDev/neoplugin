//! Error types for the ADR-008 Repository and Registry System.

use thiserror::Error;
use uee_core::UeeError;

/// Errors returned by repository management, synchronization, discovery, and resolution.
#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("Repository not found: {0}")]
    NotFound(String),

    #[error("Repository already exists: {0}")]
    AlreadyExists(String),

    #[error("Extension not found: {0}")]
    ExtensionNotFound(String),

    #[error("Version not found for '{extension_id}' matching '{constraint}'")]
    VersionNotFound {
        extension_id: String,
        constraint: String,
    },

    #[error("Validation error: {0}")]
    Validation(String),

    #[error("Security error: {0}")]
    Security(String),

    #[error("Signature verification failed: {0}")]
    SignatureVerification(String),

    #[error("Repository metadata expired at {0}")]
    Expired(String),

    #[error("Extension '{extension_id}' version '{version}' is revoked ({severity}): {reason}")]
    Revoked {
        extension_id: String,
        version: String,
        severity: String,
        reason: String,
    },

    #[error("Circular dependency detected: {}", .0.join(" -> "))]
    CircularDependency(Vec<String>),

    #[error("Dependency conflict for '{dependency_id}': {reason}")]
    DependencyConflict {
        dependency_id: String,
        reason: String,
    },

    #[error("Missing required dependency '{dependency_id}' ({constraint}) required by '{required_by}'")]
    MissingDependency {
        dependency_id: String,
        constraint: String,
        required_by: String,
    },

    #[error("Incompatible extension '{extension_id}': {reason}")]
    Incompatible {
        extension_id: String,
        reason: String,
    },

    #[error("Network error: {0}")]
    Network(String),

    #[error("I/O error: {0}")]
    Io(String),

    #[error("Authentication error: {0}")]
    Authentication(String),
}

impl From<RepositoryError> for UeeError {
    fn from(err: RepositoryError) -> Self {
        match err {
            RepositoryError::NotFound(_)
            | RepositoryError::ExtensionNotFound(_)
            | RepositoryError::VersionNotFound { .. } => UeeError::NotFound(err.to_string()),
            RepositoryError::AlreadyExists(_)
            | RepositoryError::Validation(_)
            | RepositoryError::CircularDependency(_)
            | RepositoryError::DependencyConflict { .. }
            | RepositoryError::MissingDependency { .. }
            | RepositoryError::Incompatible { .. } => UeeError::Validation(err.to_string()),
            RepositoryError::Security(_)
            | RepositoryError::Revoked { .. }
            | RepositoryError::Authentication(_) => UeeError::Security(err.to_string()),
            RepositoryError::SignatureVerification(_) | RepositoryError::Expired(_) => {
                UeeError::Integrity(err.to_string())
            }
            RepositoryError::Network(_) | RepositoryError::Io(_) => {
                UeeError::Internal(err.to_string())
            }
        }
    }
}

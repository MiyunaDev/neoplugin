//! Data models for ADR-008 Repository and Registry System.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Type of extension repository (ADR-008 Section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepositoryType {
    Remote,
    Private,
    Local,
}

/// Authentication mechanism for private repositories (ADR-008 Section 17).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthType {
    None,
    Basic,
    Bearer,
    ApiKey,
    Oauth2,
}

/// Repository authentication configuration referencing host credential storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryAuth {
    #[serde(rename = "type")]
    pub auth_type: AuthType,
    /// Reference key into the host's secure credential vault (never the raw secret).
    #[serde(default)]
    pub credential_reference: Option<String>,
}

/// Policy controlling how repository manifest signatures are enforced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrustPolicy {
    /// Signatures are verified if present and trusted keys exist; unsigned repos are marked `Unverified`.
    #[default]
    AllowUnverified,
    /// Repository must have at least one valid Ed25519 signature from a trusted key.
    RequireVerified,
}

/// Trust state of a repository or extension listing (ADR-008 Section 5, 10, 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    Revoked = 0,
    Untrusted = 1,
    Unverified = 2,
    Verified = 3,
    Trusted = 4,
}

impl std::fmt::Display for TrustLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            TrustLevel::Revoked => "revoked",
            TrustLevel::Untrusted => "untrusted",
            TrustLevel::Unverified => "unverified",
            TrustLevel::Verified => "verified",
            TrustLevel::Trusted => "trusted",
        };
        f.write_str(s)
    }
}

/// Configuration for registering a repository (ADR-008 Section 4, 9, 11.1, 17).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub url: String,
    #[serde(rename = "type")]
    pub repo_type: RepositoryType,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Higher value indicates higher resolution priority (ADR-008 Section 11.1).
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub auth: Option<RepositoryAuth>,
    #[serde(default)]
    pub trust_policy: TrustPolicy,
    /// Optional map of `keyId` -> base64 or hex encoded 32-byte Ed25519 public key.
    #[serde(default)]
    pub trusted_keys: HashMap<String, String>,
}

fn default_true() -> bool {
    true
}

/// Publisher & identity metadata embedded in `RepositoryManifest` (ADR-008 Section 5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
}

/// Reference to the registry index inside `RepositoryManifest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexRef {
    pub url: String,
    #[serde(default = "default_json_format")]
    pub format: String,
}

fn default_json_format() -> String {
    "json".to_string()
}

/// Cryptographic signature entry on a `RepositoryManifest` (ADR-008 Section 5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositorySignature {
    pub algorithm: String,
    pub key_id: String,
    pub value: String,
}

/// Repository manifest (`repository.json` / `manifest.json`, ADR-008 Section 5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryManifest {
    pub schema_version: String,
    pub repository: RepositoryInfo,
    pub generated_at: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    pub index: IndexRef,
    #[serde(default)]
    pub signatures: Vec<RepositorySignature>,
}

/// Package integrity checksum metadata (ADR-008 Section 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageChecksum {
    pub algorithm: String,
    pub value: String,
}

/// Engine version compatibility range (ADR-008 Section 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityInfo {
    #[serde(default)]
    pub minimum_engine_version: Option<String>,
    #[serde(default)]
    pub maximum_engine_version: Option<String>,
}

/// Explicit dependency declaration (ADR-008 Section 16).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencySpec {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub optional: bool,
}

/// Release channel for an extension version (ADR-008 Section 15).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Beta,
    Alpha,
    Development,
}

/// Version entry within an `IndexExtension` (ADR-008 Section 6, 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexVersionEntry {
    pub version: String,
    #[serde(default)]
    pub manifest: Option<String>,
    pub package: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub checksum: Option<PackageChecksum>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub api_version: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub compatibility: Option<CompatibilityInfo>,
    #[serde(default)]
    pub dependencies: Vec<DependencySpec>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub channel: Option<UpdateChannel>,
    #[serde(default)]
    pub yanked: bool,
}

/// Extension entry within a `RegistryIndex` (ADR-008 Section 6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexExtension {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    pub latest_version: String,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub media_types: Vec<String>,
    #[serde(default)]
    pub versions: Vec<IndexVersionEntry>,
}

/// Severity of a package revocation (ADR-008 Section 18.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RevocationSeverity {
    Low,
    #[default]
    Medium,
    High,
    Critical,
}

impl std::fmt::Display for RevocationSeverity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            RevocationSeverity::Low => "low",
            RevocationSeverity::Medium => "medium",
            RevocationSeverity::High => "high",
            RevocationSeverity::Critical => "critical",
        };
        f.write_str(s)
    }
}

/// Revocation record for a compromised or broken extension version (ADR-008 Section 18.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevocationEntry {
    pub extension_id: String,
    /// Specific version revoked; if `None`, applies to all versions.
    #[serde(default)]
    pub version: Option<String>,
    pub reason: String,
    #[serde(default)]
    pub severity: RevocationSeverity,
    #[serde(default)]
    pub recommended_version: Option<String>,
}

/// Registry index (`index.json`, ADR-008 Section 6, 18.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryIndex {
    pub schema_version: String,
    #[serde(default)]
    pub extensions: Vec<IndexExtension>,
    #[serde(default)]
    pub revocations: Vec<RevocationEntry>,
}

/// Discovered extension listing returned by `ExtensionDiscovery` (ADR-008 Section 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionListing {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    pub latest_version: String,
    pub repository_id: String,
    pub runtime: String,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    pub trust_level: TrustLevel,
    pub signature_verified: bool,
    pub repository_priority: i32,
    /// Other enabled repositories that also publish this extension ID (ADR-008 Section 11.2).
    #[serde(default)]
    pub conflicts: Vec<String>,
}

/// Detailed version record returned by `ExtensionDiscovery::get_versions` (ADR-008 Section 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionVersion {
    pub extension_id: String,
    pub version: String,
    pub repository_id: String,
    pub package_url: String,
    #[serde(default)]
    pub manifest_url: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub checksum: Option<PackageChecksum>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub compatibility: Option<CompatibilityInfo>,
    #[serde(default)]
    pub dependencies: Vec<DependencySpec>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub channel: Option<UpdateChannel>,
    #[serde(default)]
    pub revoked: Option<RevocationEntry>,
}

/// Filter options for `ExtensionDiscovery::search` (ADR-008 Section 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOptions {
    #[serde(default)]
    pub repository_id: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    #[serde(default)]
    pub engine_version: Option<String>,
    #[serde(default)]
    pub compatible_only: bool,
    #[serde(default = "default_true")]
    pub include_unverified: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            repository_id: None,
            category: None,
            runtime: None,
            media_type: None,
            platform: None,
            publisher: None,
            engine_version: None,
            compatible_only: false,
            include_unverified: true,
        }
    }
}

/// Category summary across enabled repositories (ADR-008 Section 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    pub name: String,
    pub count: usize,
}

/// Events emitted by `RepositoryManager` (ADR-008 Section 20).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RepositoryEvent {
    #[serde(rename_all = "camelCase")]
    SyncStarted { repository_id: String },
    #[serde(rename_all = "camelCase")]
    SyncCompleted { repository_id: String },
    #[serde(rename_all = "camelCase")]
    SyncFailed { repository_id: String, error: String },
    #[serde(rename_all = "camelCase")]
    PackageDownloadProgress {
        extension_id: String,
        downloaded: u64,
        total: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    PackageInstalled {
        extension_id: String,
        version: String,
    },
    #[serde(rename_all = "camelCase")]
    UpdateAvailable {
        extension_id: String,
        current_version: String,
        latest_version: String,
    },
}

/// Outcome status of a repository synchronization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncStatus {
    Updated,
    NotModified,
    CachedFallback,
    SkippedDisabled,
}

/// Summary returned by `RepositoryManager::sync_repository` (ADR-008 Section 9, 12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    pub repository_id: String,
    pub status: SyncStatus,
    pub synced_at: Option<String>,
    pub expires_at: Option<String>,
    pub expired: bool,
    pub signature_verified: bool,
    pub trust_level: TrustLevel,
    pub extension_count: usize,
    pub warning: Option<String>,
}

/// Snapshot of a registered repository and its sync/cache state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryState {
    pub config: RepositoryConfig,
    pub trust_level: TrustLevel,
    pub signature_verified: bool,
    pub last_synced_at: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub expired: bool,
    pub has_cached_metadata: bool,
}

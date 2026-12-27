//! ADR-011 Transactional Dependency Installer with integrity/signature verification,
//! atomic commit, lockfile update, rollback, and no automatic post-install scripts.

use crate::lockfile::{DependencyScope, LockedDependency, Lockfile, LockfileRuntime};
use crate::manifest::{validate_dependency_name, validate_integrity_format};
use crate::{DEFAULT_MAX_FILES, DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_TOTAL_BYTES};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256, Sha512};
use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use uee_core::{is_safe_relative_path, UeeError};
use zip::ZipArchive;

static TX_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Payload of a dependency artifact to be verified and installed.
#[derive(Debug, Clone)]
pub enum ArtifactPayload {
    /// A ZIP/MPK archive whose entries will be safely extracted after verification.
    ZipArchive(Vec<u8>),
    /// A single file artifact (e.g., JS module or `.wasm` binary).
    SingleFile { filename: String, bytes: Vec<u8> },
}

impl ArtifactPayload {
    /// Returns the raw bytes over which integrity and signature are computed.
    pub fn raw_bytes(&self) -> &[u8] {
        match self {
            Self::ZipArchive(bytes) => bytes,
            Self::SingleFile { bytes, .. } => bytes,
        }
    }
}

/// A dependency artifact queued for transactional installation.
#[derive(Debug, Clone)]
pub struct StagedArtifact {
    pub name: String,
    pub version: String,
    pub source: String,
    pub scope: DependencyScope,
    pub expected_integrity: String,
    pub payload: ArtifactPayload,
    pub signature: Option<Vec<u8>>,
    pub public_key: Option<[u8; 32]>,
    pub require_signature: bool,
    pub entry: Option<String>,
    pub license: Option<String>,
    /// Indicates whether the package declares pre/post-install scripts.
    /// Per ADR-011 Section 14.1, automatic install scripts are rejected by default.
    pub has_install_scripts: bool,
}

/// Result of a committed dependency installation transaction.
#[derive(Debug, Clone)]
pub struct InstallTransactionResult {
    pub lockfile: Lockfile,
    pub lockfile_path: PathBuf,
    pub installed_dirs: Vec<PathBuf>,
}

/// Transactional dependency installer for an extension's isolated environment.
#[derive(Debug, Clone)]
pub struct DependencyInstaller {
    root_dir: PathBuf,
    allow_install_scripts: bool,
}

impl DependencyInstaller {
    /// Creates an installer rooted at `root_dir` (e.g. `extensions/<id>/dependencies`).
    /// Automatic post-install scripts are disabled by default (ADR-011 Section 14.1).
    pub fn new(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
            allow_install_scripts: false,
        }
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.root_dir.join("staging")
    }

    pub fn installed_dir(&self) -> PathBuf {
        self.root_dir.join("installed")
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.root_dir.join("backup").join("previous")
    }

    pub fn lockfile_path(&self) -> PathBuf {
        self.root_dir.join("dependencies.lock.json")
    }

    /// Executes a transactional installation:
    /// 1. Stage & validate each artifact (no auto install scripts, integrity, Ed25519 signature, safe extraction).
    /// 2. Snapshot current `installed/` and lockfile for rollback.
    /// 3. Atomically commit staged artifacts and write updated lockfile.
    /// 4. Rollback automatically to the previous environment if any step fails.
    pub fn install_transaction(
        &self,
        extension_id: &str,
        extension_version: &str,
        runtime: Option<LockfileRuntime>,
        artifacts: &[StagedArtifact],
    ) -> Result<InstallTransactionResult, UeeError> {
        fs::create_dir_all(&self.root_dir).map_err(|e| {
            UeeError::Internal(format!("Failed creating dependency root dir: {e}"))
        })?;

        let tx_id = format!(
            "tx-{}-{}",
            std::process::id(),
            TX_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let tx_staging = self.staging_dir().join(&tx_id);
        fs::create_dir_all(&tx_staging).map_err(|e| {
            UeeError::Internal(format!("Failed creating staging dir: {e}"))
        })?;

        let stage_res = self.stage_all(artifacts, &tx_staging);
        if let Err(err) = stage_res {
            let _ = fs::remove_dir_all(&tx_staging);
            return Err(err);
        }
        let (locked_deps, staged_pkg_dirs) = stage_res.unwrap();

        let lockfile = Lockfile::new(extension_id, extension_version, runtime, locked_deps);
        if let Err(err) = lockfile.validate() {
            let _ = fs::remove_dir_all(&tx_staging);
            return Err(err);
        }

        // Snapshot previous state for rollback.
        let backup = self.backup_dir();
        if let Err(err) = self.create_backup(&backup) {
            let _ = fs::remove_dir_all(&tx_staging);
            return Err(err);
        }

        // Commit staged packages + lockfile atomically; rollback on any failure.
        match self.commit_staged(&staged_pkg_dirs, &lockfile) {
            Ok(installed_dirs) => {
                let _ = fs::remove_dir_all(&tx_staging);
                Ok(InstallTransactionResult {
                    lockfile,
                    lockfile_path: self.lockfile_path(),
                    installed_dirs,
                })
            }
            Err(err) => {
                let _ = self.restore_backup(&backup);
                let _ = fs::remove_dir_all(&tx_staging);
                Err(err)
            }
        }
    }

    /// Rolls back `installed/` and `dependencies.lock.json` to the last saved backup snapshot.
    pub fn rollback_to_previous(&self) -> Result<(), UeeError> {
        let backup = self.backup_dir();
        if !backup.exists() {
            return Err(UeeError::NotFound(
                "No previous dependency backup available for rollback".into(),
            ));
        }
        self.restore_backup(&backup)
    }

    fn stage_all(
        &self,
        artifacts: &[StagedArtifact],
        tx_staging: &Path,
    ) -> Result<(Vec<LockedDependency>, Vec<(String, PathBuf)>), UeeError> {
        let mut locked_deps = Vec::with_capacity(artifacts.len());
        let mut staged_dirs = Vec::with_capacity(artifacts.len());

        for artifact in artifacts {
            validate_dependency_name(&artifact.name)?;
            semver::Version::parse(artifact.version.trim()).map_err(|e| {
                UeeError::Validation(format!(
                    "Invalid version '{}' for '{}': {e}",
                    artifact.version, artifact.name
                ))
            })?;
            validate_integrity_format(&artifact.expected_integrity, &artifact.name)?;

            if artifact.has_install_scripts && !self.allow_install_scripts {
                return Err(UeeError::Security(format!(
                    "Dependency '{}' declares install scripts, which are prohibited by ADR-011",
                    artifact.name
                )));
            }

            let raw_bytes = artifact.payload.raw_bytes();
            verify_integrity(raw_bytes, &artifact.expected_integrity, &artifact.name)?;
            verify_signature(
                raw_bytes,
                artifact.signature.as_deref(),
                artifact.public_key.as_ref(),
                artifact.require_signature,
                &artifact.name,
            )?;

            let folder_name = format!("{}-{}", artifact.name, artifact.version);
            let pkg_stage_dir = tx_staging.join(&folder_name);
            fs::create_dir_all(&pkg_stage_dir).map_err(|e| {
                UeeError::Internal(format!("Failed creating package staging dir: {e}"))
            })?;

            match &artifact.payload {
                ArtifactPayload::SingleFile { filename, bytes } => {
                    if !is_safe_relative_path(filename) {
                        return Err(UeeError::Security(format!(
                            "Unsafe artifact filename '{filename}' for '{}'",
                            artifact.name
                        )));
                    }
                    let target = pkg_stage_dir.join(filename);
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent).map_err(|e| {
                            UeeError::Internal(format!("Failed creating staged parent dir: {e}"))
                        })?;
                    }
                    fs::write(&target, bytes).map_err(|e| {
                        UeeError::Internal(format!("Failed writing staged artifact: {e}"))
                    })?;
                }
                ArtifactPayload::ZipArchive(zip_bytes) => {
                    extract_zip_safely(zip_bytes, &pkg_stage_dir)?;
                }
            }

            locked_deps.push(LockedDependency {
                name: artifact.name.clone(),
                version: artifact.version.clone(),
                source: artifact.source.clone(),
                integrity: artifact.expected_integrity.clone(),
                scope: artifact.scope,
                entry: artifact.entry.clone(),
                license: artifact.license.clone(),
            });
            staged_dirs.push((folder_name, pkg_stage_dir));
        }

        Ok((locked_deps, staged_dirs))
    }

    fn create_backup(&self, backup: &Path) -> Result<(), UeeError> {
        if backup.exists() {
            fs::remove_dir_all(backup).map_err(|e| {
                UeeError::Internal(format!("Failed clearing old backup dir: {e}"))
            })?;
        }
        fs::create_dir_all(backup)
            .map_err(|e| UeeError::Internal(format!("Failed creating backup dir: {e}")))?;

        let installed = self.installed_dir();
        if installed.exists() {
            copy_dir_recursive(&installed, &backup.join("installed"))?;
        }
        let lockfile = self.lockfile_path();
        if lockfile.exists() {
            fs::copy(&lockfile, backup.join("dependencies.lock.json")).map_err(|e| {
                UeeError::Internal(format!("Failed backing up lockfile: {e}"))
            })?;
        }
        Ok(())
    }

    fn restore_backup(&self, backup: &Path) -> Result<(), UeeError> {
        let installed = self.installed_dir();
        if installed.exists() {
            fs::remove_dir_all(&installed).map_err(|e| {
                UeeError::Internal(format!("Failed cleaning installed dir during rollback: {e}"))
            })?;
        }
        let backed_installed = backup.join("installed");
        if backed_installed.exists() {
            copy_dir_recursive(&backed_installed, &installed)?;
        }

        let lockfile = self.lockfile_path();
        let backed_lock = backup.join("dependencies.lock.json");
        if backed_lock.exists() {
            fs::copy(&backed_lock, &lockfile).map_err(|e| {
                UeeError::Internal(format!("Failed restoring lockfile during rollback: {e}"))
            })?;
        } else if lockfile.exists() {
            let _ = fs::remove_file(&lockfile);
        }
        Ok(())
    }

    fn commit_staged(
        &self,
        staged_pkg_dirs: &[(String, PathBuf)],
        lockfile: &Lockfile,
    ) -> Result<Vec<PathBuf>, UeeError> {
        let installed = self.installed_dir();
        if installed.exists() {
            fs::remove_dir_all(&installed).map_err(|e| {
                UeeError::Internal(format!("Failed clearing previous installed dir: {e}"))
            })?;
        }
        fs::create_dir_all(&installed).map_err(|e| {
            UeeError::Internal(format!("Failed creating installed dir: {e}"))
        })?;

        let mut committed_paths = Vec::with_capacity(staged_pkg_dirs.len());
        for (folder_name, staged_path) in staged_pkg_dirs {
            let dest = installed.join(folder_name);
            if fs::rename(staged_path, &dest).is_err() {
                copy_dir_recursive(staged_path, &dest)?;
            }
            committed_paths.push(dest);
        }

        lockfile.write_atomic(&self.lockfile_path())?;
        Ok(committed_paths)
    }
}

fn verify_integrity(bytes: &[u8], expected: &str, name: &str) -> Result<(), UeeError> {
    let trimmed = expected.trim();
    if let Some(expected_hex) = trimmed.strip_prefix("sha256-") {
        let actual_hex = hex::encode(Sha256::digest(bytes));
        if !actual_hex.eq_ignore_ascii_case(expected_hex) {
            return Err(UeeError::Integrity(format!(
                "SHA-256 mismatch for '{name}': expected {expected_hex}, got {actual_hex}"
            )));
        }
        return Ok(());
    }
    if let Some(expected_hex) = trimmed.strip_prefix("sha512-") {
        let actual_hex = hex::encode(Sha512::digest(bytes));
        if !actual_hex.eq_ignore_ascii_case(expected_hex) {
            return Err(UeeError::Integrity(format!(
                "SHA-512 mismatch for '{name}': expected {expected_hex}, got {actual_hex}"
            )));
        }
        return Ok(());
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let actual_hex = hex::encode(Sha256::digest(bytes));
        if !actual_hex.eq_ignore_ascii_case(trimmed) {
            return Err(UeeError::Integrity(format!(
                "SHA-256 mismatch for '{name}': expected {trimmed}, got {actual_hex}"
            )));
        }
        return Ok(());
    }
    Err(UeeError::Integrity(format!(
        "Unsupported integrity format '{expected}' for '{name}'"
    )))
}

fn verify_signature(
    bytes: &[u8],
    signature: Option<&[u8]>,
    public_key: Option<&[u8; 32]>,
    require_signature: bool,
    name: &str,
) -> Result<(), UeeError> {
    if require_signature && (signature.is_none() || public_key.is_none()) {
        return Err(UeeError::Security(format!(
            "Ed25519 signature required for dependency '{name}', but signature or key is missing"
        )));
    }
    if let (Some(sig_bytes), Some(pk_bytes)) = (signature, public_key) {
        let key = VerifyingKey::from_bytes(pk_bytes).map_err(|e| {
            UeeError::Security(format!("Invalid Ed25519 public key for '{name}': {e}"))
        })?;
        let sig = Signature::from_slice(sig_bytes).map_err(|e| {
            UeeError::Integrity(format!("Invalid Ed25519 signature for '{name}': {e}"))
        })?;
        key.verify(bytes, &sig).map_err(|_| {
            UeeError::Integrity(format!(
                "Ed25519 signature verification failed for '{name}'"
            ))
        })?;
    }
    Ok(())
}

fn extract_zip_safely(zip_bytes: &[u8], dest_dir: &Path) -> Result<(), UeeError> {
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| UeeError::Validation(format!("Invalid dependency ZIP archive: {e}")))?;

    let mut seen: HashSet<String> = HashSet::new();
    let mut total_bytes: u64 = 0;

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| UeeError::Validation(format!("Failed reading ZIP entry #{idx}: {e}")))?;
        let raw_name = entry.name().replace('\\', "/");
        if raw_name.ends_with('/') {
            continue;
        }
        if !is_safe_relative_path(&raw_name) {
            return Err(UeeError::Security(format!(
                "Zip Slip traversal blocked in dependency archive: '{raw_name}'"
            )));
        }
        if entry.is_symlink() || entry.unix_mode().is_some_and(|m| (m & 0o170000) == 0o120000) {
            return Err(UeeError::Security(format!(
                "Symlink entry blocked in dependency archive: '{raw_name}'"
            )));
        }
        let normalized = raw_name
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect::<Vec<_>>()
            .join("/");
        if normalized.is_empty() {
            continue;
        }
        if !seen.insert(normalized.clone()) {
            return Err(UeeError::Security(format!(
                "Duplicate ZIP entry in dependency archive: '{normalized}'"
            )));
        }
        if seen.len() > DEFAULT_MAX_FILES {
            return Err(UeeError::Security(
                "Dependency archive exceeds max file count".into(),
            ));
        }

        let mut buf = Vec::new();
        entry
            .take(DEFAULT_MAX_FILE_BYTES.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|e| UeeError::Validation(format!("Failed reading '{raw_name}': {e}")))?;
        if (buf.len() as u64) > DEFAULT_MAX_FILE_BYTES {
            return Err(UeeError::Security(format!(
                "Dependency entry '{raw_name}' exceeds max file size"
            )));
        }
        total_bytes = total_bytes.saturating_add(buf.len() as u64);
        if total_bytes > DEFAULT_MAX_TOTAL_BYTES {
            return Err(UeeError::Security(
                "Dependency archive exceeds total uncompressed size limit".into(),
            ));
        }

        let target = dest_dir.join(&normalized);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                UeeError::Internal(format!("Failed creating dependency subdir: {e}"))
            })?;
        }
        fs::write(&target, &buf).map_err(|e| {
            UeeError::Internal(format!("Failed writing dependency file '{normalized}': {e}"))
        })?;
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), UeeError> {
    fs::create_dir_all(dst)
        .map_err(|e| UeeError::Internal(format!("Failed creating dir '{}': {e}", dst.display())))?;
    for entry in fs::read_dir(src)
        .map_err(|e| UeeError::Internal(format!("Failed reading dir '{}': {e}", src.display())))?
    {
        let entry = entry.map_err(|e| UeeError::Internal(e.to_string()))?;
        let ty = entry.file_type().map_err(|e| UeeError::Internal(e.to_string()))?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)
                .map_err(|e| UeeError::Internal(format!("Failed copying file: {e}")))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use tempfile::tempdir;

    fn sha256_integrity(bytes: &[u8]) -> String {
        format!("sha256-{}", hex::encode(Sha256::digest(bytes)))
    }

    #[test]
    fn transactional_install_commits_and_rolls_back_on_failure() {
        let dir = tempdir().unwrap();
        let installer = DependencyInstaller::new(dir.path().join("deps"));

        let v1_bytes = b"export const v = 1;".to_vec();
        let signing_key = SigningKey::from_bytes(&[9u8; 32]);
        let sig = signing_key.sign(&v1_bytes);

        let res1 = installer
            .install_transaction(
                "com.example.ext",
                "1.0.0",
                None,
                &[StagedArtifact {
                    name: "example-parser".into(),
                    version: "1.0.0".into(),
                    source: "official-registry".into(),
                    scope: DependencyScope::Extension,
                    expected_integrity: sha256_integrity(&v1_bytes),
                    payload: ArtifactPayload::SingleFile {
                        filename: "index.js".into(),
                        bytes: v1_bytes.clone(),
                    },
                    signature: Some(sig.to_bytes().to_vec()),
                    public_key: Some(signing_key.verifying_key().to_bytes()),
                    require_signature: true,
                    entry: Some("index.js".into()),
                    license: Some("MIT".into()),
                    has_install_scripts: false,
                }],
            )
            .expect("v1 install should succeed");

        assert_eq!(res1.lockfile.dependencies.len(), 1);
        assert!(installer
            .installed_dir()
            .join("example-parser-1.0.0/index.js")
            .exists());

        // Attempt a v2 install with tampered integrity -> must fail and preserve v1!
        let v2_bytes = b"export const v = 2;".to_vec();
        let err = installer
            .install_transaction(
                "com.example.ext",
                "1.0.1",
                None,
                &[StagedArtifact {
                    name: "example-parser".into(),
                    version: "2.0.0".into(),
                    source: "official-registry".into(),
                    scope: DependencyScope::Extension,
                    expected_integrity: sha256_integrity(b"wrong-bytes"),
                    payload: ArtifactPayload::SingleFile {
                        filename: "index.js".into(),
                        bytes: v2_bytes,
                    },
                    signature: None,
                    public_key: None,
                    require_signature: false,
                    entry: Some("index.js".into()),
                    license: None,
                    has_install_scripts: false,
                }],
            )
            .unwrap_err();
        assert!(matches!(err, UeeError::Integrity(_)));

        // v1 must still be intact.
        let lock = Lockfile::read_from_file(&installer.lockfile_path()).unwrap();
        assert_eq!(lock.dependencies[0].version, "1.0.0");
        assert!(installer
            .installed_dir()
            .join("example-parser-1.0.0/index.js")
            .exists());
    }

    #[test]
    fn rejects_automatic_install_scripts() {
        let dir = tempdir().unwrap();
        let installer = DependencyInstaller::new(dir.path().join("deps"));
        let bytes = b"console.log('hi');".to_vec();

        let err = installer
            .install_transaction(
                "com.example.ext",
                "1.0.0",
                None,
                &[StagedArtifact {
                    name: "evil-pkg".into(),
                    version: "1.0.0".into(),
                    source: "official-registry".into(),
                    scope: DependencyScope::Extension,
                    expected_integrity: sha256_integrity(&bytes),
                    payload: ArtifactPayload::SingleFile {
                        filename: "index.js".into(),
                        bytes,
                    },
                    signature: None,
                    public_key: None,
                    require_signature: false,
                    entry: Some("index.js".into()),
                    license: None,
                    has_install_scripts: true,
                }],
            )
            .unwrap_err();
        assert!(matches!(err, UeeError::Security(_)));
    }
}

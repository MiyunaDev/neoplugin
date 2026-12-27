//! Ed25519 signature verification and SHA-256 integrity helpers for repository manifests.

use crate::error::RepositoryError;
use crate::models::{RepositoryManifest, RepositorySignature, TrustLevel, TrustPolicy};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

/// Outcome of verifying a `RepositoryManifest`'s signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureVerification {
    pub verified: bool,
    pub trust_level: TrustLevel,
    pub warning: Option<String>,
}

/// Decodes a 32-byte Ed25519 public key from either 64-char hex or base64.
pub fn decode_public_key(encoded: &str) -> Result<[u8; 32], RepositoryError> {
    let trimmed = encoded.trim();
    let bytes = if trimmed.len() == 64 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        hex::decode(trimmed)
            .map_err(|e| RepositoryError::Security(format!("Invalid hex public key: {e}")))?
    } else {
        BASE64
            .decode(trimmed)
            .map_err(|e| RepositoryError::Security(format!("Invalid base64 public key: {e}")))?
    };

    bytes
        .try_into()
        .map_err(|_| RepositoryError::Security("Ed25519 public key must be 32 bytes".into()))
}

/// Produces deterministic canonical JSON bytes for signing/verifying a `RepositoryManifest`
/// by removing `signatures` and recursively sorting object keys.
pub fn canonical_manifest_bytes(manifest: &RepositoryManifest) -> Result<Vec<u8>, RepositoryError> {
    let mut value = serde_json::to_value(manifest)
        .map_err(|e| RepositoryError::Validation(format!("Failed serializing manifest: {e}")))?;

    if let Value::Object(ref mut obj) = value {
        obj.remove("signatures");
    }

    let sorted = sort_json_value(value);
    serde_json::to_vec(&sorted)
        .map_err(|e| RepositoryError::Validation(format!("Failed encoding canonical manifest: {e}")))
}

fn sort_json_value(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut btree = BTreeMap::new();
            for (k, v) in map {
                btree.insert(k, sort_json_value(v));
            }
            let mut sorted = Map::new();
            for (k, v) in btree {
                sorted.insert(k, v);
            }
            Value::Object(sorted)
        }
        Value::Array(arr) => Value::Array(arr.into_iter().map(sort_json_value).collect()),
        other => other,
    }
}

/// Signs a `RepositoryManifest` using an Ed25519 signing key and appends the signature.
pub fn sign_manifest(
    manifest: &mut RepositoryManifest,
    key_id: &str,
    signing_key: &SigningKey,
) -> Result<(), RepositoryError> {
    let payload = canonical_manifest_bytes(manifest)?;
    let sig: Signature = signing_key.sign(&payload);
    manifest.signatures.push(RepositorySignature {
        algorithm: "Ed25519".to_string(),
        key_id: key_id.to_string(),
        value: BASE64.encode(sig.to_bytes()),
    });
    Ok(())
}

/// Verifies `RepositoryManifest` signatures against trusted Ed25519 public keys and `TrustPolicy`.
pub fn verify_manifest_signatures(
    manifest: &RepositoryManifest,
    trusted_keys: &HashMap<String, [u8; 32]>,
    policy: TrustPolicy,
) -> Result<SignatureVerification, RepositoryError> {
    if manifest.signatures.is_empty() {
        return match policy {
            TrustPolicy::RequireVerified => Err(RepositoryError::SignatureVerification(
                "Repository manifest has no signatures, but policy requires verification".into(),
            )),
            TrustPolicy::AllowUnverified => Ok(SignatureVerification {
                verified: false,
                trust_level: TrustLevel::Unverified,
                warning: Some("Repository manifest is unsigned (unverified)".to_string()),
            }),
        };
    }

    let payload = canonical_manifest_bytes(manifest)?;
    let mut verified_any = false;

    for sig_entry in &manifest.signatures {
        if !sig_entry.algorithm.eq_ignore_ascii_case("ed25519") {
            continue;
        }

        let Some(pk_bytes) = trusted_keys.get(&sig_entry.key_id) else {
            continue;
        };

        let verifying_key = VerifyingKey::from_bytes(pk_bytes).map_err(|e| {
            RepositoryError::SignatureVerification(format!(
                "Invalid Ed25519 public key for '{}': {e}",
                sig_entry.key_id
            ))
        })?;

        let sig_bytes = BASE64.decode(sig_entry.value.trim()).map_err(|e| {
            RepositoryError::SignatureVerification(format!(
                "Invalid base64 signature for '{}': {e}",
                sig_entry.key_id
            ))
        })?;

        let signature = Signature::from_slice(&sig_bytes).map_err(|e| {
            RepositoryError::SignatureVerification(format!(
                "Malformed Ed25519 signature for '{}': {e}",
                sig_entry.key_id
            ))
        })?;

        verifying_key
            .verify(&payload, &signature)
            .map_err(|_| {
                RepositoryError::SignatureVerification(format!(
                    "Ed25519 signature verification failed for key '{}'",
                    sig_entry.key_id
                ))
            })?;

        verified_any = true;
    }

    if verified_any {
        Ok(SignatureVerification {
            verified: true,
            trust_level: TrustLevel::Verified,
            warning: None,
        })
    } else {
        match policy {
            TrustPolicy::RequireVerified => Err(RepositoryError::SignatureVerification(
                "No manifest signature matched a trusted Ed25519 key".into(),
            )),
            TrustPolicy::AllowUnverified => Ok(SignatureVerification {
                verified: false,
                trust_level: TrustLevel::Unverified,
                warning: Some(
                    "Manifest signature could not be verified against known trusted keys"
                        .to_string(),
                ),
            }),
        }
    }
}

/// Verifies a SHA-256 hex digest against raw package bytes.
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<(), RepositoryError> {
    let actual_hex = hex::encode(Sha256::digest(bytes));
    if actual_hex.eq_ignore_ascii_case(expected_hex.trim()) {
        Ok(())
    } else {
        Err(RepositoryError::Security(format!(
            "SHA-256 checksum mismatch: expected {expected_hex}, got {actual_hex}"
        )))
    }
}

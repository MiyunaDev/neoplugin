//! TLS policy and certificate management for ADR-017 (Section 8).

use crate::error::{NetworkError, NetworkErrorCode};
use serde::{Deserialize, Serialize};

/// Supported minimum TLS protocol versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MinTlsVersion {
    #[default]
    Tls12,
    Tls13,
}

/// Host-controlled TLS configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TlsConfig {
    /// Must remain `true` for all production extensions.
    pub verify_certificates: bool,
    /// Must remain `true` for all production extensions.
    pub verify_hostname: bool,
    pub min_tls_version: MinTlsVersion,
    /// Optional host-configured custom CA certificates in PEM format.
    pub custom_ca_pem: Option<Vec<u8>>,
    /// Optional host-managed SPKI SHA-256 pins (hex or base64).
    pub pinned_spki_sha256: Vec<String>,
}

impl Default for TlsConfig {
    fn default() -> Self {
        Self {
            verify_certificates: true,
            verify_hostname: true,
            min_tls_version: MinTlsVersion::Tls12,
            custom_ca_pem: None,
            pinned_spki_sha256: Vec::new(),
        }
    }
}

/// Extension-supplied TLS request hint (strictly bounded by `TlsManager`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionTlsRequest {
    pub allow_insecure_tls: bool,
    pub disable_hostname_verification: bool,
}

/// Enforces strict TLS verification and host-only trust anchors.
#[derive(Debug, Clone, Default)]
pub struct TlsManager {
    host_config: TlsConfig,
}

impl TlsManager {
    pub fn new(host_config: TlsConfig) -> Self {
        Self { host_config }
    }

    pub fn host_config(&self) -> &TlsConfig {
        &self.host_config
    }

    /// Validates an effective TLS policy for a request.
    /// Production extensions are unconditionally forbidden from disabling certificate
    /// or hostname verification (ADR-017 Section 8).
    pub fn validate_request_tls(
        &self,
        is_production_extension: bool,
        ext_req: Option<ExtensionTlsRequest>,
    ) -> Result<TlsConfig, NetworkError> {
        if let Some(req) = ext_req {
            if is_production_extension && (req.allow_insecure_tls || req.disable_hostname_verification)
            {
                return Err(NetworkError::new(
                    NetworkErrorCode::NetworkTlsFailed,
                    "Production extensions cannot disable TLS certificate or hostname verification",
                ));
            }
        }

        if is_production_extension
            && (!self.host_config.verify_certificates || !self.host_config.verify_hostname)
        {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkTlsFailed,
                "Insecure TLS configuration is forbidden for production extensions",
            ));
        }

        Ok(self.host_config.clone())
    }

    /// Applies `TlsConfig` onto a `reqwest::ClientBuilder` using `rustls`.
    pub fn apply_to_client_builder(
        &self,
        mut builder: reqwest::ClientBuilder,
        config: &TlsConfig,
    ) -> Result<reqwest::ClientBuilder, NetworkError> {
        builder = builder.tls_built_in_root_certs(true);

        if let Some(pem) = &config.custom_ca_pem {
            let cert = reqwest::Certificate::from_pem(pem).map_err(|e| {
                NetworkError::new(
                    NetworkErrorCode::NetworkTlsFailed,
                    format!("Invalid host custom CA certificate: {e}"),
                )
            })?;
            builder = builder.add_root_certificate(cert);
        }

        let min_ver = match config.min_tls_version {
            MinTlsVersion::Tls12 => reqwest::tls::Version::TLS_1_2,
            MinTlsVersion::Tls13 => reqwest::tls::Version::TLS_1_3,
        };
        builder = builder.min_tls_version(min_ver);

        if !config.verify_certificates {
            builder = builder.danger_accept_invalid_certs(true);
        }
        if !config.verify_hostname {
            builder = builder.danger_accept_invalid_hostnames(true);
        }

        Ok(builder)
    }
}

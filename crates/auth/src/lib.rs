//! ADR-009 Host-Managed Authentication, Credential Vault, Cookie Manager,
//! OAuth2 PKCE, Token Manager, and Session Isolation for UEE.

pub mod account_session;
pub mod cookies;
pub mod error;
pub mod manager;
pub mod oauth2;
pub mod token;
pub mod types;
pub mod vault;

pub use account_session::{Account, AccountManager, Session, SessionManager};
pub use cookies::{Cookie, CookieManager, SameSite};
pub use error::{sanitize_error_message, AuthenticationError, AuthenticationErrorCode};
pub use manager::AuthenticationManager;
pub use oauth2::{
    OAuth2Configuration, OAuth2Provider, OAuthAuthorizationRequest, OAuthCallbackParams,
    OAuthHttpTransport, OAuthTokenResponse, PkceChallenge,
};
pub use token::{TokenManager, TokenRecord, TokenRefresher};
pub use types::{
    AuthenticationEvent, AuthenticationInput, AuthenticationMetadata, AuthenticationMethod,
    AuthenticationResult, AuthenticationState,
};
pub use vault::{
    CredentialBackend, CredentialReference, CredentialScope, CredentialVault,
    InMemoryEncryptedBackend, StoredSecret,
};

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tempfile::tempdir;
    use uee_storage::UeeStorage;

    #[tokio::test]
    async fn credential_vault_encrypts_and_never_exposes_raw_secret_in_reference() {
        let dir = tempdir().unwrap();
        let storage = UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap();
        let vault = CredentialVault::in_memory(Some(storage.pool().clone()));

        let secret = StoredSecret::BearerToken {
            token: "super-secret-bearer-token".into(),
            expires_at: Some(9999999999),
        };
        let reference = vault
            .store(
                "account",
                "acct-1",
                AuthenticationMethod::BearerToken,
                CredentialScope::Account,
                &secret,
            )
            .await
            .unwrap();

        assert!(reference.credential_id.starts_with("cred-"));
        assert!(!reference.credential_id.contains("super-secret"));
        assert_eq!(format!("{secret:?}"), "StoredSecret([REDACTED])");

        // SQLite credential_references table only has metadata, not the secret
        let row_backend: String =
            sqlx::query_scalar("SELECT backend FROM credential_references WHERE id = ?1")
                .bind(&reference.credential_id)
                .fetch_one(storage.pool())
                .await
                .unwrap();
        assert_eq!(row_backend, "in_memory_encrypted");

        let resolved = vault.resolve_internal(&reference).await.unwrap();
        assert_eq!(resolved, secret);

        vault.delete(&reference.credential_id).await.unwrap();
        assert!(vault.resolve_internal(&reference).await.is_err());
    }

    #[tokio::test]
    async fn cookie_manager_isolates_jars_withholds_httponly_and_gates_import_export() {
        let mgr = CookieManager::new();
        let cookies = vec![
            Cookie {
                name: "prefs".into(),
                value: "dark".into(),
                domain: "example.com".into(),
                path: "/".into(),
                expires: None,
                secure: true,
                http_only: false,
                same_site: Some(SameSite::Lax),
                host_only: false,
            },
            Cookie {
                name: "sid".into(),
                value: "secret-session-cookie".into(),
                domain: "example.com".into(),
                path: "/".into(),
                expires: None,
                secure: true,
                http_only: true,
                same_site: Some(SameSite::Strict),
                host_only: true,
            },
        ];

        mgr.set_cookies("src-a", "https://example.com/api", cookies)
            .unwrap();

        // Extension-facing get_cookies withholds HttpOnly cookies
        let ext_visible = mgr
            .get_cookies("src-a", "https://example.com/api/me")
            .unwrap();
        assert_eq!(ext_visible.len(), 1);
        assert_eq!(ext_visible[0].name, "prefs");

        // Host-facing request sees both
        let host_visible = mgr
            .get_cookies_for_host_request("src-a", "https://example.com/api/me")
            .unwrap();
        assert_eq!(host_visible.len(), 2);

        // Subdomain matches non-host-only cookie, but not host-only sid
        let sub_host_visible = mgr
            .get_cookies_for_host_request("src-a", "https://sub.example.com/")
            .unwrap();
        assert_eq!(sub_host_visible.len(), 1);
        assert_eq!(sub_host_visible[0].name, "prefs");

        // Source instance B is completely isolated
        assert!(mgr
            .get_cookies_for_host_request("src-b", "https://example.com/")
            .unwrap()
            .is_empty());

        // Permission-gated import/export
        assert!(mgr.export_cookies("src-a", false).is_err());
        let exported = mgr.export_cookies("src-a", true).unwrap();
        assert_eq!(exported.len(), 2);
        assert!(mgr.import_cookies("src-b", false, exported.clone()).is_err());
        mgr.import_cookies("src-b", true, exported).unwrap();
        assert_eq!(
            mgr.get_cookies_for_host_request("src-b", "https://example.com/")
                .unwrap()
                .len(),
            2
        );
    }

    #[tokio::test]
    async fn oauth2_pkce_s256_and_state_verification() {
        struct MockTransport;
        #[async_trait]
        impl OAuthHttpTransport for MockTransport {
            async fn post_form(
                &self,
                _url: &str,
                params: &HashMap<String, String>,
            ) -> Result<OAuthTokenResponse, AuthenticationError> {
                assert_eq!(params.get("grant_type").map(String::as_str), Some("authorization_code"));
                assert!(params.contains_key("code_verifier"));
                Ok(OAuthTokenResponse {
                    access_token: "oauth-access-123".into(),
                    refresh_token: Some("oauth-refresh-456".into()),
                    expires_in: Some(3600),
                    token_type: Some("Bearer".into()),
                })
            }
        }

        let provider = OAuth2Provider::new(Arc::new(MockTransport));
        let cfg = OAuth2Configuration {
            client_id: "client-1".into(),
            authorization_url: "https://auth.example.com/authorize".into(),
            token_url: "https://auth.example.com/token".into(),
            scopes: vec!["read".into(), "write".into()],
            redirect_uri: "uee://callback".into(),
            use_pkce: true,
        };

        let req = provider.authorize(cfg.clone()).unwrap();
        assert!(req.authorization_url.contains("code_challenge_method=S256"));
        assert!(req.pkce.is_some());

        // Mismatched state is rejected
        let bad_err = provider
            .complete_authorization(OAuthCallbackParams {
                code: Some("code-1".into()),
                state: Some("wrong-state".into()),
                error: None,
                error_description: None,
            })
            .await
            .unwrap_err();
        assert_eq!(bad_err.code, AuthenticationErrorCode::OauthStateInvalid);

        // Valid state exchanges code
        let tok = provider
            .complete_authorization(OAuthCallbackParams {
                code: Some("code-1".into()),
                state: Some(req.state),
                error: None,
                error_description: None,
            })
            .await
            .unwrap();
        assert_eq!(tok.access_token, "oauth-access-123");

        // User cancellation maps to OauthCancelled
        let req2 = provider.authorize(cfg).unwrap();
        let cancel_err = provider
            .complete_authorization(OAuthCallbackParams {
                code: None,
                state: Some(req2.state),
                error: Some("access_denied".into()),
                error_description: None,
            })
            .await
            .unwrap_err();
        assert_eq!(cancel_err.code, AuthenticationErrorCode::OauthCancelled);
    }

    #[tokio::test]
    async fn token_manager_single_flight_refresh() {
        struct CountingRefresher {
            calls: AtomicUsize,
        }
        #[async_trait]
        impl TokenRefresher for CountingRefresher {
            async fn refresh(
                &self,
                _account_id: &str,
                _refresh_token: &str,
            ) -> Result<TokenRecord, AuthenticationError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                Ok(TokenRecord {
                    access_token: "fresh-token".into(),
                    refresh_token: Some("fresh-refresh".into()),
                    expires_at: Some(2000),
                })
            }
        }

        let tm = Arc::new(TokenManager::new());
        tm.set_token(
            "acct-1",
            TokenRecord {
                access_token: "stale".into(),
                refresh_token: Some("r1".into()),
                expires_at: Some(1000),
            },
        )
        .await;

        let refresher = Arc::new(CountingRefresher {
            calls: AtomicUsize::new(0),
        });

        let mut handles = Vec::new();
        for _ in 0..8 {
            let tm_c = tm.clone();
            let ref_c = refresher.clone();
            handles.push(tokio::spawn(async move {
                tm_c.ensure_fresh_at("acct-1", ref_c.as_ref(), 1500)
                    .await
                    .unwrap()
            }));
        }

        for h in handles {
            let rec = h.await.unwrap();
            assert_eq!(rec.access_token, "fresh-token");
        }
        assert_eq!(refresher.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn authentication_manager_full_lifecycle_events_and_revocation() {
        let dir = tempdir().unwrap();
        let storage = UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap();
        let auth = AuthenticationManager::new(Some(storage.pool().clone()));
        let mut rx = auth.subscribe();

        let res = auth
            .login(
                "com.example.ext",
                "src-inst-1",
                "Primary User",
                AuthenticationInput::BearerToken {
                    token: "my-secret-token".into(),
                    expires_at: Some(9999999999),
                },
            )
            .await
            .unwrap();

        assert_eq!(res.state, AuthenticationState::Authenticated);
        let acct_id = res.account_id.clone().unwrap();

        assert!(matches!(
            rx.recv().await.unwrap(),
            AuthenticationEvent::LoginStarted { .. }
        ));
        assert!(matches!(
            rx.recv().await.unwrap(),
            AuthenticationEvent::LoginCompleted { account_id } if account_id == acct_id
        ));

        let active = auth.get_active_account("src-inst-1").await.unwrap().unwrap();
        assert_eq!(active.id, acct_id);

        auth.logout("src-inst-1", &acct_id).await.unwrap();
        assert!(matches!(
            rx.recv().await.unwrap(),
            AuthenticationEvent::LogoutCompleted { account_id } if account_id == acct_id
        ));

        let state_after = auth.get_state("src-inst-1").await.unwrap();
        assert_eq!(state_after.state, AuthenticationState::Revoked);

        let sessions = auth
            .sessions()
            .list_sessions_for_account(&acct_id)
            .await
            .unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].state, AuthenticationState::Revoked);

        // Error message sanitization check
        let err = AuthenticationError::new(
            AuthenticationErrorCode::InvalidCredentials,
            "Upstream rejected Authorization: Bearer topsecret123",
            false,
        );
        assert!(!err.message.contains("topsecret123"));
        assert!(err.message.contains("[REDACTED]"));
    }
}

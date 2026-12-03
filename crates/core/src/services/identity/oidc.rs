//! OIDC (OpenID Connect) service — SSO login via external identity providers.
//!
//! Discovery, auth-URL building, callback verification and find-or-create;
//! CSRF state is validated in the HTTP handler, not here.

use crate::config::OidcConfig;
use crate::services::ServiceError;
use crate::util;
use mariner_db::models::user::{self, NewUser, User};
use mariner_db::write_actor::WriteActorHandle;
use openidconnect::core::{
    CoreAuthenticationFlow, CoreClient, CoreIdTokenVerifier, CoreProviderMetadata,
};
use openidconnect::{
    AuthUrl, AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce, RedirectUrl,
    Scope, TokenResponse, TokenUrl,
};
use sqlx::SqlitePool;

#[derive(Debug, Clone)]
pub struct OidcCallbackResult {
    pub user: User,
    pub is_new_user: bool,
}

#[derive(Debug, Clone)]
pub struct OidcService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    provider_metadata: CoreProviderMetadata,
    client_id: ClientId,
    client_secret: Option<ClientSecret>,
    redirect_uri: RedirectUrl,
    auto_provision: bool,
    http_client: reqwest::Client,
}

impl OidcService {
    /// Discover the provider's metadata; `None` when OIDC is unconfigured.
    ///
    /// An unreachable provider is [`ServiceError::OidcDiscovery`] (disable SSO
    /// instead of crashing); bad config is a `Repository` error.
    pub async fn from_config(
        pool: SqlitePool,
        config: &OidcConfig,
    ) -> Result<Option<Self>, ServiceError> {
        let issuer_url = match &config.issuer_url {
            Some(url) if !url.trim().is_empty() => url.trim(),
            _ => return Ok(None),
        };

        let issuer = IssuerUrl::new(issuer_url.to_owned()).map_err(|e| {
            ServiceError::Repository(mariner_db::models::ModelError::InvalidFieldValue {
                field_name: "oidc.issuer_url".into(),
                message: format!("invalid issuer URL: {e}"),
            })
        })?;

        // Fail fast on an empty client_id: otherwise the server boots with a
        // "working" SSO whose auth URLs carry an empty client_id.
        let client_id = config
            .client_id
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ServiceError::Repository(mariner_db::models::ModelError::InvalidFieldValue {
                    field_name: "oidc.client_id".into(),
                    message: "client_id is required when issuer_url is set".into(),
                })
            })?;

        let http_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| {
                ServiceError::Repository(mariner_db::models::ModelError::InvalidFieldValue {
                    field_name: "oidc.issuer_url".into(),
                    message: format!("failed to create HTTP client: {e}"),
                })
            })?;

        // Discovery is a network round-trip; failure is transient, not config.
        let provider_metadata =
            CoreProviderMetadata::discover_async(issuer, &|r| async_http_client(&http_client, r))
                .await
                .map_err(|e| ServiceError::OidcDiscovery(e.to_string()))?;

        let client_id = ClientId::new(client_id.to_owned());
        let client_secret = config
            .client_secret
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| ClientSecret::new(s.to_owned()));
        let redirect_uri = RedirectUrl::new(config.redirect_uri.clone()).map_err(|e| {
            ServiceError::Repository(mariner_db::models::ModelError::InvalidFieldValue {
                field_name: "oidc.redirect_uri".into(),
                message: format!("invalid redirect URI: {e}"),
            })
        })?;

        Ok(Some(OidcService {
            pool,
            write_actor: None,
            provider_metadata,
            client_id,
            client_secret,
            redirect_uri,
            auto_provision: config.auto_provision,
            http_client,
        }))
    }

    /// Attach the WriteActor that identity-linking writes go through (called from `main.rs`).
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    pub fn build_auth_url(&self) -> (String, CsrfToken, Nonce) {
        let auth_uri = self
            .provider_metadata
            .authorization_endpoint()
            .url()
            .clone();

        let client = CoreClient::from_provider_metadata(
            self.provider_metadata.clone(),
            self.client_id.clone(),
            self.client_secret.clone(),
        )
        .set_redirect_uri(self.redirect_uri.clone())
        .set_auth_uri(AuthUrl::from_url(auth_uri));

        let (auth_url, csrf_token, nonce) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("openid".to_owned()))
            .add_scope(Scope::new("profile".to_owned()))
            .add_scope(Scope::new("email".to_owned()))
            .url();

        (auth_url.to_string(), csrf_token, nonce)
    }

    /// Verify the callback and find or create the local user; the caller must
    /// have validated CSRF (state vs cookie) already.
    pub async fn verify_callback(
        &self,
        code: String,
        nonce: Nonce,
    ) -> Result<OidcCallbackResult, ServiceError> {
        // Clone owned values before any `.await`: handler futures need 'static
        // borrows for Axum's Send bound.
        let pool = self.pool.clone();
        let wa = self.wa()?.clone();
        let http = self.http_client.clone();
        let auto_provision = self.auto_provision;

        let auth_code = AuthorizationCode::new(code);

        let token_uri = self
            .provider_metadata
            .token_endpoint()
            .ok_or_else(|| {
                ServiceError::Repository(mariner_db::models::ModelError::InvalidFieldValue {
                    field_name: "oidc.issuer_url".into(),
                    message: "provider metadata missing token_endpoint".into(),
                })
            })?
            .url()
            .clone();

        let client = CoreClient::from_provider_metadata(
            self.provider_metadata.clone(),
            self.client_id.clone(),
            self.client_secret.clone(),
        )
        .set_redirect_uri(self.redirect_uri.clone())
        .set_token_uri(TokenUrl::from_url(token_uri));

        let token_response = client
            .exchange_code(auth_code)
            .request_async(&|r| {
                let c = http.clone();
                async move { async_http_client(&c, r).await }
            })
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "OIDC token exchange failed");
                ServiceError::Repository(mariner_db::models::ModelError::InvalidCredentials)
            })?;

        let id_token_verifier: CoreIdTokenVerifier = client.id_token_verifier();
        let id_token = token_response.id_token().ok_or(ServiceError::Repository(
            mariner_db::models::ModelError::InvalidCredentials,
        ))?;

        let claims = id_token.claims(&id_token_verifier, &nonce).map_err(|e| {
            tracing::warn!(error = %e, "OIDC ID token verification failed");
            ServiceError::Repository(mariner_db::models::ModelError::InvalidCredentials)
        })?;

        let subject = claims.subject().to_string();
        let issuer = claims.issuer().to_string();

        // Only UserNotFound means unregistered; any other error must propagate,
        // or auto-provisioning would create a duplicate.
        match user::find_by_oidc(&pool, &issuer, &subject).await {
            Ok(user) => {
                return Ok(OidcCallbackResult {
                    user,
                    is_new_user: false,
                });
            }
            Err(mariner_db::models::ModelError::UserNotFound(_)) => {}
            Err(e) => return Err(ServiceError::Repository(e)),
        }

        if auto_provision {
            let now = util::now_secs()?;

            let username = claims
                .email()
                .map(|e| {
                    let local = e.as_str().split('@').next().unwrap_or("");
                    if local.is_empty() {
                        "oidc_user".to_owned()
                    } else {
                        local.to_owned()
                    }
                })
                .unwrap_or_else(|| format!("oidc_{}", subject_suffix(&subject)));

            // TODO: display_name needs locale-aware extraction from claims.name.
            let display_name: Option<String> = None;

            let final_username = match user::find_by_username(&pool, &username).await {
                Ok(_) => format!("{}_{}", username, subject_suffix(&subject)),
                Err(_) => username,
            };

            let user = user::insert(
                &wa,
                &NewUser {
                    username: final_username,
                    password_hash: String::new(),
                    display_name,
                    is_admin: false,
                    created_at: now,
                    updated_at: now,
                },
            )
            .await?;

            user::link_oidc(&wa, user.id.clone(), &issuer, &subject).await?;

            tracing::info!(
                user_id = %user.id,
                username = %user.username,
                issuer = %issuer,
                "auto-provisioned OIDC user"
            );

            return Ok(OidcCallbackResult {
                user,
                is_new_user: true,
            });
        }

        Err(ServiceError::Repository(
            mariner_db::models::ModelError::InvalidCredentials,
        ))
    }
}

/// First up-to-8 *characters* of `s`, used for stable suffixes from the OIDC `sub`
/// claim. A byte slice would panic mid-character: `sub` is not restricted to ASCII.
fn subject_suffix(s: &str) -> String {
    s.chars().take(8).collect()
}

async fn async_http_client(
    client: &reqwest::Client,
    request: openidconnect::HttpRequest,
) -> Result<openidconnect::HttpResponse, reqwest::Error> {
    let method = request.method().clone();
    let uri = request.uri().clone();
    let mut req_builder = match method {
        openidconnect::http::Method::GET => client.get(uri.to_string()),
        openidconnect::http::Method::POST => client.post(uri.to_string()),
        _ => client.get(uri.to_string()),
    };

    for (name, value) in request.headers().iter() {
        if let Ok(v) = value.to_str() {
            req_builder = req_builder.header(name.as_str(), v);
        }
    }

    let body = request.body().clone();
    if !body.is_empty() {
        req_builder = req_builder.body(body);
    }

    let response = req_builder.send().await?;

    let status = response.status();
    let resp_headers = response.headers().clone();
    let body = response.bytes().await?.to_vec();

    let mut response = http::Response::new(body);
    *response.status_mut() = status;
    *response.headers_mut() = resp_headers;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A discovery document as a real provider would return it; lets tests avoid network calls.
    const STUB_DISCOVERY: &str = r#"{
        "issuer": "https://example.com",
        "authorization_endpoint": "https://example.com/auth",
        "token_endpoint": "https://example.com/token",
        "jwks_uri": "https://example.com/jwks",
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"]
    }"#;

    fn stub_metadata() -> CoreProviderMetadata {
        serde_json::from_str(STUB_DISCOVERY).expect("valid discovery JSON")
    }

    fn build_service(pool: SqlitePool, auto_provision: bool) -> OidcService {
        OidcService {
            pool,
            write_actor: None,
            provider_metadata: stub_metadata(),
            client_id: ClientId::new("test-client".to_owned()),
            client_secret: Some(ClientSecret::new("test-secret".to_owned())),
            redirect_uri: RedirectUrl::new("http://localhost/callback".to_owned())
                .expect("valid redirect URL"),
            auto_provision,
            http_client: reqwest::Client::new(),
        }
    }

    #[tokio::test]
    async fn build_auth_url_contains_expected_scopes() {
        let pool = crate::test_support::test_pool().await;
        let svc = build_service(pool, true);

        let (url, _csrf, _nonce) = svc.build_auth_url();

        assert!(url.contains("openid"), "must request openid scope");
        assert!(url.contains("profile"), "must request profile scope");
        assert!(url.contains("email"), "must request email scope");
        assert!(url.contains("redirect_uri"), "must include redirect URI");
        assert!(
            url.contains("response_type=code"),
            "must use authorization code flow"
        );
    }

    #[tokio::test]
    async fn build_auth_url_starts_with_auth_endpoint() {
        let pool = crate::test_support::test_pool().await;
        let svc = build_service(pool, true);

        let (url, _, _) = svc.build_auth_url();

        assert!(
            url.starts_with("https://example.com/auth"),
            "URL should start with the auth endpoint, got: {url}"
        );
    }

    #[tokio::test]
    async fn link_and_find_oidc_identity_round_trips() {
        let db = crate::test_support::test_db().await;

        let user = crate::test_support::seed_user(&db.handle, "oidcuser", false).await;

        mariner_db::models::user::link_oidc(
            &db.handle,
            user.id.clone(),
            "https://example.com",
            "subject-123",
        )
        .await
        .expect("link oidc");

        let found =
            mariner_db::models::user::find_by_oidc(&db.pool, "https://example.com", "subject-123")
                .await
                .expect("find by oidc");

        assert_eq!(found.id, user.id);
        assert_eq!(found.username, "oidcuser");
    }

    #[tokio::test]
    async fn find_by_oidc_unknown_returns_not_found() {
        let pool = crate::test_support::test_pool().await;

        let err = mariner_db::models::user::find_by_oidc(
            &pool,
            "https://unknown.example.com",
            "no-such-subject",
        )
        .await
        .expect_err("should not find unknown OIDC identity");

        assert!(matches!(
            err,
            mariner_db::models::ModelError::UserNotFound(_)
        ));
    }

    #[tokio::test]
    async fn from_config_returns_none_without_issuer_url() {
        let pool = crate::test_support::test_pool().await;

        let svc = OidcService::from_config(pool, &OidcConfig::default())
            .await
            .expect("disabled OIDC must not error");

        assert!(
            svc.is_none(),
            "OIDC must be disabled when issuer_url is unset"
        );
    }

    #[test]
    fn subject_suffix_handles_multibyte_utf8_without_panicking() {
        // A byte slice panics mid-character on multibyte subjects; stay char-based.
        assert_eq!(subject_suffix("用户-12345678"), "用户-12345");
        assert_eq!(subject_suffix("plain-ascii-subject"), "plain-as");
        assert_eq!(subject_suffix("a"), "a");
        assert_eq!(subject_suffix(""), "");
    }

    #[tokio::test]
    async fn from_config_requires_client_id_when_issuer_url_is_set() {
        let pool = crate::test_support::test_pool().await;
        let config = OidcConfig {
            issuer_url: Some("https://example.com".to_owned()),
            ..OidcConfig::default()
        };

        let err = OidcService::from_config(pool, &config)
            .await
            .expect_err("client_id is required when issuer_url is set");

        // Checked before any network call, so this test never goes online.
        let ServiceError::Repository(mariner_db::models::ModelError::InvalidFieldValue {
            field_name,
            ..
        }) = &err
        else {
            panic!("expected InvalidFieldValue, got: {err}");
        };
        assert_eq!(field_name, "oidc.client_id");
    }
}

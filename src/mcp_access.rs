//! Cloudflare Access authentication for the loopback MCP origin.

use crate::{config::McpGatewayConfig, influence::PolicyPrincipal};
use anyhow::{ensure, Result};
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use reqwest::{Client, Url};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

const JWKS_TTL: Duration = Duration::from_secs(300);
const REFRESH_AFTER: Duration = Duration::from_secs(240);
const REFRESH_COOLDOWN: Duration = Duration::from_secs(10);

pub(crate) struct CloudflareAccess {
    client: Client,
    jwks_url: Url,
    keys: Mutex<SigningKeys>,
    refreshing: Mutex<()>,
    validation: Validation,
    diagnostics_emails: Vec<String>,
    diagnostics_namespaces: Vec<String>,
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use jsonwebtoken::{encode, EncodingKey, Header};
    use serde_json::{json, Value};

    const ISSUER: &str = "https://ironmem-test.cloudflareaccess.com";
    const KID: &str = "synthetic-access-key";

    pub(crate) fn fixture() -> (CloudflareAccess, EncodingKey) {
        let key: Value =
            serde_json::from_str(include_str!("../tests/fixtures/mcp_access_test_rsa.json"))
                .unwrap();
        let der = STANDARD
            .decode(key["test_pkcs1_der"].as_str().unwrap())
            .unwrap();
        let decoding_key = DecodingKey::from_rsa_components(
            key["n"].as_str().unwrap(),
            key["e"].as_str().unwrap(),
        )
        .unwrap();
        let mut verifier = CloudflareAccess::new(&McpGatewayConfig {
            issuer: ISSUER.into(),
            audience: "a".repeat(64),
            diagnostics_emails: vec!["owner@example.com".into()],
            diagnostics_namespaces: vec!["local".into()],
        })
        .unwrap();
        let keys = verifier.keys.get_mut();
        keys.by_id.insert(KID.into(), decoding_key);
        keys.fetched_at = Some(Instant::now());
        keys.last_attempt = keys.fetched_at;
        (verifier, EncodingKey::from_rsa_der(&der))
    }

    pub(crate) fn unavailable() -> (CloudflareAccess, EncodingKey) {
        let (mut verifier, signer) = fixture();
        let keys = verifier.keys.get_mut();
        keys.fetched_at = None;
        keys.unavailable = true;
        (verifier, signer)
    }

    pub(crate) fn token(signer: &EncodingKey, sub: &str, email: &str, overrides: Value) -> String {
        let now = chrono::Utc::now().timestamp();
        let mut claims = json!({"iss":ISSUER, "aud":["a".repeat(64)], "type":"app",
            "sub":sub, "email":email, "exp":now+300, "nbf":now-1});
        claims
            .as_object_mut()
            .unwrap()
            .extend(overrides.as_object().unwrap().clone());
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(KID.into());
        encode(&header, &claims, signer).unwrap()
    }
}

#[derive(Default)]
struct SigningKeys {
    by_id: HashMap<String, DecodingKey>,
    fetched_at: Option<Instant>,
    last_attempt: Option<Instant>,
    unavailable: bool,
}

impl SigningKeys {
    fn cooling_down(&self) -> bool {
        self.last_attempt
            .is_some_and(|time| time.elapsed() < REFRESH_COOLDOWN)
    }
}

fn transient(error: &anyhow::Error) -> bool {
    error.downcast_ref::<reqwest::Error>().is_some_and(|e| {
        e.is_timeout() || e.is_connect() || e.status().is_some_and(|s| s.is_server_error())
    })
}

#[derive(Debug, PartialEq)]
pub(crate) enum AuthError {
    Invalid,
    Unavailable,
}

#[derive(Deserialize)]
struct AccessClaims {
    sub: String,
    email: String,
    #[serde(rename = "type")]
    token_type: String,
}

impl CloudflareAccess {
    pub(crate) fn new(config: &McpGatewayConfig) -> Result<Self> {
        let issuer = Url::parse(&config.issuer)?;
        ensure!(
            issuer.scheme() == "https"
                && issuer
                    .host_str()
                    .is_some_and(|host| host.ends_with(".cloudflareaccess.com"))
                && issuer.port().is_none()
                && issuer.path() == "/"
                && issuer.username().is_empty()
                && issuer.password().is_none()
                && issuer.query().is_none()
                && issuer.fragment().is_none(),
            "MCP gateway issuer must be the HTTPS Cloudflare Access team origin"
        );
        ensure!(
            config.audience.len() == 64 && config.audience.bytes().all(|b| b.is_ascii_hexdigit()),
            "MCP gateway audience must be the Cloudflare Access application AUD tag"
        );

        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[&config.audience]);
        validation.set_issuer(&[issuer.origin().ascii_serialization()]);
        validation.set_required_spec_claims(&["aud", "iss", "exp", "sub"]);
        validation.validate_nbf = true;
        validation.leeway = 5;

        Ok(Self {
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(2))
                .build()?,
            jwks_url: issuer.join("/cdn-cgi/access/certs")?,
            keys: Mutex::new(SigningKeys::default()),
            refreshing: Mutex::new(()),
            validation,
            diagnostics_emails: config.diagnostics_emails.clone(),
            diagnostics_namespaces: config
                .diagnostics_namespaces
                .iter()
                .filter(|namespace| !namespace.trim().is_empty())
                .cloned()
                .collect(),
        })
    }

    pub(crate) async fn authenticate(
        self: &Arc<Self>,
        assertion: Option<&str>,
    ) -> Result<PolicyPrincipal, AuthError> {
        let assertion = assertion
            .filter(|value| value.len() <= 16 * 1024)
            .ok_or(AuthError::Invalid)?;
        let header = decode_header(assertion).map_err(|_| AuthError::Invalid)?;
        if header.alg != Algorithm::RS256 {
            return Err(AuthError::Invalid);
        }
        let key = self
            .signing_key(header.kid.as_deref().ok_or(AuthError::Invalid)?)
            .await?;
        let claims = decode::<AccessClaims>(assertion, &key, &self.validation)
            .map_err(|_| AuthError::Invalid)?
            .claims;
        if claims.token_type != "app"
            || claims.email.is_empty()
            || claims.sub.is_empty()
            || claims.sub.len() > 128
            || !claims
                .sub
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(AuthError::Invalid);
        }

        let capabilities = if !self.diagnostics_namespaces.is_empty()
            && self
                .diagnostics_emails
                .iter()
                .any(|email| email.trim().eq_ignore_ascii_case(&claims.email))
        {
            vec!["diagnostics:read".to_string()]
        } else {
            Vec::new()
        };
        Ok(PolicyPrincipal::configured(
            format!("agent:cloudflare-access:{}", claims.sub),
            "authenticated_agent",
            self.diagnostics_namespaces.clone(),
            capabilities,
        ))
    }

    async fn signing_key(self: &Arc<Self>, kid: &str) -> Result<DecodingKey, AuthError> {
        let keys = self.keys.lock().await;
        if let Some(age) = keys
            .fetched_at
            .map(|time| time.elapsed())
            .filter(|age| *age < JWKS_TTL)
        {
            if let Some(key) = keys.by_id.get(kid) {
                // Active clients refresh early. Idle Macs make no periodic requests.
                if age >= REFRESH_AFTER && !keys.cooling_down() {
                    let verifier = Arc::clone(self);
                    tokio::spawn(async move {
                        let _ = verifier.refresh().await;
                    });
                }
                return Ok(key.clone());
            }
        }
        drop(keys);
        self.refresh().await?;
        self.keys
            .lock()
            .await
            .by_id
            .get(kid)
            .cloned()
            .ok_or(AuthError::Invalid)
    }

    async fn refresh(&self) -> Result<(), AuthError> {
        // Serialize network work without blocking readers of still-valid keys.
        let _flight = self.refreshing.lock().await;
        let keys = self.keys.lock().await;
        if keys.cooling_down() {
            return if keys.unavailable {
                Err(AuthError::Unavailable)
            } else {
                Ok(())
            };
        }
        drop(keys);
        let mut result = self.fetch_keys().await;
        if result.as_ref().err().is_some_and(transient) {
            tokio::time::sleep(Duration::from_millis(150)).await;
            result = self.fetch_keys().await;
        }
        let mut keys = self.keys.lock().await;
        keys.last_attempt = Some(Instant::now());
        keys.unavailable = result.is_err();
        match result {
            Ok(refreshed) => {
                keys.by_id = refreshed;
                keys.fetched_at = keys.last_attempt;
                Ok(())
            }
            Err(error) => {
                let cause = match error.downcast_ref::<reqwest::Error>() {
                    Some(e) if e.is_timeout() => "timeout",
                    Some(e) if e.is_connect() => "connect",
                    Some(e) if e.is_status() => "http",
                    _ => "invalid response",
                };
                tracing::warn!(cause, "Cloudflare Access signing key lookup failed");
                Err(AuthError::Unavailable)
            }
        }
    }

    async fn fetch_keys(&self) -> Result<HashMap<String, DecodingKey>> {
        let set: JwkSet = self
            .client
            .get(self.jwks_url.clone())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let keys = set
            .keys
            .into_iter()
            .filter_map(|key| {
                if !matches!(
                    key.algorithm,
                    jsonwebtoken::jwk::AlgorithmParameters::RSA(_)
                ) {
                    return None;
                }
                Some((
                    key.common.key_id.clone()?,
                    DecodingKey::from_jwk(&key).ok()?,
                ))
            })
            .collect::<HashMap<_, _>>();
        ensure!(
            !keys.is_empty(),
            "Cloudflare Access returned no RSA signing keys"
        );
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{fixture, token};
    use serde_json::json;

    use super::{Arc, AuthError, Duration, Instant, JWKS_TTL};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn transient_outage_retries_once_and_coalesces_both_clients() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (mut verifier, signer) = fixture();
        verifier.jwks_url = format!("http://{}/keys", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        *verifier.keys.get_mut() = Default::default();
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        let app = axum::Router::new().route("/keys", axum::routing::get(move || { let counter = counter.clone(); async move {
            use axum::response::IntoResponse;
            if counter.fetch_add(1, Ordering::Relaxed) == 0 {
                return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let key: serde_json::Value = serde_json::from_str(include_str!("../tests/fixtures/mcp_access_test_rsa.json")).unwrap();
            axum::Json(json!({"keys":[{"kid":"synthetic-access-key", "kty":"RSA", "n":key["n"], "e":key["e"]}]})).into_response()
        }}));
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let verifier = Arc::new(verifier);
        let a = token(&signer, "a", "a@example.com", json!({}));
        let b = token(&signer, "b", "b@example.com", json!({}));
        let (first, second) = tokio::join!(
            verifier.authenticate(Some(&a)),
            verifier.authenticate(Some(&b))
        );
        assert!(first.is_ok() && second.is_ok());
        assert_eq!(requests.load(Ordering::Relaxed), 2);
        assert!(matches!(
            verifier.signing_key("bogus").await,
            Err(AuthError::Invalid)
        ));
        task.abort();
    }

    #[tokio::test]
    async fn valid_cached_key_bypasses_refresh_but_expired_key_fails_closed() {
        let (mut verifier, signer) = fixture();
        let assertion = token(&signer, "a", "a@example.com", json!({}));
        let keys = verifier.keys.get_mut();
        keys.fetched_at = Some(Instant::now() - Duration::from_secs(250));
        keys.unavailable = true;
        let verifier = Arc::new(verifier);
        let guard = verifier.refreshing.lock().await;
        assert!(tokio::time::timeout(
            Duration::from_secs(1),
            verifier.authenticate(Some(&assertion))
        )
        .await
        .unwrap()
        .is_ok());
        drop(guard);
        verifier.keys.lock().await.fetched_at = Some(Instant::now() - JWKS_TTL);
        assert!(matches!(
            verifier.authenticate(Some(&assertion)).await,
            Err(AuthError::Unavailable)
        ));
        assert!(matches!(
            verifier.authenticate(None).await,
            Err(AuthError::Invalid)
        ));
    }

    #[tokio::test]
    async fn gateway_rejects_signed_malformed_time_claims() {
        let (verifier, signer) = fixture();
        let verifier = std::sync::Arc::new(verifier);
        let sign = |claims| token(&signer, "fixture", "fixture@example.com", claims);
        let valid = sign(json!({}));
        assert!(verifier.authenticate(Some(&valid)).await.is_ok());

        // A signed but malformed optional nbf must not be treated as absent.
        for claims in [
            json!({"nbf": "4102444800"}),
            json!({"nbf": false}),
            json!({"nbf": [1]}),
            json!({"nbf": chrono::Utc::now().timestamp() + 600}),
            json!({"exp": "4102444800"}),
            json!({"exp": 0}),
        ] {
            let invalid = sign(claims);
            assert!(verifier.authenticate(Some(&invalid)).await.is_err());
        }
    }
}

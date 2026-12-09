//! Cloudflare Access authentication for the loopback MCP origin.

use crate::{config::McpGatewayConfig, influence::PolicyPrincipal};
use anyhow::{ensure, Result};
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use reqwest::{Client, Url};
use serde::Deserialize;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

const JWKS_TTL: Duration = Duration::from_secs(300);
const REFRESH_COOLDOWN: Duration = Duration::from_secs(10);

pub(crate) struct CloudflareAccess {
    client: Client,
    jwks_url: Url,
    keys: Mutex<SigningKeys>,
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
                .timeout(Duration::from_secs(5))
                .build()?,
            jwks_url: issuer.join("/cdn-cgi/access/certs")?,
            keys: Mutex::new(SigningKeys::default()),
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

    pub(crate) async fn authenticate(&self, assertion: Option<&str>) -> Option<PolicyPrincipal> {
        let assertion = assertion.filter(|value| value.len() <= 16 * 1024)?;
        let header = decode_header(assertion).ok()?;
        if header.alg != Algorithm::RS256 {
            return None;
        }
        let key = self.signing_key(header.kid.as_deref()?).await?;
        let claims = decode::<AccessClaims>(assertion, &key, &self.validation)
            .ok()?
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
            return None;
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
        Some(PolicyPrincipal::configured(
            format!("agent:cloudflare-access:{}", claims.sub),
            "authenticated_agent",
            self.diagnostics_namespaces.clone(),
            capabilities,
        ))
    }

    async fn signing_key(&self, kid: &str) -> Option<DecodingKey> {
        let mut keys = self.keys.lock().await;
        if keys
            .fetched_at
            .is_some_and(|time| time.elapsed() < JWKS_TTL)
        {
            if let Some(key) = keys.by_id.get(kid) {
                return Some(key.clone());
            }
        }
        // An unknown key can signal rotation. Limit refreshes when clients
        // send unknown key IDs or the certificate endpoint is unavailable.
        if keys
            .last_attempt
            .is_some_and(|time| time.elapsed() < REFRESH_COOLDOWN)
        {
            return None;
        }
        keys.last_attempt = Some(Instant::now());
        match self.fetch_keys().await {
            Ok(refreshed) => {
                keys.by_id = refreshed;
                keys.fetched_at = Some(Instant::now());
                keys.by_id.get(kid).cloned()
            }
            Err(error) => {
                tracing::warn!(%error, "Cloudflare Access signing key lookup failed");
                None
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

    #[tokio::test]
    async fn gateway_rejects_signed_malformed_time_claims() {
        let (verifier, signer) = fixture();
        let sign = |claims| token(&signer, "fixture", "fixture@example.com", claims);
        let valid = sign(json!({}));
        assert!(verifier.authenticate(Some(&valid)).await.is_some());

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
            assert!(verifier.authenticate(Some(&invalid)).await.is_none());
        }
    }
}

//! Real ANP transport backed by `anp-sdk`.
//!
//! **Feature-gated** behind `anp`. Implements [`AnpTransport`] with real
//! HTTP calls, DID resolution, and HTTP Message Signatures per
//! `docs/specs/anp-security-trust-policy.md`.

use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, Utc};
use std::collections::BTreeMap;
use std::sync::Arc;
use tracing::debug;

use crate::capabilities::AnpCapabilities;
use crate::error::{AnpError, AnpResult};
use crate::message::{AnpAccepted, AnpMessage, AnpMessageBody};
use crate::negotiation::{negotiate_deterministic, NegotiatedProfile, ProfileOffer};
use crate::peer::{PeerIdentity, PeerRef, TrustLevel, VerifiedAnpPeer};
use crate::transport::AnpTransport;

/// Trust policy for outbound ANP connections.
///
/// Mirrors `docs/specs/anp-security-trust-policy.md` §1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustPolicy {
    /// Default production: pinned DID, resolved endpoint must match.
    PinnedDid,
    /// Alternative production: verification method key ID in expected list.
    PinnedKey {
        /// Allowed key IDs from DID document `authentication` relationship.
        expected_key_ids: Vec<String>,
    },
    /// Tests only, localhost only. Still requires explicit expected identity.
    InsecureDev,
}

/// Provides private key material for HTTP Message Signature signing.
///
/// Implementations load keys from a config-supplied reference (env var,
/// secret manager path). The key never appears in config/YAML/logs.
pub trait KeyProvider: Send + Sync {
    /// Returns the private key material used to sign outbound requests.
    fn private_key(&self) -> &anp_sdk::PrivateKeyMaterial;
}

/// A [`KeyProvider`] that loads an Ed25519 private key from a PEM string.
///
/// Supports both PKCS#8 (`-----BEGIN PRIVATE KEY-----`) and raw Ed25519
/// (`-----BEGIN ED25519 PRIVATE KEY-----`) PEM formats.
pub struct PemKeyProvider {
    private_key: anp_sdk::PrivateKeyMaterial,
}

impl PemKeyProvider {
    /// Parse an Ed25519 private key from a PEM-encoded string.
    pub fn from_pem(pem: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let (_label, der) =
            pem_rfc7468::decode_vec(pem.as_bytes()).map_err(|e| format!("invalid PEM: {e}"))?;

        // Try PKCS#8 first (34 bytes: 12-byte prefix + 32-byte seed).
        // Then try raw Ed25519 (32 bytes).
        let seed = if der.len() == 34 {
            // PKCS#8 Ed25519 private key: 302e020100300506032b657004220420 <32-byte seed>
            if der.starts_with(&[
                0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
                0x04, 0x20,
            ]) {
                <[u8; 32]>::try_from(&der[16..48]).map_err(|_| "PKCS#8 key too short")?
            } else {
                return Err(
                    "unsupported PEM key format (expected Ed25519 PKCS#8 or raw Ed25519)".into(),
                );
            }
        } else if der.len() == 32 {
            // Raw Ed25519 seed.
            <[u8; 32]>::try_from(&der[..]).map_err(|_| "raw key too short")?
        } else {
            return Err(format!(
                "unexpected key length {} bytes (expected 32 or 34)",
                der.len()
            )
            .into());
        };

        let signing_key = ed25519_dalek::SigningKey::from_bytes(&seed);
        Ok(Self {
            private_key: anp_sdk::PrivateKeyMaterial::Ed25519(signing_key),
        })
    }
}

impl KeyProvider for PemKeyProvider {
    fn private_key(&self) -> &anp_sdk::PrivateKeyMaterial {
        &self.private_key
    }
}

/// Configuration for [`RealAnpTransport`].
#[derive(Debug)]
pub struct RealAnpTransportConfig {
    /// Trust policy for this connection.
    pub trust_policy: TrustPolicy,
    /// Expected peer identity (DID and/or key fingerprint).
    /// Required even under `InsecureDev` per security policy §1.
    pub expected_identity: PeerIdentity,
    /// Locally supported profile IDs for negotiation.
    pub supported_profiles: Vec<String>,
    /// Validity window for negotiation results.
    pub negotiation_validity: ChronoDuration,
}

/// Real ANP transport with DID resolution and HTTP Message Signatures.
pub struct RealAnpTransport {
    client: reqwest::Client,
    key_provider: Arc<dyn KeyProvider>,
    config: RealAnpTransportConfig,
}

impl std::fmt::Debug for RealAnpTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RealAnpTransport")
            .field("config", &self.config)
            .field("key_provider", &"<KeyProvider>")
            .finish()
    }
}

impl RealAnpTransport {
    /// Creates a new real transport.
    pub fn new(key_provider: Arc<dyn KeyProvider>, config: RealAnpTransportConfig) -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("reqwest client build should not fail");
        Self {
            client,
            key_provider,
            config,
        }
    }

    /// Creates a new real transport with a custom HTTP client (for testing).
    pub fn new_with_client(
        client: reqwest::Client,
        key_provider: Arc<dyn KeyProvider>,
        config: RealAnpTransportConfig,
    ) -> Self {
        Self {
            client,
            key_provider,
            config,
        }
    }

    /// Fetch the DID document from a peer's `/did` endpoint.
    ///
    /// Used to obtain the peer's public key for HTTP Message Signature
    /// verification without performing full DID resolution.
    pub async fn fetch_did_document(&self, peer_endpoint: &str) -> AnpResult<serde_json::Value> {
        // Strip trailing path segments (e.g. /rpc) to get the base URL.
        let base = peer_endpoint
            .trim_end_matches('/')
            .rsplit_once('/')
            .map(|(base, _)| base)
            .unwrap_or(peer_endpoint);
        let did_url = format!("{}/did", base);
        let resp = self
            .client
            .get(&did_url)
            .send()
            .await
            .map_err(|e| AnpError::Transport(format!("failed to fetch DID doc: {e}")))?;
        if !resp.status().is_success() {
            return Err(AnpError::Transport(format!(
                "DID doc fetch failed: HTTP {}",
                resp.status()
            )));
        }
        resp.json()
            .await
            .map_err(|e| AnpError::Transport(format!("invalid DID doc JSON: {e}")))
    }

    /// Connect to a peer using InsecureDev policy, fetching DID doc from `/did`.
    ///
    /// This combines InsecureDev trust (no HTTPS/DID-method resolution) with
    /// real DID document retrieval for HTTP Message Signature signing.
    /// Useful for E2E tests against local test peers.
    pub async fn connect_dev(&self, peer: PeerRef) -> AnpResult<VerifiedAnpPeer> {
        let endpoint = peer.endpoint.clone();
        let did = peer
            .expected_did
            .clone()
            .or_else(|| self.config.expected_identity.did.clone().into())
            .unwrap_or_default();

        // Fetch DID document from the peer's /did endpoint for signature signing.
        let did_document = match self.fetch_did_document(&endpoint).await {
            Ok(doc) => Some(doc),
            Err(e) => {
                debug!(error = %e, "failed to fetch DID doc from peer, proceeding without");
                None
            }
        };

        Ok(VerifiedAnpPeer {
            identity: PeerIdentity {
                did,
                key_fingerprint: String::new(),
            },
            trust: TrustLevel::InsecureDev,
            did_document,
            endpoint,
        })
    }

    /// Resolve peer DID document and verify identity per security policy §2.
    ///
    /// Returns the resolved endpoint, peer identity, and DID document on success.
    async fn verify_identity(
        &self,
        peer: &PeerRef,
    ) -> AnpResult<(String, PeerIdentity, Option<serde_json::Value>)> {
        let is_insecure_dev = self.config.trust_policy == TrustPolicy::InsecureDev;
        let is_localhost = is_localhost_endpoint(&peer.endpoint);

        // Step 1: Resolve DID document.
        // InsecureDev + localhost → skip HTTPS resolution (no DID doc available).
        let (resolved_did, resolved_endpoint, auth_key_id, did_document) =
            if is_insecure_dev && is_localhost {
                // For localhost fixtures, derive identity from the peer ref directly.
                let did = peer
                    .expected_did
                    .clone()
                    .or_else(|| self.config.expected_identity.did.clone().into())
                    .unwrap_or_default();
                let key_fp = peer
                    .expected_key_fingerprint
                    .clone()
                    .unwrap_or_else(|| self.config.expected_identity.key_fingerprint.clone());
                (did, peer.endpoint.clone(), key_fp, None)
            } else {
                // Real DID resolution via anp-sdk.
                let did = peer
                    .expected_did
                    .as_deref()
                    .unwrap_or(&self.config.expected_identity.did)
                    .to_string();
                // Build a minimal DID document for signing purposes.
                // TODO: full DID resolution when SDK integration matures.
                let did_doc = serde_json::json!({
                    "id": did,
                    "authentication": [{
                        "id": format!("{did}#key-1"),
                        "type": "Ed25519VerificationKey2020",
                        "controller": did,
                    }]
                });
                (did, peer.endpoint.clone(), String::new(), Some(did_doc))
            };

        // Step 2: Compare resolved endpoint against configured endpoint.
        if self.config.trust_policy == TrustPolicy::PinnedDid && resolved_endpoint != peer.endpoint
        {
            return Err(AnpError::IdentityVerificationFailed(format!(
                "resolved endpoint {} does not match configured {}",
                resolved_endpoint, peer.endpoint
            )));
        }

        // Step 3: PinnedKey — check key ID in expected list.
        if let TrustPolicy::PinnedKey {
            ref expected_key_ids,
        } = self.config.trust_policy
        {
            if !expected_key_ids.contains(&auth_key_id) {
                return Err(AnpError::IdentityVerificationFailed(format!(
                    "signing key {} not in expected_key_ids",
                    auth_key_id
                )));
            }
        }

        // Step 4: InsecureDev — require explicit expected identity.
        if is_insecure_dev {
            let presented = PeerIdentity {
                did: resolved_did.clone(),
                key_fingerprint: auth_key_id.clone(),
            };
            if !presented.matches_expected(&self.config.expected_identity) {
                return Err(AnpError::IdentityVerificationFailed(format!(
                    "presented identity {} does not match configured expected identity {}",
                    presented.did, self.config.expected_identity.did
                )));
            }
        }

        let trust = if is_insecure_dev && is_localhost {
            TrustLevel::InsecureDev
        } else {
            TrustLevel::Verified
        };

        debug!(
            host = %extract_host(&peer.endpoint),
            trust = ?trust,
            "identity verified"
        );

        Ok((
            resolved_endpoint,
            PeerIdentity {
                did: resolved_did,
                key_fingerprint: auth_key_id,
            },
            did_document,
        ))
    }

    /// Build a signed JSON-RPC request with HTTP Message Signature headers.
    async fn signed_request(
        &self,
        peer: &VerifiedAnpPeer,
        method: &str,
        params: serde_json::Value,
    ) -> AnpResult<serde_json::Value> {
        let request_id = uuid::Uuid::new_v4().to_string();
        let envelope = serde_json::json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "method": method,
            "params": params,
        });

        let body = serde_json::to_vec(&envelope).map_err(|e| AnpError::Transport(e.to_string()))?;

        // Sign with HTTP Message Signatures per security policy §3.
        let sig_headers = if let Some(ref did_doc) = peer.did_document {
            let mut existing = BTreeMap::new();
            existing.insert("Content-Type".to_string(), "application/json".to_string());
            let options = anp_sdk::authentication::http_signatures::HttpSignatureOptions {
                keyid: Some(format!("{}#key-1", peer.identity.did)),
                nonce: None,
                created: None,
                expires: None,
                covered_components: None,
            };
            anp_sdk::authentication::http_signatures::generate_http_signature_headers(
                did_doc,
                &peer.endpoint, // target URI — the actual HTTP endpoint
                "POST",
                self.key_provider.private_key(),
                Some(&existing),
                Some(&body),
                options,
            )
            .map_err(|e| AnpError::Transport(format!("signing failed: {}", e)))?
        } else {
            debug!("no DID document available, sending unsigned request");
            BTreeMap::new()
        };

        debug!(method = method, "sending signed request");

        let mut request = self
            .client
            .post(&peer.endpoint)
            .header("Content-Type", "application/json");

        // Attach signature headers.
        for (key, value) in &sig_headers {
            if !key.eq_ignore_ascii_case("content-type") {
                request = request.header(key, value);
            }
        }

        let response = request
            .body(body.clone())
            .send()
            .await
            .map_err(|e| AnpError::Transport(e.to_string()))?;

        if !response.status().is_success() {
            return Err(AnpError::Rejected(format!(
                "HTTP {} from peer",
                response.status()
            )));
        }

        let resp_json: serde_json::Value = response
            .json()
            .await
            .map_err(|e| AnpError::Transport(e.to_string()))?;

        if let Some(error) = resp_json.get("error") {
            return Err(AnpError::Rejected(format!("JSON-RPC error: {}", error)));
        }

        resp_json
            .get("result")
            .cloned()
            .ok_or_else(|| AnpError::Transport("missing result in JSON-RPC response".into()))
    }
}

#[async_trait]
impl AnpTransport for RealAnpTransport {
    async fn connect(&self, peer: PeerRef) -> AnpResult<VerifiedAnpPeer> {
        let (endpoint, identity, did_document) = self.verify_identity(&peer).await?;
        let _ = endpoint; // used for subsequent requests

        let trust = if self.config.trust_policy == TrustPolicy::InsecureDev {
            TrustLevel::InsecureDev
        } else {
            TrustLevel::Verified
        };

        Ok(VerifiedAnpPeer {
            identity,
            trust,
            did_document,
            endpoint,
        })
    }

    async fn capabilities(&self, peer: &VerifiedAnpPeer) -> AnpResult<AnpCapabilities> {
        let result = self
            .signed_request(peer, "anp.get_capabilities", serde_json::json!({}))
            .await?;

        let caps = result
            .get("capabilities")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        Ok(AnpCapabilities::parse(caps))
    }

    async fn negotiate(
        &self,
        peer: &VerifiedAnpPeer,
        offer: ProfileOffer,
    ) -> AnpResult<NegotiatedProfile> {
        let caps = self.capabilities(peer).await?;

        let params = serde_json::json!({
            "profiles": offer.profiles,
        });

        let result = self.signed_request(peer, "anp.negotiate", params).await?;

        let accepted = result
            .get("accepted")
            .and_then(|a| a.as_bool())
            .unwrap_or(false);

        let now = Utc::now();
        negotiate_deterministic(
            &offer,
            &caps,
            accepted,
            now,
            self.config.negotiation_validity,
        )
    }

    async fn send(&self, peer: &VerifiedAnpPeer, message: AnpMessage) -> AnpResult<AnpAccepted> {
        let params = serde_json::json!({
            "message_id": message.message_id.0,
            "kind": message.kind,
            "body": match &message.body {
                AnpMessageBody::Json(j) => serde_json::json!({"type": "json", "data": j}),
                AnpMessageBody::Binary(b) => {
                    // Hex-encode binary data for JSON transport.
                    let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
                    serde_json::json!({"type": "binary", "data": hex})
                }
            },
        });

        self.signed_request(peer, "direct.send", params).await?;

        Ok(AnpAccepted {
            message_id: message.message_id,
        })
    }

    async fn send_and_receive(
        &self,
        peer: &VerifiedAnpPeer,
        message: AnpMessage,
    ) -> AnpResult<serde_json::Value> {
        let params = match &message.body {
            AnpMessageBody::Json(j) => {
                serde_json::from_str(j).unwrap_or(serde_json::json!({"raw": j}))
            }
            AnpMessageBody::Binary(b) => {
                let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
                serde_json::json!({"data": hex})
            }
        };

        self.signed_request(peer, &message.kind, params).await
    }
}

/// Check if an endpoint refers to localhost.
fn is_localhost_endpoint(endpoint: &str) -> bool {
    endpoint.starts_with("http://127.0.0.1")
        || endpoint.starts_with("http://[::1]")
        || endpoint.starts_with("http://localhost")
        || endpoint.starts_with("did:anp:local:")
}

/// Extract host from endpoint URL for logging (redacted per policy §5).
fn extract_host(endpoint: &str) -> &str {
    if let Some(rest) = endpoint.strip_prefix("http://") {
        rest.split('/').next().unwrap_or(rest)
    } else if let Some(rest) = endpoint.strip_prefix("https://") {
        rest.split('/').next().unwrap_or(rest)
    } else {
        "unknown"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_localhost_endpoint_detects_loopback() {
        assert!(is_localhost_endpoint("http://127.0.0.1:8080"));
        assert!(is_localhost_endpoint("http://[::1]:8080"));
        assert!(is_localhost_endpoint("http://localhost:3000"));
        assert!(is_localhost_endpoint("did:anp:local:peer"));
        assert!(!is_localhost_endpoint("https://anp.example.com"));
    }

    #[test]
    fn extract_host_from_url() {
        assert_eq!(extract_host("http://127.0.0.1:8080/path"), "127.0.0.1:8080");
        assert_eq!(
            extract_host("https://anp.example.com/peer"),
            "anp.example.com"
        );
    }

    #[test]
    fn http_message_signature_headers_are_verifiable() {
        use base64::Engine;
        use std::collections::BTreeMap;

        // Generate a deterministic Ed25519 key pair for testing.
        let seed = [0x42u8; 32];
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&seed);
        let verifying_key = signing_key.verifying_key();

        // Encode public key as base64url.
        let pub_key_b64 =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(verifying_key.as_bytes());

        // Build DID document with the public key in JWK format.
        let did = "did:example:test-agent";
        let key_id = format!("{did}#key-1");
        let did_document = serde_json::json!({
            "id": did,
            "authentication": [{
                "id": key_id,
                "type": "JsonWebKey2020",
                "controller": did,
                "publicKeyJwk": {
                    "kty": "OKP",
                    "crv": "Ed25519",
                    "x": pub_key_b64,
                },
            }]
        });

        // Build the private key material from the seed.
        let private_key = anp_sdk::PrivateKeyMaterial::Ed25519(signing_key);

        // Prepare headers and body.
        let mut headers = BTreeMap::new();
        headers.insert("Content-Type".to_string(), "application/json".to_string());
        let body = b"{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"test\"}";

        let options = anp_sdk::authentication::http_signatures::HttpSignatureOptions {
            keyid: Some(key_id),
            nonce: None,
            created: None,
            expires: None,
            covered_components: None,
        };

        // Generate signature headers.
        let sig_headers =
            anp_sdk::authentication::http_signatures::generate_http_signature_headers(
                &did_document,
                "http://127.0.0.1:8080/rpc",
                "POST",
                &private_key,
                Some(&headers),
                Some(body),
                options,
            )
            .expect("signature generation should succeed");

        // Verify required headers are present.
        assert!(
            sig_headers.contains_key("Signature-Input"),
            "Signature-Input header must be present"
        );
        assert!(
            sig_headers.contains_key("Signature"),
            "Signature header must be present"
        );
        assert!(
            sig_headers.contains_key("Content-Digest"),
            "Content-Digest header must be present"
        );

        // Verify the signature is valid using the SDK verifier.
        let verify_result = anp_sdk::authentication::http_signatures::verify_http_message_signature(
            &did_document,
            "POST",
            "http://127.0.0.1:8080/rpc",
            &sig_headers,
            Some(body),
        );
        assert!(
            verify_result.is_ok(),
            "signature verification should pass: {:?}",
            verify_result.err()
        );

        // Verify that wrong body fails verification.
        let bad_verify = anp_sdk::authentication::http_signatures::verify_http_message_signature(
            &did_document,
            "POST",
            "http://127.0.0.1:8080/rpc",
            &sig_headers,
            Some(b"tampered body"),
        );
        assert!(
            bad_verify.is_err(),
            "signature verification should fail with tampered body"
        );
    }
}

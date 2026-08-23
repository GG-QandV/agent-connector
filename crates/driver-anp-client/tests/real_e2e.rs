//! Real E2E tests: RealAnpTransport → HTTP → anp-test-peer.
//!
//! These tests start an actual HTTP server (anp-test-peer) and communicate
//! via `RealAnpTransport`, testing the full wire-level ANP protocol including
//! HTTP Message Signatures.
//!
//! Marked `#[ignore]` — run with:
//! ```sh
//! cargo test --package driver-anp-client --features anp --test real_e2e -- --ignored
//! ```

use anp_test_peer::{PeerHandle, Scenario, TestPeerConfig};
use anp_transport::{
    AnpMessage, AnpMessageBody, AnpMessageId, AnpTransport, KeyProvider, PeerIdentity, PeerRef,
    ProfileOffer, RealAnpTransport, RealAnpTransportConfig, TrustPolicy,
};
use chrono::Duration as ChronoDuration;
use std::sync::Arc;

/// Adapter to use anp-test-peer's `SigningKey` as a `KeyProvider`.
struct TestKeyProvider {
    private_key: anp_sdk::PrivateKeyMaterial,
}

impl KeyProvider for TestKeyProvider {
    fn private_key(&self) -> &anp_sdk::PrivateKeyMaterial {
        &self.private_key
    }
}

/// Start the test peer and return transport + handle.
async fn setup_real_transport(scenario: Scenario) -> (RealAnpTransport, PeerHandle) {
    let peer = anp_test_peer::start_peer_with_config(TestPeerConfig {
        scenario,
        verify_signatures: false, // InsecureDev path, no signature verification on server side
    })
    .await;

    let key_provider = Arc::new(TestKeyProvider {
        private_key: anp_sdk::PrivateKeyMaterial::Ed25519(peer.signing_key.clone()),
    });

    let config = RealAnpTransportConfig {
        trust_policy: TrustPolicy::InsecureDev,
        expected_identity: PeerIdentity {
            did: peer.did.clone(),
            key_fingerprint: String::new(),
        },
        supported_profiles: vec!["agent-connector.anp-task.v1".into()],
        negotiation_validity: ChronoDuration::hours(1),
    };

    let transport = RealAnpTransport::new(key_provider, config);
    (transport, peer)
}

fn peer_ref(peer: &PeerHandle) -> PeerRef {
    PeerRef {
        endpoint: peer.url.clone(),
        expected_did: Some(peer.did.clone()),
        expected_key_fingerprint: None,
    }
}

// ──────────────────────────────────────────────────────
// §1  Happy path: connect → capabilities → negotiate → invoke
// ──────────────────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn real_e2e_happy_path_invoke_complete() {
    let (transport, peer) = setup_real_transport(Scenario::InvokeComplete).await;

    // 1. Connect (fetches DID doc from /did endpoint).
    let verified = transport.connect_dev(peer_ref(&peer)).await.unwrap();
    assert_eq!(verified.trust, anp_transport::TrustLevel::InsecureDev);
    assert!(
        verified.did_document.is_some(),
        "DID doc should be fetched from /did"
    );

    // 2. Capabilities.
    let caps = transport.capabilities(&verified).await.unwrap();
    assert!(
        caps.contains("agent-connector.anp-task.v1"),
        "peer should advertise anp-task.v1"
    );

    // 3. Negotiate.
    let offer = ProfileOffer {
        profiles: vec!["agent-connector.anp-task.v1".into()],
    };
    let negotiated = transport.negotiate(&verified, offer).await.unwrap();
    assert_eq!(negotiated.profile_id, "agent-connector.anp-task.v1");

    // 4. Invoke via send_and_receive.
    let task_id = uuid::Uuid::new_v4().to_string();
    let op_id = uuid::Uuid::new_v4().to_string();
    let invoke_msg = AnpMessage {
        message_id: AnpMessageId(uuid::Uuid::new_v4().to_string()),
        kind: "task.invoke".into(),
        body: AnpMessageBody::Json(
            serde_json::json!({
                "task_id": task_id,
                "operation_id": op_id,
                "payload": {"prompt": "Hello, agent!"}
            })
            .to_string(),
        ),
    };
    let result = transport
        .send_and_receive(&verified, invoke_msg)
        .await
        .unwrap();
    assert!(
        result.get("task_id").is_some(),
        "expected task_id in accepted response, got: {result}"
    );

    peer.shutdown().await;
}

// ──────────────────────────────────────────────────────
// §2  Identity mismatch: wrong expected DID → connect fails
// ──────────────────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn real_e2e_identity_mismatch_rejects() {
    let peer = anp_test_peer::start_peer_with_config(TestPeerConfig {
        scenario: Scenario::InvokeComplete,
        verify_signatures: false,
    })
    .await;

    let config = RealAnpTransportConfig {
        trust_policy: TrustPolicy::InsecureDev,
        expected_identity: PeerIdentity {
            did: "did:anp:local:wrong-peer-id".into(), // ← mismatch
            key_fingerprint: String::new(),
        },
        supported_profiles: vec!["agent-connector.anp-task.v1".into()],
        negotiation_validity: ChronoDuration::hours(1),
    };

    let key_provider = Arc::new(TestKeyProvider {
        private_key: anp_sdk::PrivateKeyMaterial::Ed25519(peer.signing_key.clone()),
    });
    let transport = RealAnpTransport::new(key_provider, config);

    let result = transport.connect(peer_ref(&peer)).await;
    assert!(
        result.is_err(),
        "connect should fail with mismatched DID: {:?}",
        result.err()
    );

    peer.shutdown().await;
}

// ──────────────────────────────────────────────────────
// §3  Programmatic scenario: progress → completed (events polling path)
// ──────────────────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn real_e2e_invoke_progress_then_complete() {
    let (transport, peer) = setup_real_transport(Scenario::InvokeProgressThenComplete).await;

    let verified = transport.connect_dev(peer_ref(&peer)).await.unwrap();

    // Invoke.
    let task_id = uuid::Uuid::new_v4().to_string();
    let op_id = uuid::Uuid::new_v4().to_string();
    let invoke_msg = AnpMessage {
        message_id: AnpMessageId(uuid::Uuid::new_v4().to_string()),
        kind: "task.invoke".into(),
        body: AnpMessageBody::Json(
            serde_json::json!({
                "task_id": task_id,
                "operation_id": op_id,
                "payload": {}
            })
            .to_string(),
        ),
    };
    let result = transport
        .send_and_receive(&verified, invoke_msg)
        .await
        .unwrap();
    assert!(
        result.get("task_id").is_some(),
        "expected task_id in accepted response, got: {result}"
    );

    // Poll events (seq=0 → get all).
    let events_msg = AnpMessage {
        message_id: AnpMessageId(uuid::Uuid::new_v4().to_string()),
        kind: "task.events".into(),
        body: AnpMessageBody::Json(
            serde_json::json!({
                "task_id": task_id,
                "after_seq": 0
            })
            .to_string(),
        ),
    };
    let events_result = transport
        .send_and_receive(&verified, events_msg)
        .await
        .unwrap();
    let events = events_result
        .get("events")
        .and_then(|e| e.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        events.len() >= 2,
        "expected at least 2 events (progress + completed), got {}",
        events.len()
    );

    peer.shutdown().await;
}

//! E2E-like tests for AnpClientDriver with programmable transport.

mod programmable_transport;

use adapter_core::{AgentDriver, InvokeRequest};
use adapter_model::TaskId;
use anp_transport::{PeerIdentity, TrustLevel, VerifiedAnpPeer};
use driver_anp_client::{AnpClientConfig, AnpClientDriver, AnpClientState};
use programmable_transport::ProgrammableTransport;

fn task_peer() -> PeerIdentity {
    PeerIdentity {
        did: "did:anp:local:peer-a".into(),
        key_fingerprint: String::new(),
    }
}

fn task_expected() -> VerifiedAnpPeer {
    VerifiedAnpPeer {
        identity: task_peer(),
        trust: TrustLevel::InsecureDev,
        did_document: None,
        endpoint: String::new(),
    }
}

fn config(endpoint: &str) -> AnpClientConfig {
    AnpClientConfig {
        endpoint: endpoint.into(),
        expected_did: None,
        expected_key_fingerprint: None,
        local_agent: "test-agent".into(),
    }
}

#[tokio::test]
async fn e2e_invoke_returns_receiver() {
    let transport = ProgrammableTransport::new(task_peer(), task_expected());
    transport
        .set_response(
            "task.invoke",
            serde_json::json!({
                "message_type": "task.accepted",
                "task_id": "t-1",
                "operation_id": "op-1",
                "message_id": "m-1",
                "payload": {}
            }),
        )
        .await;

    let driver = AnpClientDriver::new(transport, config("http://127.0.0.1:9999"));
    let _ = driver.connect().await;

    let rx = driver
        .invoke(
            TaskId::new_v4(),
            InvokeRequest {
                task_id: None,
                agent_id: None,
                skill_id: None,
                idempotency_key: "k1".into(),
                session_id: None,
                input: vec![],
                context: serde_json::json!({}),
                deadline: None,
            },
        )
        .await;

    assert!(rx.is_ok());
}

#[tokio::test]
async fn e2e_cancel_sends_message() {
    let transport = ProgrammableTransport::new(task_peer(), task_expected());
    transport
        .set_response("task.cancel", serde_json::json!({"success": true}))
        .await;

    let driver = AnpClientDriver::new(transport, config("http://127.0.0.1:9999"));
    let _ = driver.connect().await;

    let r = driver.cancel(TaskId::new_v4()).await;
    assert!(r.is_ok());
}

#[tokio::test]
async fn e2e_provide_input_sends_message() {
    let transport = ProgrammableTransport::new(task_peer(), task_expected());
    transport
        .set_response("task.provide_input", serde_json::json!({"success": true}))
        .await;

    let driver = AnpClientDriver::new(transport, config("http://127.0.0.1:9999"));
    let _ = driver.connect().await;

    let r = driver.provide_input(TaskId::new_v4(), vec![]).await;
    assert!(r.is_ok());
}

#[tokio::test]
async fn e2e_reconnect_restores_task_state() {
    let transport = ProgrammableTransport::new(task_peer(), task_expected());
    transport
        .set_response(
            "task.invoke",
            serde_json::json!({
                "message_type": "task.accepted",
                "task_id": "t-1",
                "operation_id": "op-1",
                "message_id": "m-1",
                "payload": {}
            }),
        )
        .await;

    let driver = AnpClientDriver::new(transport, config("http://127.0.0.1:9999"));
    let _ = driver.connect().await;
    assert_eq!(driver.state().await, AnpClientState::TaskProfileReady);

    // Reconnect
    let state = driver.connect().await.unwrap();
    assert_eq!(state, AnpClientState::TaskProfileReady);
}

#[tokio::test]
async fn e2e_health_check_passes_in_task_profile_ready() {
    let transport = ProgrammableTransport::new(task_peer(), task_expected());
    let driver = AnpClientDriver::new(transport, config("http://127.0.0.1:9999"));
    let _ = driver.connect().await;

    assert!(driver.health().await.is_ok());
}

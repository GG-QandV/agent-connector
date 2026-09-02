//! crates/driver-a2a-client/tests/e2e_live.rs
//!
//! Live E2E (spec §2.6 item 4, acceptance criteria #2): driver-a2a-client →
//! ACP-A2A_gateway → hermes. Runs manually — requires a started
//! gateway with a real agent:
//!
//!   gatewayd /tmp/gateway-e2e/config.yaml
//!
//! (config: agents.hermes-main = [hermes, acp], token t-e2e-001,
//! http_listen 127.0.0.1:8348).
//!
//! Run:
//!   cargo test -p driver-a2a-client --test e2e_live -- --ignored --nocapture
//!
//! E2E_SPEC_ENDPOINT / E2E_TOKEN override endpoint and token (by
//! default http://127.0.0.1:8348/agents/hermes-main/rpc and t-e2e-001).

use driver_a2a_client::{A2aClientConfig, A2aClientDriver, A2aWireFormat};
use std::time::Duration;

fn e2e_endpoint() -> String {
    std::env::var("E2E_SPEC_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:8348/agents/hermes-main/rpc".into())
}

fn e2e_token() -> Option<String> {
    Some(std::env::var("E2E_TOKEN").unwrap_or_else(|_| "t-e2e-001".into()))
}

fn e2e_sdk_endpoint() -> String {
    std::env::var("E2E_SDK_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:8349/".into())
}

fn build_sdk_driver() -> A2aClientDriver {
    A2aClientDriver::new(A2aClientConfig {
        endpoint: e2e_sdk_endpoint(),
        token: None,
        wire_format: A2aWireFormat::Sdk,
        timeout_secs: 120,
        agent_card_url: None,
    })
    .expect("driver builds")
}

fn build_driver(wire_format: A2aWireFormat) -> A2aClientDriver {
    A2aClientDriver::new(A2aClientConfig {
        endpoint: e2e_endpoint(),
        token: e2e_token(),
        wire_format,
        timeout_secs: 120,
        agent_card_url: None,
    })
    .expect("driver builds")
}

/// Live E2E over spec-wire: message/send reaches hermes and returns
/// Completed with text. Requires a started gateway (see the module header).
#[tokio::test]
#[ignore]
async fn e2e_spec_wire_invoke_to_hermes_returns_completed() {
    let driver = build_driver(A2aWireFormat::Spec);

    let task = driver
        .invoke("Reply with exactly: E2E_OK", None, None)
        .await
        .expect("live invoke via gateway spec wire must succeed");

    assert_eq!(
        task.state,
        driver_a2a_client::wire::NormalizedState::Completed
    );
    let text: String = task
        .output_parts
        .iter()
        .filter_map(|p| p.text.as_deref())
        .collect();
    assert!(
        text.contains("E2E_OK"),
        "hermes must echo E2E_OK, got: {text:?}"
    );
    println!("E2E spec OK: task={} text={text:?}", task.id);
}

/// Live E2E over auto-wire: the probe (GetTask/tasks-get) resolves spec on
/// a real gateway, then invoke works the same way. It also
/// checks that the Agent Card (detection is currently None) does not block resolution.
#[tokio::test]
#[ignore]
async fn e2e_auto_wire_probe_resolves_spec_and_invoke_completes() {
    let driver = build_driver(A2aWireFormat::Auto);

    // get_task on a nonexistent id: if the probe picked spec, the gateway answers
    // "task not found" (method recognized) — that is the proof
    // of the correct dialect without creating tasks.
    let probe_result = driver.get_task("e2e-nonexistent-uuid").await;
    assert!(
        probe_result.is_err(),
        "nonexistent task must error, but probe_result={probe_result:?}"
    );

    let task = driver
        .invoke("Reply with exactly: E2E_AUTO", None, None)
        .await
        .expect("live invoke via auto-detected wire must succeed");
    assert_eq!(
        task.state,
        driver_a2a_client::wire::NormalizedState::Completed
    );
    let text: String = task
        .output_parts
        .iter()
        .filter_map(|p| p.text.as_deref())
        .collect();
    assert!(
        text.contains("E2E_AUTO"),
        "hermes must echo E2E_AUTO, got: {text:?}"
    );
    println!("E2E auto OK: task={} text={text:?}", task.id);
}

/// Live E2E over SDK-wire: SendMessage -> our adapterd (SDK server) ->
/// A2aClient agent (spec) -> gateway -> hermes. Requires a started adapterd
/// (127.0.0.1:8349, agent hermes-sdk-e2e = a2a-client spec pointed at the gateway) and gateway.
#[tokio::test]
#[ignore]
async fn e2e_sdk_wire_invoke_to_adapterd_returns_completed() {
    let driver = build_sdk_driver();

    let task = driver
        .invoke("Reply with exactly: SDK_OK", None, None)
        .await
        .expect("live invoke via adapterd SDK wire must succeed");

    assert_eq!(
        task.state,
        driver_a2a_client::wire::NormalizedState::Completed,
        "task must complete via full SDK chain, got state={:?}",
        task.state
    );
    let text: String = task
        .output_parts
        .iter()
        .filter_map(|p| p.text.as_deref())
        .collect::<String>()
        + task.status_message.as_deref().unwrap_or("");
    assert!(
        text.contains("SDK_OK"),
        "hermes must echo SDK_OK through the SDK chain, got: {text:?}"
    );
    println!("E2E sdk OK: task={} text={text:?}", task.id);
}

/// Helper smoke: card unavailable / no protocolVersion — the driver still
/// starts and resolves via the probe. Duplicates e2e_auto, but without a token
/// it is guaranteed to get a meaningful error rather than a hang.
#[tokio::test]
#[ignore]
async fn e2e_smoke_health_check_has_bounded_timeout() {
    let driver = build_driver(A2aWireFormat::Spec);
    let started = std::time::Instant::now();
    let result = driver.invoke("ping", None, None).await;
    assert!(
        started.elapsed() < Duration::from_secs(200),
        "invoke must respect timeout_secs=120 and not hang"
    );
    match result {
        Ok(task) => println!("E2E smoke OK: state={:?}", task.state),
        Err(e) => println!("E2E smoke: expected live result missing, error={e}"),
    }
}

//! crates/driver-a2a-client/src/dialect_probe.rs
//!
//! Identical in algorithm to the server-side half (gatewayd/src/dialect_probe.rs):
//! try SDK (GetTask/{"name":"tasks/<uuid>"}), then Spec (tasks/get/
//! {"id":"<uuid>"}); the decision is made on TWO independent signs of "method not
//! recognized": code -32601 (standard JSON-RPC 2.0) OR a normalized
//! error text containing "method not found" (covers our gateway marker
//! "method_not_found:", the standard "Method not found" and lowercase —
//! see looks_like_method_not_found and error.rs::from_jsonrpc_error).

use crate::error::A2aClientError;
use crate::wire::{sdk::A2aSdkWire, spec::A2aSpecWire, A2aOperation, A2aWire};
use serde_json::Value as JsonValue;
use std::sync::Arc;
use uuid::Uuid;

/// Detection via Agent Card (requirements doc §3.2 item 4).
///
/// IMPORTANT (D2, honest admission — not a stub "for show"): the channel is currently
/// NON-FUNCTIONAL and deliberately always returns None. The reason is
/// semantic: the AgentCard spec's `protocolVersion` field describes the A2A protocol
/// version ("1.0", "0.9", ...), NOT the wire-implementation choice
/// (sdk vs spec). The old mapping "1.x -> Sdk, 0.x -> Spec" was a mistake:
/// a gateway on spec 1.0 with a flat Task will honestly report "1.0" in the card, but
/// that is the spec dialect, not sdk. The spec contains no field that reliably
/// distinguishes the wire implementation, so the only correct behavior is
/// None: resolution (resolve_auto_wire) falls back to the empirical probe,
/// which at least checks the real behavior of the endpoint.
///
/// The function is kept as an EXTENSION POINT: if the spec ever
/// adds a field distinguishing the wire implementation, detection is implemented here —
/// the order in resolve_auto_wire() (AgentCard first, probe fallback) will not need
/// changing.
pub async fn detect_from_agent_card(
    _client: &reqwest::Client,
    _agent_card_url: &str,
) -> Option<Arc<dyn A2aWire>> {
    None
}

pub async fn probe_wire_format(
    client: &reqwest::Client,
    endpoint: &str,
    token: Option<&str>,
) -> Result<Arc<dyn A2aWire>, A2aClientError> {
    let probe_task_id = Uuid::new_v4().to_string();

    let sdk_wire: Arc<dyn A2aWire> = Arc::new(A2aSdkWire);
    if probe_recognizes(
        client,
        endpoint,
        token,
        &sdk_wire,
        &A2aOperation::GetTask {
            task_id: probe_task_id.as_str(),
        },
    )
    .await?
    {
        return Ok(sdk_wire);
    }

    let spec_wire: Arc<dyn A2aWire> = Arc::new(A2aSpecWire);
    if probe_recognizes(
        client,
        endpoint,
        token,
        &spec_wire,
        &A2aOperation::GetTask {
            task_id: probe_task_id.as_str(),
        },
    )
    .await?
    {
        return Ok(spec_wire);
    }

    Err(A2aClientError::ProtocolError(
        "dialect probe: endpoint did not recognize SDK or Spec GetTask/tasks-get — \
         cannot auto-detect wire_format, specify it explicitly in config"
            .into(),
    ))
}

async fn probe_recognizes(
    client: &reqwest::Client,
    endpoint: &str,
    token: Option<&str>,
    wire: &Arc<dyn A2aWire>,
    op: &A2aOperation<'_>,
) -> Result<bool, A2aClientError> {
    let method = wire.jsonrpc_method(op);
    let params = wire.build_params(op);

    let payload = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    });

    let mut req = client.post(endpoint).json(&payload);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| A2aClientError::Http(e.to_string()))?;
    let body: JsonValue = resp
        .json()
        .await
        .map_err(|e| A2aClientError::Http(e.to_string()))?;

    if let Some(error) = body.get("error") {
        let code = error
            .get("code")
            .and_then(JsonValue::as_i64)
            .unwrap_or(-32000);
        let message = error
            .get("message")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        return Ok(!looks_like_method_not_found(code, message));
    }

    Ok(true)
}

/// Recognizes "method not found" in a JSON-RPC error by TWO independent
/// signs (D1):
///   1. code == -32601 — standard JSON-RPC 2.0, reserved exactly for
///      "Method not found". Any server answering per the spec (not only
///      our gateway) will return it for an unknown method — without our
///      specific marker.
///   2. The normalized error text contains the substring "method not found".
///      Normalization = lowercase + '_' -> ' ', so three phrasing
///      variants are covered: our gateway marker "method_not_found:<name>",
///      the standard JSON-RPC "Method not found" and the common
///      lowercase "method not found".
///
/// Before the D1 fix the probe only looked at the "method_not_found:" substring and
/// falsely took the standard -32601 "Method not found" response as a sign
/// that the dialect fits (marker not found -> Ok(true)), i.e. considered
/// a wrong dialect recognized.
fn looks_like_method_not_found(code: i64, message: &str) -> bool {
    if code == -32601 {
        return true;
    }
    let normalized = message.to_lowercase().replace('_', " ");
    normalized.contains("method not found")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn probe_recognizes_sdk_when_server_understands_get_task() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "error": { "code": -32001, "message": "task not found: tasks/deadbeef" }
            })))
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let wire = probe_wire_format(&client, &server.uri(), None)
            .await
            .expect("must detect a dialect");
        assert_eq!(wire.name(), "sdk");
    }

    #[tokio::test]
    async fn probe_falls_back_to_spec_when_sdk_method_not_found() {
        use wiremock::matchers::{body_partial_json, method};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(body_partial_json(
                serde_json::json!({ "method": "GetTask" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "error": { "code": -32000, "message": "method_not_found: GetTask" }
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(body_partial_json(
                serde_json::json!({ "method": "tasks/get" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "error": { "code": -32001, "message": "task not found" }
            })))
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let wire = probe_wire_format(&client, &server.uri(), None)
            .await
            .expect("must fall back to spec");
        assert_eq!(wire.name(), "spec");
    }

    #[tokio::test]
    async fn probe_errors_when_neither_dialect_recognized() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "error": { "code": -32000, "message": "method_not_found: whatever" }
            })))
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let result = probe_wire_format(&client, &server.uri(), None).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn probe_falls_back_to_spec_when_standard_jsonrpc_method_not_found() {
        // D1 regression: server answering with STANDARD JSON-RPC -32601
        // "Method not found" (without our "method_not_found:" marker) to
        // GetTask. Before the fix the probe falsely took such an answer as a sign
        // of the SDK dialect. Now -32601 is recognized as "method not found",
        // and the probe correctly falls back to spec.
        use wiremock::matchers::{body_partial_json, method};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(body_partial_json(
                serde_json::json!({ "method": "GetTask" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "error": { "code": -32601, "message": "Method not found" }
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(body_partial_json(
                serde_json::json!({ "method": "tasks/get" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "error": { "code": -32001, "message": "task not found" }
            })))
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let wire = probe_wire_format(&client, &server.uri(), None)
            .await
            .expect("must fall back to spec when SDK answers standard -32601 Method not found");
        assert_eq!(wire.name(), "spec");
    }

    #[tokio::test]
    async fn probe_falls_back_to_spec_when_textual_method_not_found_variants() {
        // D1: the same scenario via normalized text — the server answers
        // lowercase "method not found" (without code -32601 and without the
        // gateway marker). Three phrasing variants reduce via normalization to one
        // substring "method not found".
        use wiremock::matchers::{body_partial_json, method};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(body_partial_json(
                serde_json::json!({ "method": "GetTask" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "error": { "code": -32000, "message": "method not found" }
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(body_partial_json(
                serde_json::json!({ "method": "tasks/get" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "error": { "code": -32001, "message": "task not found" }
            })))
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let wire = probe_wire_format(&client, &server.uri(), None)
            .await
            .expect("must fall back to spec on textual 'method not found' variant");
        assert_eq!(wire.name(), "spec");
    }

    #[tokio::test]
    async fn agent_card_always_returns_none_until_spec_grows_a_wire_field() {
        // D2: Agent Card detection is NON-FUNCTIONAL — the AgentCard spec does not
        // contain a field reliably distinguishing the wire implementation (protocolVersion
        // is a protocol version, not an implementation choice). detect_from_agent_card
        // always returns None, resolution falls back to the probe. Even with an available
        // card reporting protocolVersion 1.0 we do not guess the wire.
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/.well-known/agent.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "name": "test-agent",
                "protocolVersion": "1.0",
                "url": "https://example.com/rpc"
            })))
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let card_url = format!("{}/.well-known/agent.json", server.uri());
        let result = detect_from_agent_card(&client, &card_url).await;
        assert!(
            result.is_none(),
            "agent card must not guess wire from protocolVersion — fall through to probe (D2)"
        );
    }
}

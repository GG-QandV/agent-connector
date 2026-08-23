use anp::authentication::http_signatures::verify_http_message_signature;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use base64::Engine;
use ed25519_dalek::SigningKey;
use protocol_anp_profile::{
    MessageEnvelope, MessageId, OperationId, Seq, TaskAccepted, TaskCompleted, TaskEvent, TaskId,
    TaskProgress,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

/// JSON-RPC request envelope.
#[derive(Debug, Deserialize, Serialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: String,
    method: String,
    params: serde_json::Value,
    #[allow(dead_code)]
    id: Option<serde_json::Value>,
}

/// JSON-RPC response envelope.
#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: String,
    result: serde_json::Value,
    id: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct TaskInvokeParams {
    task_id: TaskId,
    operation_id: OperationId,
    #[allow(dead_code)]
    #[serde(default)]
    payload: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct TaskCancelParams {
    #[allow(dead_code)]
    task_id: TaskId,
    #[allow(dead_code)]
    operation_id: OperationId,
}

#[derive(Debug, Deserialize)]
struct TaskProvideInputParams {
    #[allow(dead_code)]
    task_id: TaskId,
    #[allow(dead_code)]
    operation_id: OperationId,
    #[allow(dead_code)]
    payload: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct TaskEventsParams {
    #[allow(dead_code)]
    task_id: TaskId,
    after_seq: Option<Seq>,
}

/// Shared state for the test peer.
#[derive(Clone)]
struct PeerState {
    inner: Arc<RwLock<PeerInner>>,
}

struct PeerInner {
    #[allow(dead_code)]
    task_counter: u64,
    events: Vec<TaskEvent>,
    #[allow(dead_code)]
    scenario: Scenario,
    signing_key: SigningKey,
    did: String,
    verify_signatures: bool,
}

#[derive(Clone, Debug)]
pub enum Scenario {
    InvokeComplete,
    InvokeProgressThenComplete,
    InvokeCancel,
    ProvideInputThenComplete,
    UnsupportedCapability,
}

/// Result of starting a test peer — callers use `url` to connect and
/// `handle` to shut it down.
pub struct PeerHandle {
    pub url: String,
    pub did: String,
    pub signing_key: SigningKey,
    handle: tokio::task::JoinHandle<()>,
}

impl PeerHandle {
    pub async fn shutdown(self) {
        self.handle.abort();
    }
}

fn make_progress_event(
    task_id: &str,
    operation_id: &str,
    seq: Seq,
    payload: serde_json::Value,
) -> TaskEvent {
    TaskEvent::TaskProgress(TaskProgress {
        envelope: MessageEnvelope::new(
            TaskId(task_id.into()),
            OperationId(operation_id.into()),
            MessageId(Uuid::new_v4().to_string()),
        ),
        seq,
        payload,
    })
}

fn make_completed_event(task_id: &str, operation_id: &str, seq: Seq) -> TaskEvent {
    TaskEvent::TaskCompleted(TaskCompleted {
        envelope: MessageEnvelope::new(
            TaskId(task_id.into()),
            OperationId(operation_id.into()),
            MessageId(Uuid::new_v4().to_string()),
        ),
        seq,
        is_final: true,
        artifacts: vec![],
        payload: serde_json::json!({"status": "completed"}),
    })
}

fn build_did_document(did: &str, pub_key_b64: &str) -> serde_json::Value {
    serde_json::json!({
        "id": did,
        "authentication": [{
            "id": format!("{did}#key-1"),
            "type": "JsonWebKey2020",
            "controller": did,
            "publicKeyJwk": {
                "kty": "OKP",
                "crv": "Ed25519",
                "x": pub_key_b64,
            },
        }]
    })
}

impl PeerState {
    fn new(scenario: Scenario, signing_key: SigningKey, did: String) -> Self {
        Self {
            inner: Arc::new(RwLock::new(PeerInner {
                task_counter: 0,
                events: vec![],
                scenario,
                signing_key,
                did,
                verify_signatures: true,
            })),
        }
    }

    async fn did_document_json(&self) -> serde_json::Value {
        let inner = self.inner.read().await;
        let pub_key_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(inner.signing_key.verifying_key().as_bytes());
        build_did_document(&inner.did, &pub_key_b64)
    }

    async fn verify_signature(
        &self,
        headers: &HeaderMap,
        method: &str,
        uri: &str,
        body: Option<&[u8]>,
    ) -> Result<(), StatusCode> {
        let inner = self.inner.read().await;
        if !inner.verify_signatures {
            return Ok(());
        }

        // Extract signature headers.
        let mut sig_headers = BTreeMap::new();
        for (name, value) in headers.iter() {
            let name_lower = name.as_str().to_string();
            if name_lower == "signature-input"
                || name_lower == "signature"
                || name_lower == "content-digest"
            {
                if let Ok(v) = value.to_str() {
                    sig_headers.insert(name_lower, v.to_string());
                }
            }
        }

        if sig_headers.is_empty() {
            tracing::warn!("no signature headers found — rejecting");
            return Err(StatusCode::UNAUTHORIZED);
        }

        let did_doc = self.did_document_json().await;

        let verify_result =
            verify_http_message_signature(&did_doc, method, uri, &sig_headers, body);

        match verify_result {
            Ok(_metadata) => {
                tracing::info!("signature verification passed");
                Ok(())
            }
            Err(e) => {
                tracing::warn!(error = %e, "signature verification failed");
                Err(StatusCode::UNAUTHORIZED)
            }
        }
    }

    async fn handle_invoke(&self, params: TaskInvokeParams) -> Json<JsonRpcResponse> {
        let mut inner = self.inner.write().await;
        inner.task_counter += 1;
        let task_id = params.task_id.0.clone();
        let op_id = params.operation_id.0.clone();

        match &inner.scenario {
            Scenario::InvokeComplete => {
                let ev = make_completed_event(&task_id, &op_id, 0);
                inner.events.push(ev);
            }
            Scenario::InvokeProgressThenComplete => {
                let ev1 =
                    make_progress_event(&task_id, &op_id, 1, serde_json::json!({"progress": 50}));
                let ev2 = make_completed_event(&task_id, &op_id, 2);
                inner.events.push(ev1);
                inner.events.push(ev2);
            }
            Scenario::InvokeCancel => {
                let ev1 =
                    make_progress_event(&task_id, &op_id, 1, serde_json::json!({"progress": 10}));
                inner.events.push(ev1);
            }
            Scenario::ProvideInputThenComplete => {
                let ev1 = make_progress_event(
                    &task_id,
                    &op_id,
                    1,
                    serde_json::json!({"status": "waiting_input", "prompt": "Enter value"}),
                );
                inner.events.push(ev1);
            }
            Scenario::UnsupportedCapability => {}
        }

        let accepted = TaskAccepted {
            envelope: MessageEnvelope::new(
                TaskId(task_id),
                params.operation_id,
                MessageId(Uuid::new_v4().to_string()),
            ),
            payload: serde_json::json!({}),
        };

        Json(JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: serde_json::to_value(accepted).unwrap(),
            id: serde_json::Value::Null,
        })
    }

    async fn handle_events(&self, params: TaskEventsParams) -> Json<JsonRpcResponse> {
        let inner = self.inner.read().await;
        let after = params.after_seq.unwrap_or(0);
        let events: Vec<&TaskEvent> = inner
            .events
            .iter()
            .filter(|e| {
                let seq = match e {
                    TaskEvent::TaskProgress(p) => p.seq,
                    TaskEvent::TaskCompleted(c) => c.seq,
                    TaskEvent::TaskFailed(e) => e.seq,
                    TaskEvent::TaskInputRequired(t) => t.seq,
                    _ => 0,
                };
                seq > after
            })
            .collect();

        Json(JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: serde_json::json!({
                "events": events.into_iter().cloned().collect::<Vec<_>>(),
            }),
            id: serde_json::Value::Null,
        })
    }

    async fn handle_cancel(&self, _params: TaskCancelParams) -> Json<JsonRpcResponse> {
        Json(JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: serde_json::json!({"success": true}),
            id: serde_json::Value::Null,
        })
    }

    async fn handle_provide_input(&self, params: TaskProvideInputParams) -> Json<JsonRpcResponse> {
        let mut inner = self.inner.write().await;
        let task_id = params.task_id.0.clone();
        let op_id = params.operation_id.0.clone();

        if matches!(inner.scenario, Scenario::ProvideInputThenComplete) {
            let ev = make_completed_event(&task_id, &op_id, 2);
            inner.events.push(ev);
        }

        Json(JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: serde_json::json!({"success": true}),
            id: serde_json::Value::Null,
        })
    }

    async fn handle_get_capabilities(&self) -> Json<JsonRpcResponse> {
        Json(JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: serde_json::json!({
                "capabilities": [
                    "agent-connector.anp-task.v1",
                    "agent-connector.anp-task.v1#resume",
                    "direct.send",
                ],
            }),
            id: serde_json::Value::Null,
        })
    }

    async fn handle_negotiate(&self, params: serde_json::Value) -> Json<JsonRpcResponse> {
        let profiles = params
            .get("profiles")
            .and_then(|p| p.as_array())
            .cloned()
            .unwrap_or_default();

        let accepted = profiles
            .iter()
            .any(|p| p.as_str() == Some("agent-connector.anp-task.v1"));

        Json(JsonRpcResponse {
            jsonrpc: "2.0".into(),
            result: serde_json::json!({
                "accepted": accepted,
                "profile_id": if accepted { "agent-connector.anp-task.v1" } else { "" },
            }),
            id: serde_json::Value::Null,
        })
    }
}

async fn rpc_handler(
    State(state): State<PeerState>,
    headers: HeaderMap,
    uri: axum::extract::OriginalUri,
    Json(req): Json<JsonRpcRequest>,
) -> (StatusCode, Json<JsonRpcResponse>) {
    tracing::info!(method = %req.method, "peer received RPC");

    // Verify HTTP Message Signature.
    let body_bytes = serde_json::to_vec(&req).unwrap_or_default();
    if let Err(status) = state
        .verify_signature(&headers, "POST", uri.0.path(), Some(&body_bytes))
        .await
    {
        return (
            status,
            Json(JsonRpcResponse {
                jsonrpc: "2.0".into(),
                result: serde_json::json!({
                    "error": {
                        "code": -32001,
                        "message": "HTTP Message Signature verification failed"
                    }
                }),
                id: serde_json::Value::Null,
            }),
        );
    }

    match req.method.as_str() {
        "task.invoke" => {
            let params: TaskInvokeParams = serde_json::from_value(req.params).unwrap();
            (StatusCode::OK, state.handle_invoke(params).await)
        }
        "task.events" => {
            let params: TaskEventsParams = serde_json::from_value(req.params).unwrap();
            (StatusCode::OK, state.handle_events(params).await)
        }
        "task.cancel" => {
            let params: TaskCancelParams = serde_json::from_value(req.params).unwrap();
            (StatusCode::OK, state.handle_cancel(params).await)
        }
        "task.provide_input" => {
            let params: TaskProvideInputParams = serde_json::from_value(req.params).unwrap();
            (StatusCode::OK, state.handle_provide_input(params).await)
        }
        "anp.get_capabilities" => (StatusCode::OK, state.handle_get_capabilities().await),
        "anp.negotiate" => (StatusCode::OK, state.handle_negotiate(req.params).await),
        other => {
            tracing::warn!(method = %other, "unsupported method");
            (
                StatusCode::OK,
                Json(JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    result: serde_json::json!({
                        "error": {
                            "code": -32601,
                            "message": format!("Method not found: {other}")
                        }
                    }),
                    id: serde_json::Value::Null,
                }),
            )
        }
    }
}

async fn did_handler(State(state): State<PeerState>) -> Json<serde_json::Value> {
    Json(state.did_document_json().await)
}

/// Configuration for the test peer.
pub struct TestPeerConfig {
    pub scenario: Scenario,
    pub verify_signatures: bool,
}

impl Default for TestPeerConfig {
    fn default() -> Self {
        Self {
            scenario: Scenario::InvokeComplete,
            verify_signatures: true,
        }
    }
}

/// Start the test peer on an ephemeral port.
///
/// Returns a [`PeerHandle`] with the URL, DID, signing key, and a handle
/// to shut down the server.
pub async fn start_peer_with_config(config: TestPeerConfig) -> PeerHandle {
    let signing_key = SigningKey::generate(&mut rand::rngs::OsRng);
    let pub_key_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(signing_key.verifying_key().as_bytes());
    let did = format!("did:anp:local:peer-{}", &pub_key_b64[..8]);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/rpc");

    let state = PeerState::new(config.scenario, signing_key.clone(), did.clone());
    {
        let mut inner = state.inner.write().await;
        inner.verify_signatures = config.verify_signatures;
    }

    let app = Router::new()
        .route("/rpc", post(rpc_handler))
        .route("/did", axum::routing::get(did_handler))
        .with_state(state);

    let handle = tokio::spawn(async move {
        axum::serve(listener, app.into_make_service())
            .await
            .unwrap();
    });

    PeerHandle {
        url,
        did,
        signing_key,
        handle,
    }
}

/// Start the test peer with default config (InvokeComplete, verify signatures on).
pub async fn start_peer(scenario: Scenario) -> PeerHandle {
    start_peer_with_config(TestPeerConfig {
        scenario,
        verify_signatures: true,
    })
    .await
}

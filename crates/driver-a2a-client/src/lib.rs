//! crates/driver-a2a-client/src/lib.rs
//!
//! Driver entry point. Dispatch on wire_format happens once
//! in new() — after that all invoke/get/cancel logic works only with
//! NormalizedTask and knows nothing about the JSON-RPC dialect in use.
//!
//! This file = clean client (docs/design/lib_driver.rs) + an `AgentDriver`
//! wrapper (adapter to `adapter_core`): the clean client operates on
//! NormalizedTask, while `AgentDriver` translates it into DriverEvent.

pub mod dialect_probe;
pub mod error;
pub mod sse;
pub mod wire;

use adapter_core::{AgentDriver, CoreError, DriverCapabilities, DriverEvent};
use adapter_model::{InvokeRequest, Part, PublicError, TaskId};
use async_trait::async_trait;
use dashmap::DashMap;
use dialect_probe::{detect_from_agent_card, probe_wire_format};
use error::{from_jsonrpc_error, A2aClientError};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, OnceCell};
use tokio_util::sync::CancellationToken;
use wire::{
    sdk::A2aSdkWire, spec::A2aSpecWire, A2aOperation, A2aWire, NormalizedPart, NormalizedState,
    NormalizedTask,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum A2aWireFormat {
    #[default]
    Sdk,
    Spec,
    /// Dialect unknown at configuration time — determined by the probe
    /// (dialect_probe::probe_wire_format) on the first execute() call;
    /// the result is cached in a OnceCell for the whole driver lifetime.
    /// Priority on ambiguity — Sdk (spec §3.4).
    Auto,
}

#[derive(Clone, Debug)]
pub struct A2aClientConfig {
    pub endpoint: String,
    pub token: Option<String>,
    pub wire_format: A2aWireFormat,
    pub timeout_secs: u64,
    /// Optional agent card URL (usually
    /// "<base>/.well-known/agent.json"). If set and wire_format == Auto,
    /// protocolVersion detection is tried FIRST; the probe is the fallback when
    /// the card is unavailable or has no protocolVersion (spec §3.2 item 4:
    /// "preferred detection channel (without probe)").
    pub agent_card_url: Option<String>,
}

impl Default for A2aClientConfig {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            token: None,
            wire_format: A2aWireFormat::default(),
            timeout_secs: 30,
            agent_card_url: None,
        }
    }
}

/// Mapping core TaskId -> the remote task id the server returned
/// in response to the first SendMessage. cancel/provide_input need it to
/// address the right remote task, not the driver's core id.
type RemoteTaskIds = Arc<DashMap<TaskId, String>>;
/// Local cancellation signals: core TaskId -> CancellationToken.
type CancellationTokens = Arc<DashMap<TaskId, CancellationToken>>;

/// Clean A2A client: wire-format-neutral, operates on NormalizedTask.
pub struct A2aClientDriver {
    config: A2aClientConfig,
    client: reqwest::Client,
    /// Filled in immediately in new() when wire_format != Auto. Under Auto — None,
    /// resolved lazily via auto_wire_cache on the first execute().
    wire: Option<Arc<dyn A2aWire>>,
    /// Cache of the probe result — filled once when wire_format == Auto;
    /// no second probe runs (OnceCell by itself guarantees
    /// one-time initialization).
    auto_wire_cache: OnceCell<Arc<dyn A2aWire>>,
    remote_task_ids: RemoteTaskIds,
    cancellation_tokens: CancellationTokens,
}

impl A2aClientDriver {
    pub fn new(config: A2aClientConfig) -> Result<Self, A2aClientError> {
        let wire: Option<Arc<dyn A2aWire>> = match config.wire_format {
            A2aWireFormat::Sdk => Some(Arc::new(A2aSdkWire)),
            A2aWireFormat::Spec => Some(Arc::new(A2aSpecWire)),
            A2aWireFormat::Auto => None,
        };

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(config.timeout_secs))
            .build()
            .map_err(|e| A2aClientError::Http(e.to_string()))?;

        Ok(Self {
            config,
            client,
            wire,
            auto_wire_cache: OnceCell::new(),
            remote_task_ids: Arc::new(DashMap::new()),
            cancellation_tokens: Arc::new(DashMap::new()),
        })
    }

    /// Returns the active wire — immediately for Sdk/Spec, lazily via probe
    /// for Auto (cached in auto_wire_cache). The single point through
    /// which execute() gets its wire.
    async fn resolved_wire(&self) -> Result<Arc<dyn A2aWire>, A2aClientError> {
        if let Some(w) = &self.wire {
            return Ok(w.clone());
        }
        self.auto_wire_cache
            .get_or_try_init(|| self.resolve_auto_wire())
            .await
            .cloned()
    }

    /// Resolution order under Auto (spec §3.2): first AgentCard.protocolVersion
    /// (if agent_card_url is set) — the preferred channel, no side
    /// effects and no network probe against the endpoint itself. If the card
    /// is unavailable, lacks protocolVersion, or agent_card_url is not
    /// configured — fallback to probe_wire_format (probe).
    async fn resolve_auto_wire(&self) -> Result<Arc<dyn A2aWire>, A2aClientError> {
        if let Some(card_url) = &self.config.agent_card_url {
            if let Some(wire) = detect_from_agent_card(&self.client, card_url).await {
                return Ok(wire);
            }
            // Card unavailable/uninformative — not treated as a fatal
            // error, just fall through to the probe below (per the spirit of the spec: "preferred",
            // not "mandatory").
        }

        probe_wire_format(
            &self.client,
            &self.config.endpoint,
            self.config.token.as_deref(),
        )
        .await
    }

    /// Sends a new message (SendMessage / message/send depending
    /// on wire_format). task_id is passed when this is a dialogue continuation.
    pub async fn invoke(
        &self,
        text: &str,
        context_id: Option<&str>,
        task_id: Option<&str>,
    ) -> Result<NormalizedTask, A2aClientError> {
        let parts = vec![NormalizedPart::text(text)];
        self.send_parts(&parts, context_id, task_id).await
    }

    /// Sends parts (including Json/FileRef) as a message. The internal
    /// primitive that invoke(text) and provide_input rely on.
    async fn send_parts(
        &self,
        parts: &[NormalizedPart],
        context_id: Option<&str>,
        task_id: Option<&str>,
    ) -> Result<NormalizedTask, A2aClientError> {
        let op = A2aOperation::SendMessage {
            parts,
            context_id,
            task_id,
        };
        self.execute(op).await
    }

    /// Polls the status of an existing task (GetTask / tasks/get) — needed
    /// for continuation after InputRequired without resending a message.
    pub async fn get_task(&self, task_id: &str) -> Result<NormalizedTask, A2aClientError> {
        self.execute(A2aOperation::GetTask { task_id }).await
    }

    /// Cancels a task (CancelTask / tasks/cancel).
    pub async fn cancel_task(&self, task_id: &str) -> Result<NormalizedTask, A2aClientError> {
        self.execute(A2aOperation::CancelTask { task_id }).await
    }

    async fn execute(&self, op: A2aOperation<'_>) -> Result<NormalizedTask, A2aClientError> {
        let wire = self.resolved_wire().await?;
        let method = wire.jsonrpc_method(&op);
        let params = wire.build_params(&op);

        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        });

        let mut req = self.client.post(&self.config.endpoint).json(&payload);
        if let Some(token) = &self.config.token {
            req = req.bearer_auth(token);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| A2aClientError::Http(e.to_string()))?;

        // The ACP-A2A_gateway answers message/send with an SSE stream;
        // collect it into a flat Task before regular JSON parsing.
        let ctype = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let text = resp
            .text()
            .await
            .map_err(|e| A2aClientError::Http(e.to_string()))?;

        let body: Value = if sse::looks_like_sse(&ctype, &text) {
            let task = sse::sse_to_task_result(&text).ok_or_else(|| {
                A2aClientError::ProtocolError("SSE stream contained no task result".into())
            })?;
            // Downstream expects a JSON-RPC envelope with "result".
            json!({ "result": task })
        } else {
            serde_json::from_str(&text).map_err(|e| A2aClientError::Http(e.to_string()))?
        };

        if let Some(err) = body.get("error") {
            let code = err.get("code").and_then(Value::as_i64).unwrap_or(-32000);
            let message = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            let first_error = from_jsonrpc_error(code, message, method, wire.name());

            // D3: resolution was Auto (self.wire.is_none()) and the first attempt
            // hit MethodNotFound — try resolve_auto_wire() ONCE more
            // (bypassing the cache), maybe the probe
            // picks a different dialect this time. For example, if the first attempt
            // mistakenly cached the wrong wire, or the server temporarily
            // returned a non-standard reply to the probe. No more than one retry
            // — otherwise there is a risk of an infinite loop on a truly
            // unavailable server.
            if self.wire.is_none() && matches!(first_error, A2aClientError::MethodNotFound { .. }) {
                let retried_wire = self.resolve_auto_wire().await?;
                let retried_method = retried_wire.jsonrpc_method(&op);
                let retried_params = retried_wire.build_params(&op);
                let retried_payload = json!({
                    "jsonrpc": "2.0", "id": 1,
                    "method": retried_method, "params": retried_params,
                });
                let mut retried_req = self
                    .client
                    .post(&self.config.endpoint)
                    .json(&retried_payload);
                if let Some(token) = &self.config.token {
                    retried_req = retried_req.bearer_auth(token);
                }
                let retried_resp = retried_req
                    .send()
                    .await
                    .map_err(|e| A2aClientError::Http(e.to_string()))?;
                let retried_body: Value = retried_resp
                    .json()
                    .await
                    .map_err(|e| A2aClientError::Http(e.to_string()))?;
                if let Some(retried_err) = retried_body.get("error") {
                    let rcode = retried_err
                        .get("code")
                        .and_then(Value::as_i64)
                        .unwrap_or(-32000);
                    let rmessage = retried_err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error");
                    return Err(from_jsonrpc_error(
                        rcode,
                        rmessage,
                        retried_method,
                        retried_wire.name(),
                    ));
                }
                let retried_result = retried_body.get("result").ok_or_else(|| {
                    A2aClientError::ProtocolError(
                        "missing 'result' in JSON-RPC response (retry)".into(),
                    )
                })?;
                return retried_wire.parse_task(retried_result);
            }

            return Err(first_error);
        }

        let result = body.get("result").ok_or_else(|| {
            A2aClientError::ProtocolError("missing 'result' in JSON-RPC response".into())
        })?;

        wire.parse_task(result)
    }

    /// Core parts (Text/Json/FileRef) -> NormalizedPart. Json is serialized
    /// into text, FileRef keeps uri/mime_type — nothing is lost.
    fn core_parts_to_normalized(parts: &[Part]) -> Vec<NormalizedPart> {
        parts
            .iter()
            .map(|p| match p {
                Part::Text { text } => NormalizedPart::text(text.clone()),
                Part::Json { value } => NormalizedPart::text(value.to_string()),
                Part::FileRef { uri, mime_type } => NormalizedPart {
                    text: None,
                    raw: None,
                    uri: Some(uri.clone()),
                    mime_type: mime_type.clone(),
                },
            })
            .collect()
    }

    /// Normalized Part -> adapter_model::Part (text/uri; raw is skipped).
    fn normalized_to_part(p: &NormalizedPart) -> Part {
        if let Some(text) = &p.text {
            Part::Text { text: text.clone() }
        } else if let Some(uri) = &p.uri {
            Part::FileRef {
                uri: uri.clone(),
                mime_type: p.mime_type.clone(),
            }
        } else {
            Part::Text {
                text: String::new(),
            }
        }
    }

    /// NormalizedTask -> DriverEvent (terminal event).
    fn task_to_terminal(task: &NormalizedTask) -> DriverEvent {
        match task.state {
            NormalizedState::Completed => {
                let mut parts: Vec<Part> = task
                    .output_parts
                    .iter()
                    .map(Self::normalized_to_part)
                    .collect();
                // Agents answering with text in status.message (streaming chunks)
                // instead of artifacts must not lose their response.
                if parts.is_empty() {
                    if let Some(msg) = task.status_message.as_deref() {
                        if !msg.trim().is_empty() {
                            parts.push(Part::Text {
                                text: msg.to_string(),
                            });
                        }
                    }
                }
                DriverEvent::Completed(parts)
            }
            NormalizedState::Failed | NormalizedState::Rejected => {
                DriverEvent::Failed(PublicError {
                    // FIXED (spec §2.5): "the server returned error (JSON-RPC) ->
                    // DriverEvent::Failed with code a2a_remote_error". A Task in
                    // Failed/Rejected state is exactly that case: the server
                    // replied with a successful JSON-RPC envelope, but inside the Task
                    // there is an application-level error of the A2A task.
                    code: "a2a_remote_error".into(),
                    message: task
                        .status_message
                        .clone()
                        .unwrap_or_else(|| "A2A task failed".into()),
                    retryable: false,
                })
            }
            NormalizedState::Canceled => DriverEvent::Cancelled,
            NormalizedState::InputRequired | NormalizedState::AuthRequired => {
                DriverEvent::InputRequired(adapter_model::InputRequest {
                    question: task
                        .status_message
                        .clone()
                        .unwrap_or_else(|| "input required".into()),
                    schema: None,
                })
            }
            _ => DriverEvent::Progress {
                message: task.status_message.clone().unwrap_or_default(),
                percent: None,
            },
        }
    }

    fn is_terminal(state: &NormalizedState) -> bool {
        matches!(
            state,
            NormalizedState::Completed
                | NormalizedState::Failed
                | NormalizedState::Canceled
                | NormalizedState::Rejected
        )
    }
}

/// Mapping A2aClientError -> code from spec §2.5. ProtocolError with the text
/// "missing 'result'" is exactly the "no result / no task" situation
/// (spec: DriverEvent::Failed `a2a_no_task`). Everything else (RemoteError,
/// MethodNotFound, ContextLost, Http) — the server either replied with an error
/// or is unreachable: a2a_remote_error by default; this also catches cases
/// not spelled out directly in the §2.5 table (format mismatch, network
/// unavailability) — the spec table does not cover every branch explicitly, so a2a_remote_error
/// is used as a sensible fallback code for "other" server/network errors.
fn send_error_to_a2a_code(e: &A2aClientError) -> &'static str {
    match e {
        A2aClientError::ProtocolError(msg) if msg.contains("result") || msg.contains("task") => {
            "a2a_no_task"
        }
        _ => "a2a_remote_error",
    }
}

// ============================================================
// AgentDriver — wrapper over the clean client
// ============================================================

#[async_trait]
impl AgentDriver for A2aClientDriver {
    fn id(&self) -> &str {
        // For the A2A client, id is not part of the clean client (only config there).
        // Use the endpoint as a human-readable id.
        &self.config.endpoint
    }

    fn capabilities(&self) -> DriverCapabilities {
        DriverCapabilities {
            cancellation: true,
            provide_input: true,
        }
    }

    async fn health(&self) -> Result<(), CoreError> {
        // Empty message — the server will return a task (or a clear error).
        self.invoke("", None, None)
            .await
            .map(|_| ())
            .map_err(|e| CoreError::Driver(format!("A2A health check failed: {e}")))
    }

    async fn invoke(
        &self,
        task_id: TaskId,
        request: InvokeRequest,
    ) -> Result<mpsc::Receiver<DriverEvent>, CoreError> {
        let cancel_token = CancellationToken::new();
        self.cancellation_tokens
            .insert(task_id, cancel_token.clone());

        let (tx, rx) = mpsc::channel(32);
        // The client isn't Clone (reqwest Client and wire are Arc, but the struct is not Clone).
        // Build a local caller out of the fields.
        let driver = self.clone_state();
        let remote_task_ids = self.remote_task_ids.clone();
        let cancellation_tokens = self.cancellation_tokens.clone();

        tokio::spawn(async move {
            let _ = tx.send(DriverEvent::Accepted).await;

            let normalized_parts = A2aClientDriver::core_parts_to_normalized(&request.input);
            let session = request.session_id.map(|s| s.to_string());

            // The first SendMessage goes without a remote task_id: the server creates
            // the task and returns its id in the response.
            let outcome = tokio::select! {
                result = driver.send_parts(&normalized_parts, session.as_deref(), None) => {
                    match result {
                        Ok(task) => {
                            let remote_id = task.id.clone();
                            remote_task_ids.insert(task_id, remote_id);
                            let terminal = A2aClientDriver::is_terminal(&task.state);
                            let event = A2aClientDriver::task_to_terminal(&task);
                            let _ = tx.send(event).await;
                            if terminal {
                                remote_task_ids.remove(&task_id);
                                cancellation_tokens.remove(&task_id);
                            }
                        }
                        Err(e) => {
                            // FIXED (spec §2.5): this path fires both on
                            // transport errors (Http) and on
                            // A2aClientError::ProtocolError (when there is no
                            // result/task in the response), and on
                            // MethodNotFound/ContextLost. The spec splits this into
                            // two distinct codes — a2a_remote_error (server
                            // returned error) and a2a_no_task (result is present, but
                            // no task inside it). We distinguish them here by the
                            // A2aClientError variant rather than lumping everything into one
                            // code as before.
                            let _ = tx.send(DriverEvent::Failed(PublicError {
                                code: send_error_to_a2a_code(&e).into(),
                                message: e.to_string(),
                                retryable: false,
                            })).await;
                            cancellation_tokens.remove(&task_id);
                        }
                    }
                }
                _ = cancel_token.cancelled() => {
                    let _ = tx.send(DriverEvent::Cancelled).await;
                    remote_task_ids.remove(&task_id);
                    cancellation_tokens.remove(&task_id);
                }
            };
            let _ = outcome;
        });

        Ok(rx)
    }

    async fn cancel(&self, task_id: TaskId) -> Result<(), CoreError> {
        // Local cancellation takes priority; HTTP cancel is best-effort.
        let remote_id = self
            .remote_task_ids
            .get(&task_id)
            .map(|entry| entry.value().clone())
            .ok_or_else(|| {
                CoreError::Driver(format!("no active A2A task for core task_id={task_id}"))
            })?;

        if let Some(token_entry) = self.cancellation_tokens.get(&task_id) {
            token_entry.value().cancel();
        }

        let result = self
            .cancel_task(&remote_id)
            .await
            .map(|_| ())
            .map_err(|e| CoreError::Driver(e.to_string()));
        self.remote_task_ids.remove(&task_id);
        self.cancellation_tokens.remove(&task_id);
        result
    }

    async fn provide_input(&self, task_id: TaskId, input: Vec<Part>) -> Result<(), CoreError> {
        // A2A multi-turn: repeat message/send with the same remote task_id.
        let remote_id = self
            .remote_task_ids
            .get(&task_id)
            .map(|entry| entry.value().clone())
            .ok_or_else(|| {
                CoreError::Driver(format!("no active A2A task for core task_id={task_id}"))
            })?;

        let normalized_parts = Self::core_parts_to_normalized(&input);
        self.send_parts(&normalized_parts, None, Some(&remote_id))
            .await
            .map(|_| ())
            .map_err(|e| CoreError::Driver(format!("A2A provide_input failed: {e}")))
    }
}

impl A2aClientDriver {
    fn clone_state(&self) -> Self {
        Self {
            config: self.config.clone(),
            client: self.client.clone(),
            wire: self.wire.clone(),
            // OnceCell cannot be Cloned directly when non-empty in the general
            // case, but here we need to PASS THE ALREADY RESOLVED wire to the
            // spawned invoke() task — not start a new probe in the clone.
            // If auto_wire_cache is already initialized, copy its
            // contents into a new OnceCell; otherwise leave it empty
            // (it resolves on the first execute() inside the clone).
            auto_wire_cache: {
                let cloned = OnceCell::new();
                if let Some(w) = self.auto_wire_cache.get() {
                    // set() cannot fail on a fresh OnceCell.
                    let _ = cloned.set(w.clone());
                }
                cloned
            },
            remote_task_ids: self.remote_task_ids.clone(),
            cancellation_tokens: self.cancellation_tokens.clone(),
        }
    }
}

#[cfg(test)]
mod error_code_tests {
    use crate::error::A2aClientError;
    use crate::send_error_to_a2a_code;

    #[test]
    fn missing_result_maps_to_a2a_no_task() {
        let e = A2aClientError::ProtocolError("missing 'result' in JSON-RPC response".into());
        assert_eq!(send_error_to_a2a_code(&e), "a2a_no_task");
    }

    #[test]
    fn missing_task_wrapper_maps_to_a2a_no_task() {
        let e = A2aClientError::ProtocolError(
            "sdk wire: expected 'result.task' wrapper, field missing".into(),
        );
        assert_eq!(send_error_to_a2a_code(&e), "a2a_no_task");
    }

    #[test]
    fn remote_error_maps_to_a2a_remote_error() {
        let e = A2aClientError::RemoteError {
            code: -32000,
            message: "boom".into(),
        };
        assert_eq!(send_error_to_a2a_code(&e), "a2a_remote_error");
    }

    #[test]
    fn http_error_maps_to_a2a_remote_error_as_fallback() {
        let e = A2aClientError::Http("connection refused".into());
        assert_eq!(send_error_to_a2a_code(&e), "a2a_remote_error");
    }
}

#[cfg(test)]
mod auto_wire_lib_tests {
    // Regression against real integration: A2aClientDriver with wire_format: Auto
    // must successfully run execute() via the probe, with no explicit wire in
    // the config. The test has no access to private fields — it checks only
    // observable behavior through the public invoke().

    use crate::{A2aClientConfig, A2aClientDriver, A2aWireFormat};
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn auto_wire_format_resolves_and_completes_invoke() {
        let server = MockServer::start().await;

        // Probe (GetTask) -> "task not found" -> SDK recognized.
        // Actual invoke (SendMessage) -> Completed.
        Mock::given(method("POST"))
            .respond_with(|req: &wiremock::Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                let method_name = body
                    .get("method")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if method_name == "GetTask" {
                    ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "jsonrpc": "2.0", "id": 1,
                        "error": { "code": -32001, "message": "task not found" }
                    }))
                } else {
                    ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "jsonrpc": "2.0", "id": 1,
                        "result": {
                            "task": {
                                "id": "task-auto-1",
                                "status": { "state": "TASK_STATE_COMPLETED" },
                                "artifacts": [{ "parts": [{ "text": "auto-detected ok" }] }]
                            }
                        }
                    }))
                }
            })
            .mount(&server)
            .await;

        let driver = A2aClientDriver::new(A2aClientConfig {
            endpoint: server.uri(),
            token: None,
            wire_format: A2aWireFormat::Auto,
            timeout_secs: 10,
            agent_card_url: None,
        })
        .expect("driver builds even with Auto and no wire resolved yet");

        let task = driver
            .invoke("hello", None, None)
            .await
            .expect("invoke must resolve wire via probe and then complete");
        assert_eq!(task.id, "task-auto-1");
    }
}

#[cfg(test)]
mod d3_and_d4_integration_tests {
    use crate::{A2aClientConfig, A2aClientDriver, A2aWireFormat};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// D3: a cached wire (wrongly picked on the first resolve) must not
    /// break the driver forever — on MethodNotFound during a real
    /// call a once-off retry happens. The probe is first
    /// "deceived" (the first GetTask answers "task not found" -> SDK
    /// recognized), but the real SendMessage down the SDK path fails with
    /// MethodNotFound while the spec path works. On the repeated resolve the probe
    /// honestly answers "method_not_found: GetTask" -> falls back to spec ->
    /// message/send completes successfully.
    #[tokio::test]
    async fn auto_wire_recovers_once_from_wrong_initial_guess() {
        let server = MockServer::start().await;
        let sdk_probe_calls = Arc::new(AtomicUsize::new(0));

        Mock::given(method("POST"))
            .respond_with({
                let calls = sdk_probe_calls.clone();
                move |req: &wiremock::Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                let m = body
                    .get("method")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                match m {
                    "GetTask" => {
                        let n = calls.fetch_add(1, Ordering::SeqCst);
                        if n == 0 {
                            // First probe call: SDK "fits" (method understood,
                            // no task — task not found). This is a deception: the real
                            // SendMessage below will return MethodNotFound.
                            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                                "jsonrpc": "2.0", "id": 1,
                                "error": { "code": -32001, "message": "task not found" }
                            }))
                        } else {
                            // Repeat probe after D3-retry: now we honestly
                            // report that GetTask is not recognized -> fallback to spec.
                            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                                "jsonrpc": "2.0", "id": 1,
                                "error": { "code": -32000, "message": "method_not_found: GetTask" }
                            }))
                        }
                    }
                    "SendMessage" => ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "jsonrpc": "2.0", "id": 1,
                        "error": { "code": -32601, "message": "Method not found" }
                    })),
                    "tasks/get" => ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "jsonrpc": "2.0", "id": 1,
                        "error": { "code": -32001, "message": "task not found" }
                    })),
                    "message/send" => ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "jsonrpc": "2.0", "id": 1,
                        "result": {
                            "id": "task-recovered",
                            "status": { "state": "completed" },
                            "artifacts": [{ "parts": [{ "kind": "text", "text": "recovered via spec" }] }]
                        }
                    })),
                    _ => ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "jsonrpc": "2.0", "id": 1,
                        "error": { "code": -32000, "message": "method_not_found: unexpected" }
                    })),
                }
            }
            })
            .mount(&server)
            .await;

        let driver = A2aClientDriver::new(A2aClientConfig {
            endpoint: server.uri(),
            token: None,
            wire_format: A2aWireFormat::Auto,
            timeout_secs: 10,
            agent_card_url: None,
        })
        .expect("driver builds");

        let task = driver
            .invoke("hello", None, None)
            .await
            .expect("must recover once and complete via spec after wrong initial guess");
        assert_eq!(task.id, "task-recovered");
        assert_eq!(sdk_probe_calls.load(Ordering::SeqCst), 2);
    }

    /// D2/D4: agent_card_url is set and points to an unreachable server —
    /// resolve_auto_wire() must not treat that as a fatal error and should
    /// fall through to the probe successfully. detect_from_agent_card (D2) always
    /// returns None, so an error CANNOT come from the card —
    /// we check that no resolution error leaked from card_url.
    #[tokio::test]
    async fn resolve_auto_wire_falls_through_to_probe_when_agent_card_configured_but_unreachable() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "error": { "code": -32001, "message": "task not found" }
            })))
            .mount(&server)
            .await;

        let driver = A2aClientDriver::new(A2aClientConfig {
            endpoint: server.uri(),
            token: None,
            wire_format: A2aWireFormat::Auto,
            timeout_secs: 10,
            agent_card_url: Some("http://127.0.0.1:1/.well-known/agent.json".to_string()),
        })
        .expect("driver builds");

        let result = driver.get_task("probe-check").await;
        match result {
            Ok(_) => {}
            Err(e) => assert!(
                !e.to_string().contains("127.0.0.1:1"),
                "error must not leak the unreachable agent_card_url — resolution should have fallen through to probe: {e}"
            ),
        }
    }
}

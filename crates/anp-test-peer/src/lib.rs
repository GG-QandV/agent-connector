use axum::{extract::State, http::StatusCode, routing::post, Json, Router};
use protocol_anp_profile::{
    MessageEnvelope, MessageId, OperationId, Seq, TaskAccepted, TaskCompleted, TaskEvent, TaskId,
    TaskProgress,
};
use serde::{Deserialize, Serialize};
use std::net::TcpListener;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

/// JSON-RPC request envelope.
#[derive(Debug, Deserialize)]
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
}

#[derive(Clone, Debug)]
pub enum Scenario {
    InvokeComplete,
    InvokeProgressThenComplete,
    InvokeCancel,
    ProvideInputThenComplete,
    UnsupportedCapability,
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

impl PeerState {
    fn new(scenario: Scenario) -> Self {
        Self {
            inner: Arc::new(RwLock::new(PeerInner {
                task_counter: 0,
                events: vec![],
                scenario,
            })),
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
}

async fn rpc_handler(
    State(state): State<PeerState>,
    Json(req): Json<JsonRpcRequest>,
) -> (StatusCode, Json<JsonRpcResponse>) {
    tracing::info!(method = %req.method, "peer received RPC");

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

pub async fn start_peer(scenario: Scenario) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}");

    let state = PeerState::new(scenario);
    let app = Router::new()
        .route("/rpc", post(rpc_handler))
        .with_state(state);

    let handle = tokio::spawn(async move {
        axum::serve(
            tokio::net::TcpListener::from_std(listener).unwrap(),
            app.into_make_service(),
        )
        .await
        .unwrap();
    });

    (url, handle)
}

//! `AdapterAgentExecutor` — bridge between `a2a-server::AgentExecutor`
//! and our `AdapterCore`.
//!
//! `a2a-server::DefaultRequestHandler` calls `execute(ctx)` and publishes the
//! result itself into a bounded broadcast (capacity 32) for SSE. A client
//! disconnect does not cancel the task: `DefaultRequestHandler` runs the
//! executor in a separate `tokio::spawn` (`drive_execution`), so dropping the
//! SSE-response does not cancel execution.
//!
//! Here we create the task in AdapterCore (task_id = A2A task_id,
//! idempotency_key = A2A task_id) and stream Core events → `StreamResponse`.
//! Task creation (all limits/existence checks) happens before the first
//! stream event.

use a2a::*;
use a2a_server::{AgentExecutor, ExecutorContext};
use adapter_core::{
    AdapterCore, BearerTokenPolicy, Caller, CallerId, CoreCommand, CoreError, InvokeRequest,
};
use adapter_model::{Part as AdapterPart, TaskId};
use futures_util::{stream::BoxStream, StreamExt};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::broadcast;

/// Executor that pipes A2A calls into AdapterCore.
pub struct AdapterAgentExecutor {
    core: Arc<AdapterCore>,
    /// Fallback caller used when auth is not configured or the request
    /// did not go through bearer authentication (dev/local profile).
    caller: Caller,
    /// Optional bearer policy: when set, the caller is resolved from the
    /// `Authorization` header of each request, not from the static `caller`.
    auth: Option<Arc<BearerTokenPolicy>>,
}

impl AdapterAgentExecutor {
    pub fn new(core: Arc<AdapterCore>, caller_id: impl Into<String>) -> Self {
        Self {
            core,
            caller: Caller {
                id: CallerId(caller_id.into()),
                scopes: Vec::new(),
            },
            auth: None,
        }
    }

    /// Like `new()`, but with bearer-token auth: caller identity is extracted
    /// from the request `Authorization` header via `BearerTokenPolicy`.
    pub fn with_auth(
        core: Arc<AdapterCore>,
        caller_id: impl Into<String>,
        auth: Arc<BearerTokenPolicy>,
    ) -> Self {
        Self {
            core,
            caller: Caller {
                id: CallerId(caller_id.into()),
                scopes: Vec::new(),
            },
            auth: Some(auth),
        }
    }

    /// Resolves the caller for a specific request. When auth is configured —
    /// from the `Authorization` header (via `ctx.service_params`, where
    /// `a2a-server` puts all HTTP headers). Invalid/missing token
    /// yields a 401-like error. Without auth — fall back to the static caller.
    fn resolve_caller(&self, ctx: &ExecutorContext) -> Result<Caller, A2AError> {
        let Some(policy) = &self.auth else {
            return Ok(self.caller.clone());
        };
        let token = ctx
            .service_params
            .get("authorization")
            .and_then(|values| values.first())
            .and_then(|value| value.strip_prefix("Bearer "));
        let Some(token) = token else {
            return Err(A2AError::invalid_request("missing bearer token"));
        };
        policy
            .resolve(token)
            .ok_or_else(|| A2AError::invalid_request("invalid bearer token"))
    }

    async fn create_and_subscribe(
        &self,
        ctx: &ExecutorContext,
    ) -> Result<(TaskId, adapter_core::TaskSubscription), A2AError> {
        let task_id = ctx
            .task_id
            .parse::<TaskId>()
            .map_err(|_| A2AError::invalid_request("task_id must be a UUID"))?;
        let session_id = ctx.context_id.parse::<uuid::Uuid>().ok();
        let request = InvokeRequest {
            task_id: Some(task_id),
            agent_id: None,
            skill_id: None,
            idempotency_key: ctx.task_id.clone(),
            session_id,
            input: a2a_message_to_parts(ctx.message.as_ref())?,
            context: ctx
                .metadata
                .clone()
                .map(serde_json::to_value)
                .transpose()
                .map_err(|e| A2AError::internal(format!("invalid metadata: {e}")))?
                .unwrap_or(serde_json::Value::Null),
            deadline: None,
        };
        let caller = self.resolve_caller(ctx)?;
        let result = self
            .core
            .dispatch(caller, CoreCommand::Invoke(request))
            .await
            .map_err(core_error_to_a2a)?;
        let task_id = match result {
            adapter_core::DispatchResult::Created(s)
            | adapter_core::DispatchResult::Existing(s) => s.task_id,
            _ => return Err(A2AError::internal("unexpected core result for invoke")),
        };
        let subscription = self
            .core
            .subscribe(task_id, 0)
            .await
            .map_err(core_error_to_a2a)?;
        Ok((task_id, subscription))
    }
}

#[async_trait::async_trait]
#[allow(clippy::needless_return)]
impl AgentExecutor for AdapterAgentExecutor {
    fn execute(
        &self,
        ctx: ExecutorContext,
    ) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        // Stream state: first initialization (task creation + subscription),
        // then history from subscription.history, then live broadcast.
        enum State {
            Init,
            Ready(adapter_core::TaskSubscription),
            Done,
        }
        let this = self.clone();
        Box::pin(futures_util::stream::unfold(
            (this, State::Init, ctx),
            |(this, state, ctx)| async move {
                let mut state = match state {
                    State::Init => match this.create_and_subscribe(&ctx).await {
                        Ok((_task_id, sub)) => State::Ready(sub),
                        Err(e) => {
                            return Some((Err(e), (this, State::Done, ctx)));
                        }
                    },
                    other => other,
                };
                // Yield the next item: history first, then live.
                match &mut state {
                    State::Ready(sub) => {
                        if !sub.history.is_empty() {
                            let event = sub.history.remove(0);
                            return Some((
                                Ok(event_to_stream_response(&event)),
                                (this, state, ctx),
                            ));
                        }
                        loop {
                            match sub.receiver.recv().await {
                                Ok(event) => {
                                    // Duplicate: the event was already yielded from history
                                    // (it landed in both broadcast and store before history was read).
                                    if sub
                                        .history_end_seq
                                        .is_some_and(|end| event.seq <= end)
                                    {
                                        continue;
                                    }
                                    let item = event_to_stream_response(&event);
                                    let terminal = matches!(
                                        event.kind,
                                        adapter_model::CoreEventKind::Completed { .. }
                                            | adapter_model::CoreEventKind::Failed { .. }
                                            | adapter_model::CoreEventKind::Cancelled
                                    );
                                    if terminal {
                                        state = State::Done;
                                    }
                                    return Some((Ok(item), (this, state, ctx)));
                                }
                                Err(broadcast::error::RecvError::Closed) => {
                                    state = State::Done;
                                    return Some((
                                        Ok(terminal_stream_response(&ctx)),
                                        (this, state, ctx),
                                    ));
                                }
                                Err(broadcast::error::RecvError::Lagged(_)) => {
                                    // gap: the client must resume from the store.
                                    // There is no specific A2A code for "stream lagged"
                                    // (see a2a/src/errors.rs, codes): use
                                    // INTERNAL_ERROR + TypedDetail with reason so the
                                    // client can recognize the resume signal programmatically,
                                    // not by the message text.
                                    let detail = a2a::errordetails::TypedDetail::from_struct(
                                        HashMap::from([(
                                            "reason".to_string(),
                                            serde_json::json!("stream_lagged"),
                                        )]),
                                    );
                                    let err = A2AError::internal(
                                        "subscription fell behind task history; resume with a cursor",
                                    )
                                    .with_details(vec![detail]);
                                    state = State::Done;
                                    return Some((Err(err), (this, state, ctx)));
                                }
                            }
                        }
                    }
                    State::Done | State::Init => return None,
                }
            },
        ))
        .boxed()
    }

    fn cancel(&self, ctx: ExecutorContext) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        let task_id = match ctx.task_id.parse::<TaskId>() {
            Ok(id) => id,
            Err(_) => {
                return Box::pin(futures_util::stream::once(async move {
                    Err(A2AError::invalid_request("task_id must be a UUID"))
                }));
            }
        };
        let core = self.core.clone();
        let caller = match self.resolve_caller(&ctx) {
            Ok(caller) => caller,
            Err(error) => {
                return Box::pin(futures_util::stream::once(async move { Err(error) }));
            }
        };
        Box::pin(futures_util::stream::once(async move {
            let result = core
                .dispatch(
                    caller,
                    CoreCommand::Cancel {
                        task_id,
                        reason: None,
                    },
                )
                .await
                .map_err(core_error_to_a2a)?;
            Ok(task_snapshot_to_stream(&result))
        }))
    }
}

impl Clone for AdapterAgentExecutor {
    fn clone(&self) -> Self {
        Self {
            core: self.core.clone(),
            caller: self.caller.clone(),
            auth: self.auth.clone(),
        }
    }
}

fn a2a_message_to_parts(message: Option<&Message>) -> Result<Vec<AdapterPart>, A2AError> {
    let Some(message) = message else {
        return Ok(Vec::new());
    };
    message
        .parts
        .iter()
        .map(|part| match &part.content {
            PartContent::Text(text) => Ok(AdapterPart::Text { text: text.clone() }),
            PartContent::Raw(bytes) => Ok(AdapterPart::Json {
                value: serde_json::Value::String(String::from_utf8_lossy(bytes).into_owned()),
            }),
            PartContent::Url(url) => Ok(AdapterPart::FileRef {
                uri: url.clone(),
                mime_type: part.media_type.clone(),
            }),
            PartContent::Data(value) => Ok(AdapterPart::Json {
                value: value.clone(),
            }),
        })
        .collect()
}

/// Convert a CoreEvent into an A2A StreamResponse.
fn event_to_stream_response(event: &adapter_core::CoreEvent) -> StreamResponse {
    let task_id = event.task_id.to_string();
    let context_id = event.task_id.to_string();
    match &event.kind {
        adapter_model::CoreEventKind::Accepted { .. } => {
            status_update(task_id, context_id, TaskState::Working, None)
        }
        adapter_model::CoreEventKind::Progress { message, .. } => status_update(
            task_id,
            context_id,
            TaskState::Working,
            Some(message.clone()),
        ),
        adapter_model::CoreEventKind::InputRequired { request } => status_update(
            task_id,
            context_id,
            TaskState::InputRequired,
            Some(request.question.clone()),
        ),
        adapter_model::CoreEventKind::Artifact { artifact } => {
            StreamResponse::ArtifactUpdate(TaskArtifactUpdateEvent {
                task_id: task_id.clone(),
                context_id,
                artifact: Artifact {
                    artifact_id: artifact.id.clone(),
                    name: Some(artifact.name.clone()),
                    description: None,
                    parts: vec![Part {
                        content: artifact
                            .uri
                            .clone()
                            .map(PartContent::Url)
                            .unwrap_or(PartContent::Text(String::new())),
                        filename: None,
                        media_type: Some(artifact.mime_type.clone()),
                        metadata: None,
                    }],
                    metadata: None,
                    extensions: None,
                },
                append: None,
                last_chunk: None,
                metadata: None,
            })
        }
        adapter_model::CoreEventKind::Completed { output } => {
            let message = Message::new(
                Role::Agent,
                output.iter().map(adapter_part_to_a2a).collect(),
            );
            task_completed(task_id, context_id, Some(message))
        }
        adapter_model::CoreEventKind::Failed { error } => task_failed(
            task_id,
            context_id,
            Some(Message::new(
                Role::Agent,
                vec![Part::text(error.message.clone())],
            )),
        ),
        // CancelRequested — cancellation has been requested, the task may still
        // finish useful work; this is NOT a terminal state (unlike
        // Cancelled). A2A stream terminality is given only by Cancelled.
        adapter_model::CoreEventKind::CancelRequested { .. } => status_update(
            task_id,
            context_id,
            TaskState::Working,
            Some("cancellation requested".into()),
        ),
        adapter_model::CoreEventKind::Cancelled => task_canceled(task_id, context_id),
    }
}

fn status_update(
    task_id: String,
    context_id: String,
    state: TaskState,
    message: Option<String>,
) -> StreamResponse {
    StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
        task_id,
        context_id,
        status: TaskStatus {
            state,
            message: message.map(|text| Message::new(Role::Agent, vec![Part::text(text)])),
            timestamp: Some(chrono::Utc::now()),
        },
        metadata: None,
    })
}

fn task_completed(task_id: String, context_id: String, message: Option<Message>) -> StreamResponse {
    StreamResponse::Task(Task {
        id: task_id,
        context_id,
        status: TaskStatus {
            state: TaskState::Completed,
            message,
            timestamp: Some(chrono::Utc::now()),
        },
        artifacts: None,
        history: None,
        metadata: None,
    })
}

fn task_failed(task_id: String, context_id: String, message: Option<Message>) -> StreamResponse {
    StreamResponse::Task(Task {
        id: task_id,
        context_id,
        status: TaskStatus {
            state: TaskState::Failed,
            message,
            timestamp: Some(chrono::Utc::now()),
        },
        artifacts: None,
        history: None,
        metadata: None,
    })
}

fn task_canceled(task_id: String, context_id: String) -> StreamResponse {
    StreamResponse::Task(Task {
        id: task_id,
        context_id,
        status: TaskStatus {
            state: TaskState::Canceled,
            message: None,
            timestamp: Some(chrono::Utc::now()),
        },
        artifacts: None,
        history: None,
        metadata: None,
    })
}

fn terminal_stream_response(ctx: &ExecutorContext) -> StreamResponse {
    StreamResponse::Task(Task {
        id: ctx.task_id.clone(),
        context_id: ctx.context_id.clone(),
        status: TaskStatus {
            state: TaskState::Canceled,
            message: None,
            timestamp: Some(chrono::Utc::now()),
        },
        artifacts: None,
        history: None,
        metadata: None,
    })
}

fn adapter_part_to_a2a(part: &AdapterPart) -> Part {
    match part {
        AdapterPart::Text { text } => Part::text(text.clone()),
        AdapterPart::Json { value } => Part::data(value.clone()),
        AdapterPart::FileRef { uri, mime_type } => {
            Part::url(uri.clone()).with_media_type(mime_type.clone().unwrap_or_default())
        }
    }
}

fn task_snapshot_to_stream(result: &adapter_core::DispatchResult) -> StreamResponse {
    let snapshot = match result {
        adapter_core::DispatchResult::Created(s)
        | adapter_core::DispatchResult::Existing(s)
        | adapter_core::DispatchResult::Status(s)
        | adapter_core::DispatchResult::CancelRequested(s)
        | adapter_core::DispatchResult::InputAccepted(s) => s,
    };
    StreamResponse::Task(Task {
        id: snapshot.task_id.to_string(),
        context_id: snapshot
            .session_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| snapshot.task_id.to_string()),
        status: TaskStatus {
            state: map_task_state(snapshot.state),
            message: None,
            timestamp: Some(snapshot.updated_at),
        },
        artifacts: None,
        history: None,
        metadata: None,
    })
}

fn map_task_state(state: adapter_model::TaskState) -> TaskState {
    use adapter_model::TaskState as S;
    match state {
        S::Created | S::Accepted | S::Running => TaskState::Working,
        S::WaitingForInput => TaskState::InputRequired,
        // CancelRequested — cancellation requested but not completed (not terminal);
        // only Cancelled is terminal for A2A.
        S::CancelRequested => TaskState::Working,
        S::Cancelled => TaskState::Canceled,
        S::Completed => TaskState::Completed,
        S::Failed => TaskState::Failed,
    }
}

fn core_error_to_a2a(error: CoreError) -> A2AError {
    match error {
        CoreError::InvalidRequest(msg) => A2AError::invalid_request(msg),
        CoreError::AgentNotFound(id) => A2AError::invalid_request(format!("agent not found: {id}")),
        CoreError::NoEligibleAgent => A2AError::invalid_request("no eligible agent"),
        CoreError::ResourceExhausted(msg) => A2AError::internal(msg),
        CoreError::Driver(msg) => A2AError::internal(msg),
        CoreError::Timeout => A2AError::internal("task timed out"),
        CoreError::Store(e) => A2AError::internal(e.to_string()),
    }
}

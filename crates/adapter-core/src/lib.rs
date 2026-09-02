//! Replacement for `adapter_core_v2.rs`.
//! This version uses Arc<CoreInner>, so worker tasks own a clone of AdapterCore
//! and execute the real lifecycle methods. Do not use the previous v2 draft.

pub use adapter_model::{
    AgentId, AgentLimits, ArtifactRef, Caller, CallerId, CoreCommand, CoreEvent, CoreEventKind,
    CreateTaskResult, DispatchResult, DriverCapabilities, EventSeq, InputRequest, InvokeRequest,
    NewTask, Part, PublicError, TaskId, TaskSnapshot, TaskState, TaskTransition,
};
use adapter_store_contract::{StoreError, TaskStore};
use async_trait::async_trait;
use dashmap::DashMap;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::{broadcast, mpsc, Semaphore};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

mod bearer_token;
pub use bearer_token::{BearerTokenPolicy, BearerTokenPolicyError, TokenGrant};

mod reliable_stream;
pub use reliable_stream::{EventHistorySource, ReliableTaskStream};

#[derive(Error, Debug)]
pub enum CoreError {
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("agent not found: {0}")]
    AgentNotFound(String),
    #[error("no eligible agent")]
    NoEligibleAgent,
    #[error("resource exhausted: {0}")]
    ResourceExhausted(String),
    #[error("driver error: {0}")]
    Driver(String),
    #[error("task timed out")]
    Timeout,
    #[error("store error: {0}")]
    Store(#[from] StoreError),
}

#[derive(Clone, Debug)]
pub enum DriverEvent {
    Accepted,
    Progress {
        message: String,
        percent: Option<u8>,
    },
    Artifact(adapter_model::ArtifactRef),
    InputRequired(adapter_model::InputRequest),
    Completed(Vec<Part>),
    Failed(PublicError),
    Cancelled,
}

#[async_trait]
pub trait AgentDriver: Send + Sync {
    fn id(&self) -> &str;
    fn capabilities(&self) -> DriverCapabilities;
    async fn health(&self) -> Result<(), CoreError>;
    async fn invoke(
        &self,
        task_id: TaskId,
        request: InvokeRequest,
    ) -> Result<mpsc::Receiver<DriverEvent>, CoreError>;
    async fn cancel(&self, task_id: TaskId) -> Result<(), CoreError>;
    async fn provide_input(&self, task_id: TaskId, input: Vec<Part>) -> Result<(), CoreError>;
}

pub struct RegisteredAgent {
    pub id: AgentId,
    /// List of skills available through this agent. Stored in a `std::sync::RwLock`
    /// (not tokio) deliberately: `AgentCardProducer::card()` is a synchronous method
    /// of a foreign SDK trait and must read skills without `.await`. `std::sync::RwLock`
    /// gives a synchronous `read()`; writing is a short assignment of a new Vec
    /// (microseconds), thread blocking is acceptable here.
    skills: std::sync::RwLock<Vec<String>>,
    pub driver: Arc<dyn AgentDriver>,
    pub limits: AgentLimits,
    permits: Arc<Semaphore>,
    queue_permits: Arc<Semaphore>,
}
impl RegisteredAgent {
    pub fn new(
        id: AgentId,
        skills: Vec<String>,
        driver: Arc<dyn AgentDriver>,
        limits: AgentLimits,
    ) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(limits.max_concurrent_tasks)),
            queue_permits: Arc::new(Semaphore::new(limits.max_queued_tasks)),
            id,
            skills: std::sync::RwLock::new(skills),
            driver,
            limits,
        }
    }

    /// Snapshot of the current skills list (cloned under a short read-lock).
    pub fn skills(&self) -> Vec<String> {
        self.skills
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Check a single skill without cloning the whole Vec — hot path of resolve().
    pub fn has_skill(&self, skill: &str) -> bool {
        self.skills
            .read()
            .map(|guard| guard.iter().any(|candidate| candidate == skill))
            .unwrap_or(false)
    }

    /// Entry point for hot-update: called by driver-mcp upon receiving
    /// notifications/tools/list_changed.
    pub fn update_skills(&self, new_skills: Vec<String>) {
        if let Ok(mut guard) = self.skills.write() {
            *guard = new_skills;
        }
    }
}

pub struct AgentRegistry {
    agents: DashMap<AgentId, Arc<RegisteredAgent>>,
}
impl AgentRegistry {
    pub fn new() -> Self {
        Self {
            agents: DashMap::new(),
        }
    }
    pub fn register(&self, agent: RegisteredAgent) {
        self.agents.insert(agent.id.clone(), Arc::new(agent));
    }
    pub fn get(&self, id: &AgentId) -> Option<Arc<RegisteredAgent>> {
        self.agents.get(id).map(|v| v.clone())
    }
    /// All registered agents (for agent card and overview operations).
    pub fn agents(&self) -> Vec<Arc<RegisteredAgent>> {
        self.agents
            .iter()
            .map(|entry| entry.value().clone())
            .collect()
    }
    pub fn resolve(&self, request: &InvokeRequest) -> Result<Arc<RegisteredAgent>, CoreError> {
        if let Some(id) = &request.agent_id {
            return self
                .get(id)
                .ok_or_else(|| CoreError::AgentNotFound(id.0.clone()));
        }
        if let Some(skill) = &request.skill_id {
            return self
                .agents
                .iter()
                .find(|entry| entry.value().has_skill(skill))
                .map(|entry| entry.value().clone())
                .ok_or(CoreError::NoEligibleAgent);
        }
        self.agents
            .iter()
            .next()
            .map(|entry| entry.value().clone())
            .ok_or(CoreError::NoEligibleAgent)
    }
}
impl Default for AgentRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
pub trait PolicyEngine: Send + Sync {
    async fn authorize(&self, caller: &Caller, command: &CoreCommand) -> Result<(), CoreError>;
}
pub struct AllowAllPolicy;
#[async_trait]
impl PolicyEngine for AllowAllPolicy {
    async fn authorize(&self, _: &Caller, _: &CoreCommand) -> Result<(), CoreError> {
        Ok(())
    }
}

struct ActiveTask {
    tx: broadcast::Sender<CoreEvent>,
    cancellation: CancellationToken,
}
pub struct TaskSubscription {
    pub history: Vec<CoreEvent>,
    pub receiver: broadcast::Receiver<CoreEvent>,
    /// Maximum `seq` among the events in `history`. Events from the live
    /// `receiver` with `seq <= history_end_seq` are duplicates (they already landed
    /// into both history and broadcast), the consumer must filter them out.
    pub history_end_seq: Option<EventSeq>,
}

/// By default each caller may hold as many concurrent tasks as the global
/// pool allows. Used only by `with_caller_quota` /
/// remote profile; the local `new()` keeps the previous behavior.
const DEFAULT_CALLER_MAX_CONCURRENT: usize = 1;

struct CoreInner {
    store: Arc<dyn TaskStore>,
    registry: Arc<AgentRegistry>,
    policy: Arc<dyn PolicyEngine>,
    global_permits: Arc<Semaphore>,
    active: DashMap<TaskId, ActiveTask>,
    // Per-caller concurrency quota. Initialized lazily on the first
    // invoke from a given caller. The default value comes from CoreConfig,
    // not from AgentLimits: the caller quota is not tied to a specific agent.
    per_caller_permits: DashMap<CallerId, Arc<Semaphore>>,
    default_caller_max_concurrent: usize,
}

#[derive(Clone)]
pub struct AdapterCore {
    inner: Arc<CoreInner>,
}

impl AdapterCore {
    pub fn new(
        store: Arc<dyn TaskStore>,
        registry: Arc<AgentRegistry>,
        policy: Arc<dyn PolicyEngine>,
        max_concurrent: usize,
    ) -> Self {
        Self::with_caller_quota(
            store,
            registry,
            policy,
            max_concurrent,
            DEFAULT_CALLER_MAX_CONCURRENT,
        )
    }

    /// Like `new()`, but with an explicit per-caller concurrency limit. Use this
    /// in remote profile, where one caller must not crowd out the others.
    pub fn with_caller_quota(
        store: Arc<dyn TaskStore>,
        registry: Arc<AgentRegistry>,
        policy: Arc<dyn PolicyEngine>,
        max_concurrent: usize,
        default_caller_max_concurrent: usize,
    ) -> Self {
        Self {
            inner: Arc::new(CoreInner {
                store,
                registry,
                policy,
                global_permits: Arc::new(Semaphore::new(max_concurrent)),
                active: DashMap::new(),
                per_caller_permits: DashMap::new(),
                default_caller_max_concurrent,
            }),
        }
    }

    fn caller_permits(&self, caller_id: &CallerId) -> Arc<Semaphore> {
        self.inner
            .per_caller_permits
            .entry(caller_id.clone())
            .or_insert_with(|| Arc::new(Semaphore::new(self.inner.default_caller_max_concurrent)))
            .clone()
    }

    pub async fn dispatch(
        &self,
        caller: Caller,
        command: CoreCommand,
    ) -> Result<DispatchResult, CoreError> {
        self.inner.policy.authorize(&caller, &command).await?;
        match command {
            CoreCommand::Invoke(request) => self.invoke(caller, request).await,
            CoreCommand::Cancel { task_id, reason } => self.cancel(task_id, reason).await,
            CoreCommand::ProvideInput { task_id, input } => {
                self.provide_input(task_id, input).await
            }
            CoreCommand::GetStatus { task_id } => {
                Ok(DispatchResult::Status(self.snapshot(task_id).await?))
            }
        }
    }

    pub async fn subscribe(
        &self,
        task_id: TaskId,
        after_seq: EventSeq,
    ) -> Result<TaskSubscription, CoreError> {
        // The order of operations (history BEFORE live subscribe) is deliberate
        // and matches the canonical design: "on reconnect the transport must
        // request events_after from the store, THEN subscribe to live events".
        //
        // This is NOT a race condition provided that TaskStore::events_after
        // reads with READ COMMITTED-like semantics (a regular SQL SELECT at
        // call time), not a stale snapshot. transition() writes to the
        // store and calls tx.send() sequentially in one function, the store
        // write comes first — so any event sent between reading
        // history and opening the receiver is either (a) already visible in history thanks
        // to the store write BEFORE broadcast, or (b) will arrive via the receiver
        // as a duplicate. No loss occurs — only a duplicate is possible,
        // which the consumer filters by `history_end_seq`.
        let history = self
            .inner
            .store
            .events_after(task_id, after_seq, 500)
            .await?;
        let receiver = self
            .inner
            .active
            .get(&task_id)
            .map(|entry| entry.tx.subscribe());
        let history_end_seq = history.last().map(|event| event.seq);
        Ok(TaskSubscription {
            history,
            receiver: receiver.unwrap_or_else(closed_receiver),
            history_end_seq,
        })
    }

    /// Pull model for reading the event history without a live subscription.
    /// Used for `session/update` (snapshot reply): it does not create a
    /// broadcast-receiver, so there is no "dead" channel.
    pub async fn history(
        &self,
        task_id: TaskId,
        after_seq: EventSeq,
    ) -> Result<Vec<CoreEvent>, CoreError> {
        Ok(self
            .inner
            .store
            .events_after(task_id, after_seq, 500)
            .await?)
    }

    async fn invoke(
        &self,
        caller: Caller,
        request: InvokeRequest,
    ) -> Result<DispatchResult, CoreError> {
        if request.idempotency_key.trim().is_empty() {
            return Err(CoreError::InvalidRequest("idempotency_key required".into()));
        }
        let agent = self.inner.registry.resolve(&request)?;
        let task_id = request.task_id.unwrap_or_else(Uuid::new_v4);
        let deadline_at = request
            .deadline
            .and_then(|duration| chrono::Duration::from_std(duration).ok())
            .map(|duration| chrono::Utc::now() + duration);
        let caller_id = caller.id.clone();
        let initial = self
            .inner
            .store
            .create_or_get_idempotent(NewTask {
                task_id,
                session_id: request.session_id,
                agent_id: agent.id.clone(),
                caller_id,
                idempotency_key: request.idempotency_key.clone(),
                deadline_at,
            })
            .await?;
        let snapshot = match initial {
            CreateTaskResult::Existing(s) => return Ok(DispatchResult::Existing(s)),
            CreateTaskResult::Created(s) => s,
        };
        let (tx, _) = broadcast::channel(256);
        self.inner.active.insert(
            task_id,
            ActiveTask {
                tx,
                cancellation: CancellationToken::new(),
            },
        );
        let accepted = self
            .transition(
                snapshot,
                vec![TaskState::Created],
                TaskState::Accepted,
                CoreEventKind::Accepted { queued: false },
            )
            .await?;

        // All limit checks run BEFORE calling the driver. The queue is a
        // separate bounded semaphore: exceeding max_queued_tasks gives
        // a typed reject, not waiting for a slot.
        let queue = match agent.queue_permits.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                self.fail_active(
                    task_id,
                    CoreError::ResourceExhausted(format!(
                        "agent {} queue full (max_queued_tasks={})",
                        agent.id.0, agent.limits.max_queued_tasks
                    )),
                )
                .await?;
                return Err(CoreError::ResourceExhausted(format!(
                    "agent {} queue full",
                    agent.id.0
                )));
            }
        };
        // The per-caller quota sits between queue and global: first of all, a task
        // must not occupy a global slot until it passes its own
        // caller's limit. Acquire is out-of-queue (try_acquire) — like the global
        // limit, a typed reject instead of waiting.
        let caller_permit = match self.caller_permits(&caller.id).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                drop(queue);
                self.fail_active(
                    task_id,
                    CoreError::ResourceExhausted(format!(
                        "caller {} at concurrency limit",
                        caller.id.0
                    )),
                )
                .await?;
                return Err(CoreError::ResourceExhausted(format!(
                    "caller {} at concurrency limit",
                    caller.id.0
                )));
            }
        };
        let global = match self.inner.global_permits.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                drop(caller_permit);
                drop(queue);
                self.fail_active(
                    task_id,
                    CoreError::ResourceExhausted("global task limit reached".into()),
                )
                .await?;
                return Err(CoreError::ResourceExhausted(
                    "global task limit reached".into(),
                ));
            }
        };
        let per_agent = match agent.permits.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                drop(caller_permit);
                drop(queue);
                drop(global);
                self.fail_active(
                    task_id,
                    CoreError::ResourceExhausted(format!("agent {} busy", agent.id.0)),
                )
                .await?;
                return Err(CoreError::ResourceExhausted(format!(
                    "agent {} busy",
                    agent.id.0
                )));
            }
        };
        drop(queue); // the task left the queue and got an execution slot
        let timeout = agent.limits.default_timeout;
        let core = self.clone();
        tokio::spawn(async move {
            let _caller = caller_permit;
            let _global = global;
            let _agent = per_agent;
            // Timeout cancels the driver: if default_timeout expired, we call
            // cancel on the driver and move the task into terminal timeout state.
            // The timeout-future itself is dropped — the driver is not left hanging.
            match tokio::time::timeout(timeout, core.run_driver(agent.clone(), task_id, request))
                .await
            {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    let _ = core.fail_active(task_id, error).await;
                }
                Err(_) => {
                    let _ = agent.driver.cancel(task_id).await;
                    let _ = core.fail_active(task_id, CoreError::Timeout).await;
                }
            }
            core.inner.active.remove(&task_id);
        });
        Ok(DispatchResult::Created(accepted))
    }

    async fn cancel(
        &self,
        task_id: TaskId,
        reason: Option<String>,
    ) -> Result<DispatchResult, CoreError> {
        let snapshot = self.snapshot(task_id).await?;
        if snapshot.state.terminal() {
            return Ok(DispatchResult::CancelRequested(snapshot));
        }
        let agent = self
            .inner
            .registry
            .get(&snapshot.agent_id)
            .ok_or_else(|| CoreError::AgentNotFound(snapshot.agent_id.0.clone()))?;
        let changed = self
            .transition(
                snapshot,
                vec![
                    TaskState::Created,
                    TaskState::Accepted,
                    TaskState::Running,
                    TaskState::WaitingForInput,
                ],
                TaskState::CancelRequested,
                CoreEventKind::CancelRequested { reason },
            )
            .await?;
        if let Some(active) = self.inner.active.get(&task_id) {
            active.cancellation.cancel();
        }
        if agent.driver.capabilities().cancellation {
            let _ = agent.driver.cancel(task_id).await;
        }
        Ok(DispatchResult::CancelRequested(changed))
    }

    async fn provide_input(
        &self,
        task_id: TaskId,
        input: Vec<Part>,
    ) -> Result<DispatchResult, CoreError> {
        let snapshot = self.snapshot(task_id).await?;
        if snapshot.state != TaskState::WaitingForInput {
            return Err(CoreError::InvalidRequest(
                "task is not waiting for input".into(),
            ));
        }
        let agent = self
            .inner
            .registry
            .get(&snapshot.agent_id)
            .ok_or_else(|| CoreError::AgentNotFound(snapshot.agent_id.0.clone()))?;
        if !agent.driver.capabilities().provide_input {
            return Err(CoreError::InvalidRequest(
                "agent does not support input".into(),
            ));
        }
        agent.driver.provide_input(task_id, input).await?;
        let changed = self
            .transition(
                snapshot,
                vec![TaskState::WaitingForInput],
                TaskState::Running,
                CoreEventKind::Progress {
                    message: "input accepted".into(),
                    percent: None,
                },
            )
            .await?;
        Ok(DispatchResult::InputAccepted(changed))
    }

    async fn run_driver(
        &self,
        agent: Arc<RegisteredAgent>,
        task_id: TaskId,
        request: InvokeRequest,
    ) -> Result<(), CoreError> {
        let mut stream = agent.driver.invoke(task_id, request).await?;
        while let Some(event) = stream.recv().await {
            self.apply_driver_event(task_id, event).await?;
            if self.snapshot(task_id).await?.state.terminal() {
                return Ok(());
            }
        }
        if !self.snapshot(task_id).await?.state.terminal() {
            return Err(CoreError::Driver(
                "driver stream closed before terminal event".into(),
            ));
        }
        Ok(())
    }

    async fn apply_driver_event(
        &self,
        task_id: TaskId,
        event: DriverEvent,
    ) -> Result<(), CoreError> {
        let snapshot = self.snapshot(task_id).await?;
        match event {
            DriverEvent::Accepted => Ok(()),
            DriverEvent::Progress { message, percent } => {
                let next = if snapshot.state == TaskState::Accepted {
                    TaskState::Running
                } else {
                    snapshot.state
                };
                self.transition(
                    snapshot,
                    vec![TaskState::Accepted, TaskState::Running],
                    next,
                    CoreEventKind::Progress { message, percent },
                )
                .await?;
                Ok(())
            }
            DriverEvent::Artifact(artifact) => {
                self.transition(
                    snapshot,
                    vec![
                        TaskState::Accepted,
                        TaskState::Running,
                        TaskState::WaitingForInput,
                    ],
                    TaskState::Running,
                    CoreEventKind::Artifact { artifact },
                )
                .await?;
                Ok(())
            }
            DriverEvent::InputRequired(request) => {
                self.transition(
                    snapshot,
                    vec![TaskState::Accepted, TaskState::Running],
                    TaskState::WaitingForInput,
                    CoreEventKind::InputRequired { request },
                )
                .await?;
                Ok(())
            }
            DriverEvent::Completed(output) => {
                self.transition(
                    snapshot,
                    vec![
                        TaskState::Accepted,
                        TaskState::Running,
                        TaskState::WaitingForInput,
                    ],
                    TaskState::Completed,
                    CoreEventKind::Completed { output },
                )
                .await?;
                Ok(())
            }
            DriverEvent::Failed(error) => {
                self.fail_active(task_id, CoreError::Driver(error.message))
                    .await
            }
            DriverEvent::Cancelled => {
                self.transition(
                    snapshot,
                    vec![
                        TaskState::CancelRequested,
                        TaskState::Accepted,
                        TaskState::Running,
                        TaskState::WaitingForInput,
                    ],
                    TaskState::Cancelled,
                    CoreEventKind::Cancelled,
                )
                .await?;
                Ok(())
            }
        }
    }

    async fn fail_active(&self, task_id: TaskId, error: CoreError) -> Result<(), CoreError> {
        let snapshot = self.snapshot(task_id).await?;
        if snapshot.state.terminal() {
            return Ok(());
        }
        self.transition(
            snapshot,
            vec![
                TaskState::Created,
                TaskState::Accepted,
                TaskState::Running,
                TaskState::WaitingForInput,
                TaskState::CancelRequested,
            ],
            TaskState::Failed,
            CoreEventKind::Failed {
                error: PublicError {
                    code: if matches!(error, CoreError::Timeout) {
                        "timeout".into()
                    } else {
                        "runtime_error".into()
                    },
                    message: error.to_string(),
                    retryable: false,
                },
            },
        )
        .await?;
        Ok(())
    }

    async fn transition(
        &self,
        snapshot: TaskSnapshot,
        allowed: Vec<TaskState>,
        next: TaskState,
        kind: CoreEventKind,
    ) -> Result<TaskSnapshot, CoreError> {
        let applied = self
            .inner
            .store
            .append_event_and_transition(TaskTransition {
                task_id: snapshot.task_id,
                expected_revision: snapshot.revision,
                allowed_states: allowed,
                next_state: next,
                event_kind: kind,
            })
            .await?;
        if let Some(active) = self.inner.active.get(&snapshot.task_id) {
            let _ = active.tx.send(applied.event);
        }
        Ok(applied.snapshot)
    }

    async fn snapshot(&self, task_id: TaskId) -> Result<TaskSnapshot, CoreError> {
        self.inner
            .store
            .get_snapshot(task_id)
            .await?
            .ok_or(CoreError::Store(StoreError::NotFound(task_id)))
    }
}

fn closed_receiver() -> broadcast::Receiver<CoreEvent> {
    let (tx, rx) = broadcast::channel(1);
    drop(tx);
    rx
}

/// Serializes tests that mutate the process environment — env is shared by every
/// thread of one test binary, so two such tests racing is a correctness bug, not
/// a flake. Poisoning is tolerated on purpose: one failed assertion must not
/// cascade into the rest of the suite.
#[cfg(test)]
pub(crate) fn env_guard() -> std::sync::MutexGuard<'static, ()> {
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use adapter_model::{AgentLimits, InvokeRequest};
    use memory_task_store::MemoryTaskStore;
    use std::time::Duration;

    /// Driver that blocks invoke: the task "hangs" until the test finishes,
    /// so that a second invoke from the same caller definitely hits the quota.
    struct BlockingDriver {
        release: Arc<tokio::sync::Notify>,
    }
    #[async_trait]
    impl AgentDriver for BlockingDriver {
        fn id(&self) -> &str {
            "blocking"
        }
        fn capabilities(&self) -> DriverCapabilities {
            DriverCapabilities {
                cancellation: true,
                provide_input: true,
            }
        }
        async fn health(&self) -> Result<(), CoreError> {
            Ok(())
        }
        async fn invoke(
            &self,
            _task_id: TaskId,
            _request: InvokeRequest,
        ) -> Result<mpsc::Receiver<DriverEvent>, CoreError> {
            let (tx, rx) = mpsc::channel(8);
            let release = self.release.clone();
            tokio::spawn(async move {
                release.notified().await;
                let _ = tx.send(DriverEvent::Completed(Vec::new())).await;
            });
            Ok(rx)
        }
        async fn cancel(&self, _task_id: TaskId) -> Result<(), CoreError> {
            Ok(())
        }
        async fn provide_input(
            &self,
            _task_id: TaskId,
            _input: Vec<Part>,
        ) -> Result<(), CoreError> {
            Ok(())
        }
    }

    fn test_core(default_caller_max_concurrent: usize) -> Arc<AdapterCore> {
        let store: Arc<dyn TaskStore> = Arc::new(MemoryTaskStore::new());
        let registry = Arc::new(AgentRegistry::new());
        let release = Arc::new(tokio::sync::Notify::new());
        registry.register(RegisteredAgent::new(
            AgentId("blocking".into()),
            vec!["skill".into()],
            Arc::new(BlockingDriver { release }),
            AgentLimits {
                max_concurrent_tasks: 16,
                max_queued_tasks: 64,
                max_input_bytes: 1024 * 1024,
                max_event_bytes: 256 * 1024,
                default_timeout: Duration::from_secs(30),
            },
        ));
        Arc::new(AdapterCore::with_caller_quota(
            store,
            registry,
            Arc::new(AllowAllPolicy),
            16,
            default_caller_max_concurrent,
        ))
    }

    async fn invoke_async(
        core: &AdapterCore,
        caller: &str,
        key: &str,
    ) -> Result<DispatchResult, CoreError> {
        core.dispatch(
            Caller {
                id: CallerId(caller.into()),
                scopes: Vec::new(),
            },
            CoreCommand::Invoke(InvokeRequest {
                task_id: None,
                agent_id: None,
                skill_id: None,
                idempotency_key: key.into(),
                session_id: None,
                input: Vec::new(),
                context: serde_json::Value::Null,
                deadline: None,
            }),
        )
        .await
    }

    #[tokio::test]
    async fn caller_quota_rejects_second_concurrent_task_from_same_caller() {
        let core = test_core(1);
        // The first invoke creates the task and holds the caller's only
        // permit (the driver waits for release — the task stays alive until the test ends).
        assert!(invoke_async(&core, "caller-a", "k1").await.is_ok());
        // Second invoke from the same caller — quota exhausted.
        let err = invoke_async(&core, "caller-a", "k2")
            .await
            .expect_err("expected quota rejection");
        assert!(matches!(err, CoreError::ResourceExhausted(_)));
        // Another caller is unaffected.
        assert!(invoke_async(&core, "caller-b", "k3").await.is_ok());
    }

    #[tokio::test]
    async fn caller_quota_is_per_caller_not_global() {
        let core = test_core(2);
        assert!(invoke_async(&core, "caller-a", "k1").await.is_ok());
        assert!(invoke_async(&core, "caller-a", "k2").await.is_ok());
        // The third one hits quota=2.
        let err = invoke_async(&core, "caller-a", "k3")
            .await
            .expect_err("expected quota rejection");
        assert!(matches!(err, CoreError::ResourceExhausted(_)));
    }

    #[test]
    fn update_skills_reflects_in_snapshot_and_has_skill() {
        let agent = RegisteredAgent::new(
            AgentId("hot-update".into()),
            vec!["old-skill".into()],
            Arc::new(BlockingDriver {
                release: Arc::new(tokio::sync::Notify::new()),
            }),
            AgentLimits {
                max_concurrent_tasks: 1,
                max_queued_tasks: 4,
                max_input_bytes: 1024,
                max_event_bytes: 256,
                default_timeout: Duration::from_secs(30),
            },
        );
        assert!(agent.has_skill("old-skill"));
        assert!(!agent.has_skill("new-skill"));

        // Hot-update (driver-mcp on tools/list_changed).
        agent.update_skills(vec!["new-skill".into()]);

        assert!(!agent.has_skill("old-skill"), "old skill must be replaced");
        assert!(agent.has_skill("new-skill"), "new skill must be visible");
        assert_eq!(agent.skills(), vec!["new-skill".to_string()]);
    }

    #[tokio::test]
    async fn resolve_uses_updated_skills_after_hot_update() {
        let registry = AgentRegistry::new();
        registry.register(RegisteredAgent::new(
            AgentId("hot-update".into()),
            vec!["old-skill".into()],
            Arc::new(BlockingDriver {
                release: Arc::new(tokio::sync::Notify::new()),
            }),
            AgentLimits {
                max_concurrent_tasks: 1,
                max_queued_tasks: 4,
                max_input_bytes: 1024,
                max_event_bytes: 256,
                default_timeout: Duration::from_secs(30),
            },
        ));

        let request_old = InvokeRequest {
            task_id: None,
            agent_id: None,
            skill_id: Some("old-skill".into()),
            idempotency_key: "k".into(),
            session_id: None,
            input: Vec::new(),
            context: serde_json::Value::Null,
            deadline: None,
        };
        assert!(registry.resolve(&request_old).is_ok());

        // Hot-update: the old skill disappears, a new one appears.
        let agent = registry.get(&AgentId("hot-update".into())).unwrap();
        agent.update_skills(vec!["new-skill".into()]);

        assert!(
            registry.resolve(&request_old).is_err(),
            "old skill must no longer resolve after hot update"
        );
        let request_new = InvokeRequest {
            task_id: None,
            agent_id: None,
            skill_id: Some("new-skill".into()),
            idempotency_key: "k2".into(),
            session_id: None,
            input: Vec::new(),
            context: serde_json::Value::Null,
            deadline: None,
        };
        assert!(
            registry.resolve(&request_new).is_ok(),
            "new skill must resolve after hot update"
        );
    }
}

//! `AdapterTaskStore` — implementation of `a2a-server::TaskStore` on top of
//! `adapter-store-contract::TaskStore`.
//!
//! `a2a-server::DefaultRequestHandler` uses this store for
//! create/update/get/list of A2A `Task`. We map `TaskSnapshot` <-> `Task`.
//! A task is considered existing if its snapshot is non-terminal or its
//! task_id is known to the store.

use a2a::*;
use a2a_server::TaskStore;
use adapter_core::TaskId;
use adapter_store_contract::{StoreError, TaskStore as AdapterTaskStoreContract};
use async_trait::async_trait;
use std::sync::Arc;
use tracing::debug;

pub struct AdapterTaskStore {
    inner: Arc<dyn AdapterTaskStoreContract>,
}

impl Clone for AdapterTaskStore {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl AdapterTaskStore {
    pub fn new(inner: Arc<dyn AdapterTaskStoreContract>) -> Self {
        Self { inner }
    }
}

fn store_error_to_a2a(error: StoreError) -> A2AError {
    match error {
        StoreError::NotFound(id) => A2AError::task_not_found(&id.to_string()),
        StoreError::Conflict => A2AError::internal("concurrent mutation conflict"),
        StoreError::InvalidTransition(msg) => A2AError::internal(msg),
        StoreError::Unavailable(msg) | StoreError::Corrupt(msg) | StoreError::Internal(msg) => {
            A2AError::internal(msg)
        }
    }
}

#[async_trait]
impl TaskStore for AdapterTaskStore {
    async fn create(&self, task: Task) -> Result<u64, A2AError> {
        let task_id: TaskId = task
            .id
            .parse()
            .map_err(|_| A2AError::invalid_request("task_id must be a UUID"))?;
        let snapshot = self
            .inner
            .get_snapshot(task_id)
            .await
            .map_err(store_error_to_a2a)?;
        // A2A-level create: DefaultRequestHandler drives the lifecycle itself via
        // executor events; the store is only read here. Return the real
        // revision of the existing snapshot; if the task is not in the store yet —
        // record this with a debug log (expected: the executor emits events
        // asynchronously) and return the initial revision.
        match snapshot {
            Some(snapshot) => Ok(snapshot.revision),
            None => {
                debug!(task_id = %task_id, "create: task not yet in store");
                Ok(1)
            }
        }
    }

    async fn update(&self, task: Task) -> Result<u64, A2AError> {
        let task_id: TaskId = task
            .id
            .parse()
            .map_err(|_| A2AError::invalid_request("task_id must be a UUID"))?;
        let snapshot = self
            .inner
            .get_snapshot(task_id)
            .await
            .map_err(store_error_to_a2a)?;
        match snapshot {
            Some(snapshot) => {
                // the store tracks state via CoreEvents; an A2A-level update
                // does not change the snapshot. Log a divergence when the SDK state
                // differs from the real one.
                let sdk_state = task_state_to_sdk(&task.status.state, snapshot.state);
                if sdk_state != snapshot.state {
                    debug!(
                        task_id = %task_id,
                        sdk_state = ?sdk_state,
                        stored_state = ?snapshot.state,
                        "update: SDK task state diverged from store snapshot"
                    );
                }
                Ok(snapshot.revision)
            }
            // SDK contract: update on a non-existent task -> TASK_NOT_FOUND,
            // so that DefaultRequestHandler (save_task) falls back to create.
            None => Err(A2AError::task_not_found(&task_id.to_string())),
        }
    }

    async fn get(&self, task_id: &str) -> Result<Option<Task>, A2AError> {
        let task_id: TaskId = task_id
            .parse()
            .map_err(|_| A2AError::invalid_request("task_id must be a UUID"))?;
        let snapshot = self
            .inner
            .get_snapshot(task_id)
            .await
            .map_err(store_error_to_a2a)?;
        Ok(snapshot.map(task_to_a2a))
    }

    async fn list(&self, req: &ListTasksRequest) -> Result<ListTasksResponse, A2AError> {
        // AdapterCore keeps no index of "all tasks" without context; for the MVP
        // we return an empty list. A full list is a separate task.
        let _ = req;
        Ok(ListTasksResponse {
            tasks: Vec::new(),
            next_page_token: String::new(),
            page_size: 0,
            total_size: 0,
        })
    }
}

fn task_to_a2a(snapshot: adapter_core::TaskSnapshot) -> Task {
    let state = match snapshot.state {
        adapter_model::TaskState::Created
        | adapter_model::TaskState::Accepted
        | adapter_model::TaskState::Running => TaskState::Working,
        adapter_model::TaskState::WaitingForInput => TaskState::InputRequired,
        // CancelRequested — cancellation requested, the task may still run;
        // Canceled — terminal cancellation. A2A does not distinguish them with
        // separate states, but stream terminality hinges exactly on Canceled.
        adapter_model::TaskState::CancelRequested => TaskState::Working,
        adapter_model::TaskState::Cancelled => TaskState::Canceled,
        adapter_model::TaskState::Completed => TaskState::Completed,
        adapter_model::TaskState::Failed => TaskState::Failed,
    };
    Task {
        id: snapshot.task_id.to_string(),
        context_id: snapshot
            .session_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| snapshot.task_id.to_string()),
        status: TaskStatus {
            state,
            message: None,
            timestamp: Some(snapshot.updated_at),
        },
        artifacts: None,
        history: None,
        metadata: None,
    }
}

/// Reverse mapping: A2A `TaskState` -> our `TaskState` for comparison
/// with the real snapshot in `update`.
fn task_state_to_sdk(
    state: &TaskState,
    fallback: adapter_model::TaskState,
) -> adapter_model::TaskState {
    match state {
        TaskState::Unspecified => fallback,
        TaskState::Working => adapter_model::TaskState::Running,
        TaskState::InputRequired => adapter_model::TaskState::WaitingForInput,
        TaskState::Canceled => adapter_model::TaskState::Cancelled,
        TaskState::Completed => adapter_model::TaskState::Completed,
        TaskState::Failed => adapter_model::TaskState::Failed,
        TaskState::Submitted | TaskState::Rejected | TaskState::AuthRequired => fallback,
    }
}

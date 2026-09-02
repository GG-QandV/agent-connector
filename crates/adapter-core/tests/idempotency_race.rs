//! §4 from docs/design/concurrency_race_tests.rs: idempotency-key race.
//!
//! Unlike the mock in docs/design — the REAL
//! `MemoryTaskStore::create_or_get_idempotent` that is tested. The barrier makes all N
//! tasks start insert-or-get almost simultaneously — this is the key
//! difference from the sequential "create, then create again" test, which would never
//! catch the race.
//!
//! Invariant: of N concurrent create_or_get calls with one key, exactly one
//! task observes `Created`, the rest — `Existing`, and all get the same
//! task_id.

use std::sync::Arc;

use adapter_model::{AgentId, CallerId, CreateTaskResult, NewTask, TaskId};
use adapter_store_contract::TaskStore;
use memory_task_store::MemoryTaskStore;
use tokio::sync::Barrier;
use uuid::Uuid;

fn new_task(task_id: TaskId, idempotency_key: &str) -> NewTask {
    NewTask {
        task_id,
        session_id: None,
        agent_id: AgentId("race-agent".into()),
        caller_id: CallerId("race-caller".into()),
        idempotency_key: idempotency_key.to_string(),
        deadline_at: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn exactly_one_created_under_true_concurrent_invoke() {
    let store = Arc::new(MemoryTaskStore::new());
    const N: usize = 50;
    let barrier = Arc::new(Barrier::new(N));
    let key = "same-idempotency-key";
    let fixed_task_id = Uuid::new_v4();

    let mut handles = Vec::with_capacity(N);
    for _ in 0..N {
        let store = store.clone();
        let barrier = barrier.clone();
        handles.push(tokio::spawn(async move {
            barrier.wait().await;
            store
                .create_or_get_idempotent(new_task(fixed_task_id, key))
                .await
        }));
    }

    let mut created_count = 0usize;
    let mut existing_count = 0usize;
    let mut task_ids = std::collections::HashSet::new();
    for handle in handles {
        match handle.await.expect("task panicked") {
            Ok(CreateTaskResult::Created(snapshot)) => {
                created_count += 1;
                task_ids.insert(snapshot.task_id);
            }
            Ok(CreateTaskResult::Existing(snapshot)) => {
                existing_count += 1;
                task_ids.insert(snapshot.task_id);
            }
            Err(error) => panic!("store error: {error:?}"),
        }
    }

    assert_eq!(
        created_count, 1,
        "exactly one invoke() must observe Created, got {created_count}"
    );
    assert_eq!(
        existing_count,
        N - 1,
        "all other invokes must observe Existing"
    );
    assert_eq!(
        task_ids.len(),
        1,
        "all concurrent invokes must resolve to the same task_id"
    );
}

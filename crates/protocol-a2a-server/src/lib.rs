//! `protocol-a2a-server` — A2A wire server on top of AdapterCore.
//!
//! Integration architecture:
//!
//! ```text
//! axum::Router (a2a-server: agent_card_router + jsonrpc_router)
//!         ↓ implements
//! DefaultRequestHandler  (a2a-server: SSE/resume/cancel/push, bounded broadcast)
//!         ↓ uses
//! AgentExecutor (ours: AdapterAgentExecutor)  → AdapterCore
//! TaskStore     (ours: AdapterTaskStore)      → adapter-store-contract::TaskStore
//! AgentCardProducer (ours: AdapterCardProducer) → registry/config
//! ```
//!
//! We do NOT reinvent JSON-RPC dispatch, SSE framing, resume or Agent Card
//! serialization — this is already implemented in `a2a-server` (pinned commit
//! 02ee56024a485a5f184cbc55d1706918ee1ff809, crate `a2a-server-lf`).
//! Our job — thin adapters onto AdapterCore.
//!
//! ## Backpressure strategy (SSE)
//!
//! `a2a-server` uses a bounded `tokio::sync::broadcast` (capacity 32,
//! see `handler.rs::EXECUTION_BUFFER_CAPACITY`). When a consumer lags,
//! `subscription_stream` returns an explicit `A2AError::internal(...)` gap/error
//! and closes the stream; the client resumes with a cursor from the store.
//! The chosen strategy is drop-with-gap-event, not backpressure-with-timeout:
//! the writer (task execution) is never blocked by a slow SSE client,
//! and other tasks do not suffer. No unbounded channel is used.

pub mod auth;
pub mod card;
pub mod executor;
pub mod health;
pub mod task_store;

pub use auth::{require_bearer_auth, AuthState};
pub use card::{AdapterCardConfig, AdapterCardProducer};
pub use executor::AdapterAgentExecutor;
pub use health::{health_router, HealthState};
pub use task_store::AdapterTaskStore;

use a2a_server::{agent_card::agent_card_router, jsonrpc::jsonrpc_router};
use std::sync::Arc;

/// Build the unified axum::Router: agent card + JSON-RPC + health/readiness.
///
/// When `Some(auth)` is passed, the JSON-RPC route is protected by bearer
/// authentication (middleware `require_bearer_auth`). agent_card and health
/// stay public by design.
pub fn build_router(
    executor: Arc<AdapterAgentExecutor>,
    task_store: Arc<AdapterTaskStore>,
    card_producer: Arc<AdapterCardProducer>,
    health: HealthState,
    auth: Option<AuthState>,
) -> axum::Router {
    let handler = Arc::new(a2a_server::DefaultRequestHandler::new(
        (*executor).clone(),
        (*task_store).clone(),
    ));
    let mut jsonrpc = jsonrpc_router(handler);
    if let Some(auth) = auth {
        jsonrpc = jsonrpc.layer(axum::middleware::from_fn_with_state(
            auth,
            require_bearer_auth,
        ));
    }
    agent_card_router(card_producer)
        .merge(jsonrpc)
        .merge(health_router(health))
}

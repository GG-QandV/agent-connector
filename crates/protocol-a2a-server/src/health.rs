//! Health/readiness router — our own, merged with the `a2a-server` routers.

use adapter_core::AgentRegistry;
use adapter_store_contract::TaskStore;
use axum::{extract::State, http::StatusCode, response::IntoResponse, routing::get, Json, Router};
use std::sync::Arc;

#[derive(Clone)]
pub struct HealthState {
    task_store: Arc<dyn TaskStore>,
    registry: Arc<AgentRegistry>,
    draining: Arc<std::sync::atomic::AtomicBool>,
}

impl HealthState {
    pub fn new(
        task_store: Arc<dyn TaskStore>,
        registry: Arc<AgentRegistry>,
        draining: Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Self {
            task_store,
            registry,
            draining,
        }
    }
}

/// Router with `/healthz` (process alive, no I/O) and `/readyz` (storage,
/// registry, not draining). 503 without leaking DSN/token/path in the body.
pub fn health_router(state: HealthState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .with_state(state)
}

async fn healthz() -> impl IntoResponse {
    (StatusCode::OK, Json(serde_json::json!({"ok": true})))
}

async fn readyz(State(state): State<HealthState>) -> impl IntoResponse {
    if state.draining.load(std::sync::atomic::Ordering::SeqCst) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"ready": false, "reason": "draining"})),
        );
    }
    if state.registry.agents().is_empty() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"ready": false, "reason": "no agents registered"})),
        );
    }
    // Readiness requires available storage; /healthz does not touch it.
    match state.task_store.ping().await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ready": true}))),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"ready": false, "reason": "storage unavailable"})),
        ),
    }
}

//! Axum middleware: extracts caller identity from the `Authorization: Bearer`
//! header BEFORE calling the executor and puts `Caller` into request extensions.
//!
//! agent_card_router and health_router are public by design (discovery/health),
//! only JSON-RPC inbound is protected.

use adapter_core::{BearerTokenPolicy, Caller};
use axum::{
    body::Body,
    extract::State,
    http::{Request, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::sync::Arc;

#[derive(Clone)]
pub struct AuthState {
    pub policy: Arc<BearerTokenPolicy>,
}

/// Middleware: extracts `Authorization: Bearer <token>`, resolves it into a
/// Caller via BearerTokenPolicy, and puts Caller into request extensions.
/// Returns 401 without disclosing the reason (not "token expired" vs "token
/// invalid" — a uniform response, so as not to hand attackers an oracle).
pub async fn require_bearer_auth(
    State(auth): State<AuthState>,
    mut req: Request<Body>,
    next: Next,
) -> Response {
    let token = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));

    let Some(token) = token else {
        return (StatusCode::UNAUTHORIZED, "missing bearer token").into_response();
    };

    let Some(caller) = auth.policy.resolve(token) else {
        return (StatusCode::UNAUTHORIZED, "invalid bearer token").into_response();
    };

    req.extensions_mut().insert(caller);
    next.run(req).await
}

/// Extracts the caller from request extensions (placed by the middleware). None
/// for unauthenticated/anonymous requests — the calling code decides how to
/// treat it (fallback to the default caller or 401).
pub fn extract_caller(req: &Request<Body>) -> Option<Caller> {
    req.extensions().get::<Caller>().cloned()
}

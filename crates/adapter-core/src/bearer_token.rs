//! `BearerTokenPolicy` — production-ready `PolicyEngine` based
//! static bearer tokens read from env at startup.
//!
//! Canonical requires "caller identity: OIDC/JWT/API token" and
//! "capability-based policy: caller may invoke only allowed skills"
//! for remote profile. The only current implementation is `AllowAllPolicy`,
//! a confirmed blocker for stage 2 of the canonical roadmap.
//!
//! Secrets are not stored in the config — only env variable names (the same
//! `{env:GW_TOKEN_MAIN}` pattern as in ACP-A2A_gateway).

use crate::{Caller, CallerId, CoreCommand, CoreError, PolicyEngine};
use async_trait::async_trait;
use std::collections::HashMap;

/// One access record: bearer token -> caller identity + allowed scopes.
#[derive(Clone, Debug)]
pub struct TokenGrant {
    pub caller_id: CallerId,
    /// Empty = everything allowed (for migration/dev). In production use a
    /// concrete list of agent_id/skill_id the caller may invoke.
    pub allowed_scopes: Vec<String>,
}

/// PolicyEngine based on static bearer tokens read from env at
/// startup. Stores no secrets in the config — only env variable names.
///
/// Configuration (adapter.yaml example):
/// ```yaml
/// auth:
///   bearer_tokens:
///     - token_env: ADAPTER_TOKEN_MAIN
///       caller_id: primary-client
///       allowed_scopes: []          # everything allowed
///     - token_env: ADAPTER_TOKEN_READONLY
///       caller_id: readonly-client
///       allowed_scopes: ["get-status"]
/// ```
pub struct BearerTokenPolicy {
    // token -> grant. HashMap, not DashMap: filled once at startup,
    // read-only afterwards (immutable after construction).
    grants: HashMap<String, TokenGrant>,
}

/// Redacted on purpose: the map keys are live bearer tokens, so a derived `Debug`
/// would print secrets into logs and test panics.
impl std::fmt::Debug for BearerTokenPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BearerTokenPolicy")
            .field("grants", &self.grants.len())
            .finish()
    }
}

#[derive(thiserror::Error, Debug)]
pub enum BearerTokenPolicyError {
    #[error("missing required env var: {0}")]
    MissingEnv(String),
    #[error("duplicate token detected for token_env {0} — tokens must be unique")]
    DuplicateToken(String),
    #[error("duplicate token detected at entry #{0} — tokens must be unique")]
    DuplicateValue(usize),
}

impl BearerTokenPolicy {
    /// Builds the policy from a list of (env var name, grant) pairs. Panics with
    /// a startup error (not a runtime error) if a required env variable
    /// is missing — this is intentional: better not to start at all than
    /// to start with an incomplete auth configuration.
    pub fn from_env(entries: Vec<(String, TokenGrant)>) -> Result<Self, BearerTokenPolicyError> {
        let mut grants = HashMap::new();
        for (token_env, grant) in entries {
            let token = std::env::var(&token_env)
                .map_err(|_| BearerTokenPolicyError::MissingEnv(token_env.clone()))?;
            if grants.insert(token, grant).is_some() {
                return Err(BearerTokenPolicyError::DuplicateToken(token_env));
            }
        }
        Ok(Self { grants })
    }

    /// Builds the policy from already-resolved token values instead of env variable
    /// names. Exists so tests and secret-injecting callers never touch the process
    /// environment: reading env in a test is a cross-test race, because `cargo test`
    /// runs the whole binary in one process on several threads.
    ///
    /// The duplicated entry is reported by index, never by token value — an error
    /// message must not leak a secret.
    pub fn from_values(entries: Vec<(String, TokenGrant)>) -> Result<Self, BearerTokenPolicyError> {
        let mut grants = HashMap::with_capacity(entries.len());
        for (idx, (token, grant)) in entries.into_iter().enumerate() {
            if grants.insert(token, grant).is_some() {
                return Err(BearerTokenPolicyError::DuplicateValue(idx));
            }
        }
        Ok(Self { grants })
    }

    /// Resolves a bearer token into a Caller. Returns None for an unknown token —
    /// the calling code (Axum middleware) must return 401, not 403 —
    /// the difference between "not authenticated" and "authenticated, but
    /// forbidden" matters to the client.
    pub fn resolve(&self, token: &str) -> Option<Caller> {
        self.grants.get(token).map(|grant| Caller {
            id: grant.caller_id.clone(),
            scopes: grant.allowed_scopes.clone(),
        })
    }
}

#[async_trait]
impl PolicyEngine for BearerTokenPolicy {
    async fn authorize(&self, caller: &Caller, command: &CoreCommand) -> Result<(), CoreError> {
        // Caller was already resolved via resolve() at the middleware level — here
        // we check the capability-based scope, if it is set.
        let required_scope = match command {
            CoreCommand::Invoke(request) => request.skill_id.as_deref(),
            CoreCommand::Cancel { .. } => Some("cancel"),
            CoreCommand::ProvideInput { .. } => Some("provide-input"),
            CoreCommand::GetStatus { .. } => Some("get-status"),
        };
        // Empty allowed_scopes = everything allowed (migration mode).
        if caller.scopes.is_empty() {
            return Ok(());
        }
        match required_scope {
            Some(scope) if caller.scopes.iter().any(|s| s == scope) => Ok(()),
            Some(scope) => Err(CoreError::InvalidRequest(format!(
                "caller {} is not authorized for scope '{scope}'",
                caller.id.0
            ))),
            // Command without a specific scope requirement (e.g. a generic
            // Invoke without skill_id) — allow if the caller has ANY
            // scope at all (i.e. a readonly-only caller is not trying to mutate
            // something without an explicit scope match).
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{env_guard, CallerId};

    fn grant(caller: &str) -> TokenGrant {
        TokenGrant {
            caller_id: CallerId(caller.into()),
            allowed_scopes: vec![],
        }
    }

    #[test]
    fn from_values_resolves_without_touching_env() {
        let policy =
            BearerTokenPolicy::from_values(vec![("tok-a".into(), grant("client-a"))]).unwrap();
        let caller = policy.resolve("tok-a").unwrap();
        assert_eq!(caller.id, CallerId("client-a".into()));
        assert!(policy.resolve("nope").is_none());
    }

    #[test]
    fn from_values_reports_duplicates_without_leaking_the_token() {
        let err = BearerTokenPolicy::from_values(vec![
            ("same".into(), grant("a")),
            ("same".into(), grant("b")),
        ])
        .unwrap_err();
        assert!(
            matches!(err, BearerTokenPolicyError::DuplicateValue(1)),
            "{err:?}"
        );
        assert!(
            !err.to_string().contains("same"),
            "error text must not carry the token value: {err}"
        );
    }

    #[test]
    fn from_env_reads_the_named_variable_and_fails_fast_when_absent() {
        // Sole env mutation in this crate; serialized so a future second env test
        // cannot race with it in the same test binary.
        let _env = env_guard();
        std::env::set_var("ADAPTER_CORE_TEST_BEARER", "tok-from-env");
        let policy =
            BearerTokenPolicy::from_env(vec![("ADAPTER_CORE_TEST_BEARER".into(), grant("c"))])
                .unwrap();
        assert!(policy.resolve("tok-from-env").is_some());

        std::env::remove_var("ADAPTER_CORE_TEST_BEARER");
        let missing =
            BearerTokenPolicy::from_env(vec![("ADAPTER_CORE_TEST_BEARER".into(), grant("c"))])
                .unwrap_err();
        assert!(
            matches!(missing, BearerTokenPolicyError::MissingEnv(ref name) if name == "ADAPTER_CORE_TEST_BEARER"),
            "{missing:?}"
        );
    }
}

//! `adapterd-config` — validated configuration for Adapter Daemon.
//!
//! Configuration supports zero-config-ish local SQLite, existing Postgres and
//! installer-managed Docker Postgres. Docker is never managed by adapterd;
//! installer writes DSN/config and adapterd only connects to the database.
//!
//! Cargo.toml dependencies:
//! serde = { version = "1", features = ["derive"] }
//! serde_yaml = "0.9"
//! thiserror = "2"

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use thiserror::Error;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub storage: StorageConfig,
    #[serde(default)]
    pub runtime: RuntimeConfig,
    #[serde(default)]
    pub agents: Vec<AgentConfig>,
    #[serde(default)]
    pub retention: RetentionConfig,
    #[serde(default)]
    pub auth: AuthConfig,
}

/// Bearer-token authentication for inbound JSON-RPC.
/// Empty (by default) = auth disabled, `AllowAllPolicy` is used.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AuthConfig {
    #[serde(default)]
    pub bearer_tokens: Vec<BearerTokenEntry>,
}

/// One access entry: name of the env variable holding the token -> caller identity.
/// The secret is not stored in the config — only the env variable name.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BearerTokenEntry {
    pub token_env: String,
    pub caller_id: String,
    #[serde(default)]
    pub allowed_scopes: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Local,
    Remote,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum StorageConfig {
    Memory,
    Sqlite {
        #[serde(default = "default_sqlite_path")]
        path: PathBuf,
    },
    Postgres {
        dsn_env: String,
        #[serde(default = "default_schema")]
        schema: String,
        #[serde(default = "default_pg_connections")]
        max_connections: u32,
    },
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self::Sqlite {
            path: default_sqlite_path(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuntimeConfig {
    #[serde(default = "default_global_tasks")]
    pub max_concurrent_tasks: usize,
    #[serde(default = "default_cleanup_seconds")]
    pub cleanup_interval_seconds: u64,
    #[serde(default = "default_shutdown_seconds")]
    #[allow(dead_code)]
    pub shutdown_grace_seconds: u64,
}
impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            max_concurrent_tasks: default_global_tasks(),
            cleanup_interval_seconds: default_cleanup_seconds(),
            shutdown_grace_seconds: default_shutdown_seconds(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RetentionConfig {
    #[serde(default = "default_task_days")]
    pub task_ttl_days: u64,
    #[serde(default = "default_event_days")]
    pub event_ttl_days: u64,
    #[serde(default = "default_key_hours")]
    pub idempotency_ttl_hours: u64,
    #[serde(default = "default_cleanup_batch")]
    pub cleanup_batch_size: u32,
}
impl Default for RetentionConfig {
    fn default() -> Self {
        Self {
            task_ttl_days: default_task_days(),
            event_ttl_days: default_event_days(),
            idempotency_ttl_hours: default_key_hours(),
            cleanup_batch_size: default_cleanup_batch(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentConfig {
    pub id: String,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub limits: AgentLimitsConfig,
    #[serde(flatten)]
    pub transport: AgentTransportConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentLimitsConfig {
    #[serde(default = "default_agent_tasks")]
    pub max_concurrent_tasks: usize,
    #[serde(default = "default_agent_queue")]
    pub max_queued_tasks: usize,
    #[serde(default = "default_input_bytes")]
    pub max_input_bytes: usize,
    #[serde(default = "default_event_bytes")]
    pub max_event_bytes: usize,
    #[serde(default = "default_task_timeout")]
    pub default_timeout_seconds: u64,
}
impl Default for AgentLimitsConfig {
    fn default() -> Self {
        Self {
            max_concurrent_tasks: default_agent_tasks(),
            max_queued_tasks: default_agent_queue(),
            max_input_bytes: default_input_bytes(),
            max_event_bytes: default_event_bytes(),
            default_timeout_seconds: default_task_timeout(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "driver", rename_all = "kebab-case")]
pub enum AgentTransportConfig {
    Stdio {
        command: PathBuf,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        working_dir: Option<PathBuf>,
        #[serde(default)]
        env: HashMap<String, String>,
    },
    HttpSse {
        endpoint: String,
        #[serde(default)]
        token_env: Option<String>,
        #[serde(default)]
        allow_http_development: bool,
    },
    Mcp {
        /// Transport to the MCP server itself: how rmcp connects to it.
        #[serde(flatten)]
        transport: McpTransportConfig,
        /// Explicit allowlist of tool names that must become skills. Empty =
        /// all tools of the server (not recommended for remote/public profile —
        /// see the security section of docs/specs/driver-mcp-spec.md).
        #[serde(default)]
        allowed_tools: Vec<String>,
        /// Timeout for discovery (tools/list) at startup.
        #[serde(default = "default_mcp_discovery_timeout")]
        discovery_timeout_seconds: u64,
    },
    /// A2A (HTTP JSON-RPC) client: adapterd calls an external A2A agent
    /// (ADR-0003). Fits any A2A-compatible agent, including
    /// another agent-connector instance or the ACP-A2A gateway.
    A2aClient {
        endpoint: String,
        #[serde(default)]
        token_env: Option<String>,
        #[serde(default)]
        allow_http_development: bool,
        #[serde(default = "default_a2a_timeout_seconds")]
        request_timeout_seconds: u64,
        /// JSON-RPC dialect: `sdk` (official a2a-rs SDK, by default)
        /// or `spec` (semantic gateway ACP-A2A_gateway).
        #[serde(default)]
        wire_format: A2aWireFormat,
        /// Agent Card URL (usually "<base>/.well-known/agent.json").
        /// Used when wire_format: auto — detection via protocolVersion
        /// takes priority over the probe (spec §3.2 item 4).
        #[serde(default)]
        agent_card_url: Option<String>,
    },
    /// ACP (stdio JSON-RPC) client: adapterd spawns an external ACP agent as
    /// a child process (ADR-0003).
    AcpClient {
        command: PathBuf,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        working_dir: Option<PathBuf>,
    },
    /// ANP (Agent-to-Agent Networking Protocol) client: outbound ANP
    /// transport with a negotiated `agent-connector.anp-task.v1` profile.
    /// EXPERIMENTAL — see docs/anp-integration.md.
    Anp {
        /// ANP peer endpoint (e.g. `https://peer.example/rpc`).
        endpoint: String,
        /// Pinned peer DID for identity verification.
        #[serde(default)]
        peer_did: Option<String>,
        /// Trust policy: `pinned_did` | `pinned_key` | `insecure_dev`.
        #[serde(default = "default_anp_trust_policy")]
        trust_policy: AnpTrustPolicy,
        /// Expected key IDs from DID document `authentication` relationship.
        /// Required and non-empty when `trust_policy: pinned_key`.
        #[serde(default)]
        expected_key_ids: Vec<String>,
        /// Require E2EE for this connection.
        /// Must be `false` in Phase 0-5 (E2EE is not implemented).
        #[serde(default)]
        require_e2ee: bool,
        /// Environment variable name containing the private key PEM.
        /// Never a literal key — only the env var name.
        private_key_env: String,
        /// Connection timeout in milliseconds.
        #[serde(default = "default_connect_timeout_ms")]
        connect_timeout_ms: u64,
        /// Request timeout in milliseconds.
        #[serde(default = "default_request_timeout_ms")]
        request_timeout_ms: u64,
        /// Stream idle timeout in milliseconds.
        #[serde(default = "default_stream_idle_timeout_ms")]
        stream_idle_timeout_ms: u64,
        /// Number of reconnect attempts before giving up.
        #[serde(default = "default_reconnect_attempts")]
        reconnect_attempts: u32,
        /// Allow `insecure_dev` trust policy. Tests and local dev only.
        #[serde(default)]
        allow_insecure_dev: bool,
    },
}

fn default_a2a_timeout_seconds() -> u64 {
    30
}

/// ANP trust policy for outbound connections.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnpTrustPolicy {
    /// Pinned DID: resolved endpoint must match configured endpoint.
    #[default]
    PinnedDid,
    /// Pinned key: verification method key ID must be in expected list.
    PinnedKey,
    /// Tests and localhost only. Still requires explicit expected identity.
    InsecureDev,
}

fn default_anp_trust_policy() -> AnpTrustPolicy {
    AnpTrustPolicy::PinnedDid
}

fn default_connect_timeout_ms() -> u64 {
    5000
}

fn default_request_timeout_ms() -> u64 {
    30000
}

fn default_stream_idle_timeout_ms() -> u64 {
    60000
}

fn default_reconnect_attempts() -> u32 {
    8
}

/// A2A JSON-RPC dialect for driver-a2a-client.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum A2aWireFormat {
    /// Official a2a-rs SDK JSON-RPC: SendMessage/GetTask/CancelTask,
    /// proto fields, {task: ...} wrapper. Compatible with protocol-a2a-server.
    #[default]
    Sdk,
    /// Semantic gateway ACP-A2A_gateway: message/send, flat Task,
    /// lowercase states.
    Spec,
    /// Dialect unknown at configuration time — determined by a probe
    /// (dialect_probe) on first contact, the result is cached.
    /// On ambiguity the priority is Sdk (spec §3.4).
    Auto,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "mcp_transport", rename_all = "kebab-case")]
pub enum McpTransportConfig {
    Stdio {
        command: PathBuf,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: HashMap<String, String>,
    },
    /// HTTP transport of the MCP server is described in the spec but not
    /// implemented (the driver returns an explicit error at startup).
    #[allow(dead_code)]
    Http {
        endpoint: String,
        #[serde(default)]
        token_env: Option<String>,
        #[serde(default)]
        allow_http_development: bool,
    },
}

fn default_mcp_discovery_timeout() -> u64 {
    10
}

#[derive(Error, Debug)]
pub enum ConfigError {
    #[error("cannot read config: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid YAML: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("invalid config: {0}")]
    Validation(String),
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path)?;
        let config: Config = serde_yaml::from_str(&text)?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.runtime.max_concurrent_tasks == 0 {
            return Err(ConfigError::Validation(
                "runtime.max_concurrent_tasks must be > 0".into(),
            ));
        }
        if self.agents.is_empty() {
            return Err(ConfigError::Validation(
                "at least one agent is required".into(),
            ));
        }
        let mut ids = std::collections::HashSet::new();
        for agent in &self.agents {
            if agent.id.trim().is_empty() || !ids.insert(&agent.id) {
                return Err(ConfigError::Validation(format!(
                    "invalid or duplicate agent id: {}",
                    agent.id
                )));
            }
            if agent.limits.max_concurrent_tasks == 0 {
                return Err(ConfigError::Validation(format!(
                    "agent {} max_concurrent_tasks must be > 0",
                    agent.id
                )));
            }
            if let AgentTransportConfig::HttpSse {
                endpoint,
                allow_http_development,
                ..
            } = &agent.transport
            {
                if !*allow_http_development && !endpoint.starts_with("https://") {
                    return Err(ConfigError::Validation(format!(
                        "agent {} HTTP/SSE endpoint must use https",
                        agent.id
                    )));
                }
            }
            // MCP: allowed_tools is required outside the local profile. An empty
            // allowlist (allow all tools of the server) is acceptable only in
            // local/dev — symmetric to the rule "do not accept arbitrary external
            // agent endpoints" (security section of docs/specs/driver-mcp-spec.md).
            if let AgentTransportConfig::Mcp { allowed_tools, .. } = &agent.transport {
                if matches!(self.mode, Mode::Remote) && allowed_tools.is_empty() {
                    return Err(ConfigError::Validation(format!(
                        "agent {} MCP driver requires allowed_tools in remote mode",
                        agent.id
                    )));
                }
            }
            // A2A client endpoint: the same https-check as for HttpSse.
            if let AgentTransportConfig::A2aClient {
                endpoint,
                allow_http_development,
                ..
            } = &agent.transport
            {
                if !*allow_http_development && !endpoint.starts_with("https://") {
                    return Err(ConfigError::Validation(format!(
                        "agent {} A2A client endpoint must use https",
                        agent.id
                    )));
                }
            }
            // ANP driver validation rules (Phase 5 §2.1).
            if let AgentTransportConfig::Anp {
                endpoint,
                peer_did,
                trust_policy,
                expected_key_ids,
                require_e2ee,
                private_key_env,
                allow_insecure_dev,
                ..
            } = &agent.transport
            {
                // Endpoint must use https unless insecure_dev with explicit flag.
                if *trust_policy != AnpTrustPolicy::InsecureDev
                    && !*allow_insecure_dev
                    && !endpoint.starts_with("https://")
                {
                    return Err(ConfigError::Validation(format!(
                        "agent {} ANP endpoint must use https (or set allow_insecure_dev: true for local testing)",
                        agent.id
                    )));
                }
                // insecure_dev requires explicit allow_insecure_dev flag.
                if *trust_policy == AnpTrustPolicy::InsecureDev && !*allow_insecure_dev {
                    return Err(ConfigError::Validation(format!(
                        "agent {} trust_policy: insecure_dev requires allow_insecure_dev: true",
                        agent.id
                    )));
                }
                // private_key_env must be an env var name, not literal PEM.
                if private_key_env.starts_with("-----BEGIN") {
                    return Err(ConfigError::Validation(format!(
                        "agent {} private_key_env must be an environment variable name, not a literal key",
                        agent.id
                    )));
                }
                // expected_key_ids required and non-empty when trust_policy: pinned_key.
                if *trust_policy == AnpTrustPolicy::PinnedKey && expected_key_ids.is_empty() {
                    return Err(ConfigError::Validation(format!(
                        "agent {} trust_policy: pinned_key requires non-empty expected_key_ids",
                        agent.id
                    )));
                }
                // peer_did required and non-empty when trust_policy: pinned_did.
                if *trust_policy == AnpTrustPolicy::PinnedDid
                    && (peer_did.is_none() || peer_did.as_deref().unwrap_or("").is_empty())
                {
                    return Err(ConfigError::Validation(format!(
                        "agent {} trust_policy: pinned_did requires a non-empty peer_did",
                        agent.id
                    )));
                }
                // insecure_dev still requires an explicit expected identity:
                // empty peer_did AND empty expected_key_ids means the transport
                // falls back to `matches_expected` at runtime with no pin at
                // all — reject at config validation instead (explicit refusal
                // at startup, not a confusing runtime error).
                if *trust_policy == AnpTrustPolicy::InsecureDev {
                    let has_did = peer_did.as_deref().is_some_and(|d| !d.is_empty());
                    let has_key = !expected_key_ids.is_empty();
                    if !has_did && !has_key {
                        return Err(ConfigError::Validation(format!(
                            "agent {} trust_policy: insecure_dev requires peer_did or expected_key_ids (explicit expected identity is mandatory even in dev mode, see docs/anp-security-trust-policy.md §1)",
                            agent.id
                        )));
                    }
                }
                // require_e2ee: true is rejected in Phase 0-5.
                if *require_e2ee {
                    return Err(ConfigError::Validation(format!(
                        "agent {} require_e2ee: true is not yet supported (see docs/anp-security-trust-policy.md §4)",
                        agent.id
                    )));
                }
            }
        }
        if let StorageConfig::Postgres { schema, .. } = &self.storage {
            if schema.is_empty()
                || !schema
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return Err(ConfigError::Validation(
                    "postgres schema must match [A-Za-z0-9_]+".into(),
                ));
            }
        }
        Ok(())
    }

    pub fn retention_policy(&self) -> adapter_store_contract::RetentionPolicy {
        adapter_store_contract::RetentionPolicy {
            task_ttl: Duration::from_secs(self.retention.task_ttl_days * 86_400),
            event_ttl: Duration::from_secs(self.retention.event_ttl_days * 86_400),
            idempotency_ttl: Duration::from_secs(self.retention.idempotency_ttl_hours * 3_600),
            cleanup_batch_size: self.retention.cleanup_batch_size,
        }
    }

    pub fn agent_limits(&self, agent: &AgentConfig) -> adapter_model::AgentLimits {
        adapter_model::AgentLimits {
            max_concurrent_tasks: agent.limits.max_concurrent_tasks,
            max_queued_tasks: agent.limits.max_queued_tasks,
            max_input_bytes: agent.limits.max_input_bytes,
            max_event_bytes: agent.limits.max_event_bytes,
            default_timeout: Duration::from_secs(agent.limits.default_timeout_seconds),
        }
    }
}

fn default_sqlite_path() -> PathBuf {
    PathBuf::from("./data/adapter.db")
}
fn default_schema() -> String {
    "agent_adapter".into()
}
fn default_pg_connections() -> u32 {
    10
}
fn default_global_tasks() -> usize {
    32
}
fn default_cleanup_seconds() -> u64 {
    3_600
}
fn default_shutdown_seconds() -> u64 {
    30
}
fn default_task_days() -> u64 {
    7
}
fn default_event_days() -> u64 {
    7
}
fn default_key_hours() -> u64 {
    24
}
fn default_cleanup_batch() -> u32 {
    1_000
}
fn default_agent_tasks() -> usize {
    4
}
fn default_agent_queue() -> usize {
    32
}
fn default_input_bytes() -> usize {
    1024 * 1024
}
fn default_event_bytes() -> usize {
    256 * 1024
}
fn default_task_timeout() -> u64 {
    900
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal Config with a single ANP agent.
    fn anp_config(
        trust_policy: AnpTrustPolicy,
        peer_did: Option<&str>,
        expected_key_ids: &[&str],
        allow_insecure_dev: bool,
    ) -> Config {
        Config {
            mode: Mode::Local,
            storage: StorageConfig::default(),
            runtime: RuntimeConfig::default(),
            retention: RetentionConfig::default(),
            auth: AuthConfig::default(),
            agents: vec![AgentConfig {
                id: "anp-agent".into(),
                skills: vec![],
                limits: AgentLimitsConfig::default(),
                transport: AgentTransportConfig::Anp {
                    endpoint: "https://peer.example/rpc".into(),
                    peer_did: peer_did.map(String::from),
                    trust_policy,
                    expected_key_ids: expected_key_ids.iter().map(|s| s.to_string()).collect(),
                    require_e2ee: false,
                    private_key_env: "ANP_PRIVATE_KEY".into(),
                    connect_timeout_ms: default_connect_timeout_ms(),
                    request_timeout_ms: default_request_timeout_ms(),
                    stream_idle_timeout_ms: default_stream_idle_timeout_ms(),
                    reconnect_attempts: default_reconnect_attempts(),
                    allow_insecure_dev,
                },
            }],
        }
    }

    #[test]
    fn insecure_dev_without_peer_did_or_key_ids_rejected() {
        let config = anp_config(AnpTrustPolicy::InsecureDev, None, &[], true);
        let err = config.validate().unwrap_err();
        assert!(
            err.to_string()
                .contains("insecure_dev requires peer_did or expected_key_ids"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn insecure_dev_with_peer_did_accepted() {
        let config = anp_config(
            AnpTrustPolicy::InsecureDev,
            Some("did:anp:dev:peer"),
            &[],
            true,
        );
        config
            .validate()
            .expect("peer_did must satisfy insecure_dev");
    }

    #[test]
    fn insecure_dev_with_key_ids_accepted() {
        let config = anp_config(AnpTrustPolicy::InsecureDev, None, &["k1"], true);
        config
            .validate()
            .expect("expected_key_ids must satisfy insecure_dev");
    }

    #[test]
    fn insecure_dev_still_requires_allow_insecure_dev_flag() {
        let config = anp_config(
            AnpTrustPolicy::InsecureDev,
            Some("did:anp:dev:peer"),
            &[],
            false,
        );
        let err = config.validate().unwrap_err();
        assert!(
            err.to_string().contains("requires allow_insecure_dev"),
            "unexpected error: {err}"
        );
    }
}

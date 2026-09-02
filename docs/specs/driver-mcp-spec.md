# `driver-mcp` module spec — MCP client backend for agent-connector

> **Language:** English · [Русская версия](./driver-mcp-spec-ru.md)

## Update to the previous analysis

Checking the MCP 2026-07-28 specification showed that the base protocol is **richer** than I assumed earlier in this session: it includes `notifications/progress` via `progressToken` [web:353][web:354], server-side `notifications/tools/list_changed` [web:341][web:354], and the experimental `InputRequiredResult` for multi-turn tool calls [web:341]. This means `DriverCapabilities` for the MCP backend does not have to default to "streaming: false, cancellation: false, provide_input: false" — the capabilities depend on what the specific MCP server actually declares during `initialize` capability negotiation, and this must be checked per-server rather than assumed as a blanket rule for all of MCP.

The official Rust SDK is `rmcp` (crates.io, `github.com/modelcontextprotocol/rust-sdk`), supporting stdio/HTTP streaming/WebSocket, version 0.8.0 at the time of checking, with a dev channel via the git branch `main`. [web:351] It is the recommended dependency for `driver-mcp`, rather than one of the alternative third-party implementations (`mcp_rust_sdk`, `mcpx`, `pmcp`), because it is official and maintained by the organization that owns the specification.

## 1. Module purpose

`driver-mcp` is a new crate in the `agent-connector` workspace, implementing the existing `AgentDriver` trait (see `adapter-core`) on top of an MCP client connection to an external MCP server. The module translates MCP tools into ACP/A2A-compatible skills, and MCP tool calls into the existing `InvokeRequest → DriverEvent` contract of `AdapterCore`. The module does not change `adapter-core`, `adapter-model`, or the protocol mappers — it is purely a new backend, symmetric to `driver-stdio`/`driver-http-sse`.

## 2. Place in the architecture

```text
                 A2A client / ACP client
                           │
                     adapter-core
        task lifecycle | registry | policy | scheduler
                           │
               ┌───────────┼───────────────┐
          driver-stdio  driver-http-sse  driver-mcp      ← new module
               │              │              │
          local agent    remote agent    MCP server(s)
                                         (rmcp client, stdio/HTTP/WS)
```

`driver-mcp` depends on `adapter-core` (for the `AgentDriver` trait) and `adapter-model` (for the DTOs), plus `rmcp` as the MCP client SDK. It does not depend on `protocol-a2a-*`/`protocol-acp-*` — the module works exclusively at the driver level, below the protocol layer.

## 3. Dependencies

```toml
[dependencies]
adapter-core = { path = "../adapter-core" }
adapter-model = { path = "../adapter-model" }
rmcp = { version = "0.8", features = ["client"] }
tokio = { workspace = true }
async-trait = { workspace = true }
serde_json = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
```

## 4. Configuration

A new `AgentTransportConfig` variant in `adapterd-config` (see `crates/adapterd/src/config.rs`), symmetric to the existing `Stdio`/`HttpSse`:

```rust
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "driver", rename_all = "kebab-case")]
pub enum AgentTransportConfig {
    Stdio { /* existing */ },
    HttpSse { /* existing */ },
    Mcp {
        /// Transport to the MCP server itself: how rmcp connects to it.
        #[serde(flatten)]
        transport: McpTransportConfig,
        /// Explicit allowlist of tool names that should become skills. Empty =
        /// all of the server's tools (not recommended for remote/public profile —
        /// see the security section).
        #[serde(default)]
        allowed_tools: Vec<String>,
        /// Timeout for discovery (tools/list) at startup.
        #[serde(default = "default_mcp_discovery_timeout")]
        discovery_timeout_seconds: u64,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "mcp_transport", rename_all = "kebab-case")]
pub enum McpTransportConfig {
    Stdio {
        command: PathBuf,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: HashMap<String, String>,
    },
    Http {
        endpoint: String,
        #[serde(default)]
        token_env: Option<String>,
        #[serde(default)]
        allow_http_development: bool,
    },
}

fn default_mcp_discovery_timeout() -> u64 { 10 }
```

Example `adapter.yaml`:

```yaml
agents:
  - id: search-mcp
    skills: []                 # populated automatically from allowed_tools at startup
    driver: mcp
    mcp_transport: stdio
    command: ./mcp-servers/search-server
    allowed_tools: ["web_search", "fetch_page"]
    discovery_timeout_seconds: 10
    limits:
      max_concurrent_tasks: 4
      default_timeout_seconds: 60
```

`allowed_tools` is a mandatory allowlist in the remote/production profile. An empty list (allow all of the server's tools) is acceptable only in the local/dev profile — this is symmetric to the public-demo rule from your memory: "reject arbitrary external agent endpoints", applied here to tools instead of endpoints. [memory:1]

## 5. Discovery: MCP tools → skills

At startup, `McpDriver::new()`:

1. Establishes the MCP connection via `rmcp` (stdio spawn or HTTP connect, depending on `McpTransportConfig`).
2. Performs the `initialize` handshake and reads the server's capability negotiation result (`tools`, `tools.listChanged`, `progressToken` support, etc. — stored in `McpServerCapabilities` inside the driver).
3. Calls `tools/list` (with pagination, if the server uses it). [web:341]
4. Filters the result through `allowed_tools` if set; otherwise takes everything.
5. Each remaining tool is turned into a skill: `skill_id = tool.name`; the tool's JSON schema is stored for later input validation in `invoke()`.
6. If discovery does not complete within `discovery_timeout_seconds`, the driver is considered unhealthy, the `RegisteredAgent` is not registered, and `adapterd` logs an explicit error at startup (the whole process does not panic if this is one of several agents — the others continue registering).

If the server declared `tools.listChanged: true`, the driver subscribes to `subscriptions/listen` with `toolsListChanged: true` [web:343] and updates its internal skill list on the fly — but in this version it does **not** change the already-registered `RegisteredAgent.skills` in real time (see section 9, "Known limitations").

## 6. Mapping the `AgentDriver` trait → MCP operations

```rust
pub struct McpDriver {
    id: String,
    client: rmcp::Client,             // placeholder type, see the exact rmcp 0.8 API
    server_capabilities: McpServerCapabilities,
    tool_schemas: HashMap<String, serde_json::Value>, // skill_id -> inputSchema
    default_timeout: Duration,
}

#[derive(Clone, Debug, Default)]
struct McpServerCapabilities {
    supports_progress: bool,
    supports_cancellation: bool,
    supports_input_required: bool,   // experimental SEP, see section 7
}
```

### `id()` / `capabilities()`

`capabilities()` returns a `DriverCapabilities` **derived from the actual `McpServerCapabilities`**, not a hardcode:

```rust
fn capabilities(&self) -> DriverCapabilities {
    DriverCapabilities {
        streaming: self.server_capabilities.supports_progress,
        cancellation: self.server_capabilities.supports_cancellation,
        provide_input: self.server_capabilities.supports_input_required,
    }
}
```

### `health()`

A lightweight MCP `ping` (if the server supports it) or a repeated `tools/list` with a short timeout as a fallback. No heavier than the health-check of the other drivers.

### `invoke(task_id, request) -> Result<mpsc::Receiver<DriverEvent>, CoreError>`

1. Resolves `skill_id` from `request` into the MCP tool name (already checked at the `AgentRegistry::resolve` stage; here it is just a schema lookup).
2. Translates `request.input: Vec<Part>` into the MCP `arguments` JSON object **according to the input schema of the specific tool** — not in a universal way:
   - `Part::Text { text }` → if the schema expects a specific string-typed field, put it there; if the schema is an arbitrary object, use a convention (for example, `{"input": text}` or a configurable per-tool mapping in a future version).
   - `Part::Json { value }` → directly as `arguments` if `value` is already an object; otherwise wrap it.
   - `Part::FileRef { uri, mime_type }` → into the MCP resource reference format if the tool expects a resource parameter; otherwise an explicit "tool does not accept file input" error.
3. If `self.server_capabilities.supports_progress`, adds `_meta.progressToken` to the request [web:353] and subscribes to `notifications/progress` on the response stream of this specific request — not the shared `subscriptions/listen` (progress is request-scoped, not a global subscription [web:343]).
4. Sends `tools/call`.
5. Translates the event stream into `DriverEvent`:
   - `notifications/progress` → `DriverEvent::Progress { message, percent }`.
   - Final `tools/call` result with `isError: false` → `DriverEvent::Completed(parts)`, where `parts` is built from the result's `content: ContentBlock[]` (text/resource/image blocks → `Part::Text`/`Part::FileRef`/`Part::Json`).
   - Final result with `isError: true` → `DriverEvent::Failed(PublicError { message: <from content>, retryable: false })`.
   - `InputRequiredResult` (if the server supports the experimental SEP) → `DriverEvent::InputRequired(InputRequest { question: <from the result> })`, the task moves to `WaitingForInput` — the same as for the stdio/http-sse drivers.
6. Returns an `mpsc::Receiver<DriverEvent>`, like the other drivers.

### `cancel(task_id) -> Result<(), CoreError>`

If `self.server_capabilities.supports_cancellation` — sends the MCP cancellation notification for the corresponding request ID. If the server did not declare this capability — returns `Ok(())` as a no-op **with an explicit `tracing::warn!`**, not a silent success: `AdapterCore::cancel()` already checks `agent.driver.capabilities().cancellation` before calling `driver.cancel()` (this is confirmed by reading the actual `adapter-core/src/lib.rs` code), so if `capabilities()` honestly returns `false`, the driver's `cancel()` will not be called at all in the normal flow — this branch is defensive, in case of a direct call.

### `provide_input(task_id, input) -> Result<(), CoreError>`

If `self.server_capabilities.supports_input_required` — sends a continuation request following the experimental SEP-1686/`InputRequiredResult` pattern [web:341][web:350] (the exact wire format depends on the final ratification of the SEP at the time of implementation — **this is an open risk**, see section 9). If the server does not support it — `Err(CoreError::InvalidRequest("MCP server does not support mid-call input"))`, symmetric to the existing check in `adapter-core::provide_input()`.

## 7. Known protocol risks

**`InputRequiredResult`/SEP-1686 is experimental, not a finalized part of the spec** at the time of checking (marked as a SEP, not as ratified core spec) [web:350]. A multi-turn implementation via this path must be feature-gated and explicitly marked as experimental in the config (`allow_experimental_input_required: bool`, default `false`), so that it does not break when the SEP changes before finalization.

**`tasks/list`/task primitive (SEP-1686)** — a separate concept of long-running tasks in MCP, distinct from `tools/call`, also experimental [web:350]. Do not confuse it with the ACP/A2A task lifecycle — if a server supports the MCP task primitive, that is a separate, closer analog of ACP, worth considering as an alternative/additional mapping in a future version of `driver-mcp`, but not in the MVP.

**Protocol versioning.** MCP 2026-07-28 changes the resource subscription model (`subscriptions/listen` instead of `resources/subscribe`/`unsubscribe`) [web:343]. `driver-mcp` must explicitly check the server's protocol version at `initialize` and support at least one stable version back (2025-11-25, judging by the compatibility `rmcp` states [web:351]), rather than relying only on the newest one.

## 8. Security

A direct application of the canonical secure-by-profile principle and your public-demo rule:

- **Local profile**: an MCP stdio server as a child process — the same thing that already exists for `driver-stdio` (subprocess ownership boundary), no additional requirements.
- **Remote profile**: the MCP HTTP transport requires TLS (`allow_http_development` flag, symmetric to `driver-http-sse`), bearer token from `token_env`.
- **The `allowed_tools` allowlist is mandatory outside the local/dev profile** — the server can add a new dangerous tool at any moment (`tools/list_changed`), and without an allowlist that would automatically become a callable skill without review. This is a direct analogy to the "do not accept arbitrary external agent endpoints" rule from your public demo policy. [memory:1]
- **Input schema validation before sending the MCP call**: `driver-mcp` must validate `request.input` against the stored `inputSchema` **on its own side**, before sending `tools/call` — not relying only on server-side validation — so as to give a fast, clear `CoreError::InvalidRequest` instead of an opaque MCP-level error.
- **Do not proxy MCP resource URIs directly without checking** — if a tool returns a `resource` content block with an arbitrary URI, `driver-mcp` must not automatically fetch that URI on the adapter-connector side without an explicit capability/allowlist — the same SSRF risk the canonical document already mentions for transport discovery manifests.

## 9. Known MVP limitations

- Dynamic updating of `RegisteredAgent.skills` on
  `notifications/tools/list_changed` — **implemented** (ADR-0001 R1,
  commit `625545b`): background watcher + re-discovery + hot update in
  the registry (see `spawn_list_changed_watcher`,
  `adapter-core::AgentRegistry::update_skills`).
- Multi-turn via `InputRequiredResult` is not supported:
  `capabilities().provide_input` returns `false`, `provide_input()`
  returns `CoreError::InvalidRequest` ("MCP driver does not support
  mid-call input in this version"). The experimental SEP is
  not implemented, and there is no `allow_experimental_input_required`
  flag in the config.
- MCP `prompts`/`resources` primitives (separate from `tools`) are not
  mapped in this version — `driver-mcp` works only with the `tools`
  capability. If access to MCP resources as part of the agent context
  is needed, that is a separate future task.
- Pagination of `tools/list` is supported during discovery, but re-discovery on
  a `list_changed` notification (hot update) must handle multi-page responses
  correctly as well.

## 10. Tests

- Unit: `Part` ↔ MCP `arguments`/`content` mapping for each `Part` type, including edge cases (schema does not match the expected format — explicit error, not silent best-effort).
- Unit: `DriverCapabilities` is correctly derived from a mock `McpServerCapabilities` for all combinations (progress/no-progress, cancellation/no-cancellation).
- Integration: a real MCP stdio test-server (a minimal echo-tool server from the `rmcp` examples can be used) — full round-trip `invoke()` → `Completed`.
- Integration: cancellation path with a mock server both supporting and not supporting `notifications/cancelled`.
- Security test: the `allowed_tools` allowlist actually blocks undeclared tools, even if the server returns them in `tools/list`.

## 11. Definition of done

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Plus, in the PR: confirmation of the MCP spec version the module was tested against; an explicit list of experimental features enabled/disabled by default; the result of an integration test against at least one real MCP server (not only a mock).

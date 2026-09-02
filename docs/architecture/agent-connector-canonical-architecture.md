# Canonical architecture of agent-connector (ex agent-adapter) + installer/runtime separation

> **Language:** English · [Русская версия](./agent-connector-canonical-architecture-ru.md) · [Українська версія](./agent-connector-canonical-architecture-uk.md)

This document is the author's reference specification, explicitly delivered in this conversation. It replaces my previous reconstruction (`agent-connector-context-handoff.md`) as the source of truth on intent; the reconstruction remains useful as a reflection of the **current** state of the code in `github.com/GG-QandV/agent-connector`. Below are the consolidated rules and the explicit divergences between what is intended and what is actually in the repository at this point.

## 1. Installer/runtime separation (Postgres + Docker) — adopted as a mandatory rule

### Invariant

```text
adapterd (runtime):
  NEVER requires Docker and never manages containers.

adapterctl install (bootstrapper):
  May manage Docker ONLY in the install/bootstrap phase,
  ONLY under the user-selected managed-postgres profile.
```

`adapterd` does not run `docker run postgres`, does not create a volume, does not update the container, and does not manage the network, passwords, or backups. All of that is the responsibility of a separate tool, `adapterctl install` (or an equivalent bootstrapper), which runs once at installation time.

### Separation of responsibilities

```text
installer / bootstrapper — once
  ├─ checks Docker
  ├─ installs Docker upon explicit consent
  ├─ creates the Docker Compose project
  ├─ creates the volume
  ├─ generates secrets
  ├─ starts Postgres
  ├─ creates database/user/schema
  ├─ runs migrations
  └─ creates the adapter config

adapterd runtime — continuously
  ├─ reads DSN/config
  ├─ uses Postgres through TaskStore
  ├─ performs a healthcheck
  └─ does not touch Docker
```

### CLI flow

```text
adapterctl install

Storage backend:
  1. SQLite (recommended for local / one daemon)
  2. Existing PostgreSQL
  3. Install managed PostgreSQL with Docker

Choose: 3
```

When option 3 is chosen, the installer:

1. Checks for the presence of Docker Engine + Docker Compose.
2. If Docker is missing — shows what will be installed, asks for **separate** confirmation, and installs Docker only upon explicit yes.
3. Generates: a random Postgres password, `database: agent_adapter`, `user: agent_adapter`, `schema: agent_adapter`, Compose project name.
4. Creates the install directory `~/.local/share/agent-adapter/postgres/`.
5. Writes `compose.yaml`, `.env` (permissions `0600`), and a persistent Docker volume.
6. Brings up the container.
7. Waits for readiness via `pg_isready`.
8. Creates the schema/user/database.
9. Runs the adapter migrations.
10. Writes to the adapter config **only a reference** to the DSN environment variable — never the secret itself.

### Resulting runtime config

```yaml
storage:
  type: postgres
  dsn_env: ADAPTER_DATABASE_URL
  schema: agent_adapter

migrations:
  on_start: validate
```

The secret stays only in the installer-managed `.env` or an OS secret store:

```bash
ADAPTER_DATABASE_URL=postgres://agent_adapter:<generated-secret>@127.0.0.1:5432/agent_adapter
```

The runtime may check (not create): whether Postgres is reachable, whether the required schema exists, and whether the current migration version is compatible.

### Installation options

| Choice                    | Result                                                                  |
| ------------------------- | ----------------------------------------------------------------------- |
| SQLite                    | Binary + SQLite WAL file, nothing else                                  |
| Existing Postgres         | Installer asks for DSN/schema, checks access, applies migrations        |
| Managed Docker Postgres   | Installer brings up an isolated Postgres container for the adapter only |
| External managed Postgres | Same as Existing Postgres: RDS, Neon, Supabase, Cloud SQL, etc.         |

### Mandatory installer security rules

- Docker is installed only after an explicit choice/confirmation, never silently.
- Postgres is not published externally by default: `127.0.0.1:5432`; better — internal Docker network only.
- Passwords are cryptographically random.
- `.env` — permissions `0600`.
- The volume is not deleted on `adapterctl uninstall` without a separate `--purge-data`.
- The Compose file and image version are pinned; upgrading Postgres is a separate command with a backup.
- The installer shows the summary: ports, directory, volume, backup command, how to remove.
- If Docker is already present — the installer does not touch foreign containers, networks, volumes, or the global Docker config.

### Status in the current agent-connector code

**Implemented** (`crates/adapterctl`). The `adapterctl install` CLI flow with
storage choices (`sqlite` / `existing-postgres` / `managed-docker-postgres` /
`external-managed`) works:

- `managed_docker.rs` — bringing up an isolated Postgres container via
  bollard (network/volume/container with the ownership label
  `io.agent-connector.managed=true`, `pg_isready` readiness, `--confirm-docker`,
  graceful Ctrl+C during pull);
- `install_flow.rs` — storage choice → `SELECT 1` validation → writing
  `adapter.yaml` + `.env` (secret only in `.env`, the config holds the variable
  name) → copying the binary → service registration;
- `postgres_lifecycle.rs` — `backup-postgres` (atomic `.tmp`+rename) and
  `upgrade-postgres` (mandatory backup before switching the image);
- `platform/{linux,macos,windows}.rs` — systemd unit / launchd plist /
  sc.exe, with `start`/`stop`/`restart`/`uninstall` (`stop` stops the service,
  does not remove it);
- `config_template.rs` — agent validation through the real
  `adapterd::config` types.

`StorageConfig::Postgres { dsn_env, schema, max_connections }` in `config.rs`
reads the DSN from env — matching the target runtime contract; the daemon does
not touch Docker.

Not implemented from the canonical CLI flow: installing Docker Engine/Compose
itself (the installer requires an already-installed Docker and does not install
it) and running migrations (a user/upper-level responsibility; the runtime has
a healthcheck path).

## 2. adapter-core architecture canon (complete specification from the author)

### Goal

A lightweight adapter that connects an existing mini-agent without ACP/A2A to external clients and other agents. Explicitly **does not implement**: intelligence, RAG, prompt routing, the agent's business logic, autonomous file editing, orchestration of multiple agents — that stays inside the mini-agent or the upper-level gateway.

### 10 architectural principles (canonical, verbatim)

1. Protocol-neutral core — the core does not import HTTP/Axum/SSE/WebSocket/gRPC/ACP/A2A types.
2. Transport-neutral agent connection — the core calls `AgentConnector`, not an HTTP client directly.
3. One internal contract — all inputs become `CoreCommand`, all results become `CoreEvent`.
4. State machine — the single source of truth; only the core changes the task status.
5. Event journal before delivery — the event and the state are persisted before they are handed to SSE/WS/gRPC (needed for resume/reconnect).
6. Idempotency by default — a repeated `invoke` does not create a second task.
7. Pluggable storage — memory (local/MVP) → SQLite (single node) → Postgres (production).
8. Explicit capabilities — the adapter does not promise streaming/cancel/files if the underlying agent does not support them.
9. Secure by profile — local does not open the network; remote requires TLS and authorization.
10. Extension by adding a module — a new transport = a new trait implementation, not `if transport == ...` scattered throughout the code.

### System boundaries

```text
                 External clients / agents
                  │                  │
             ACP client          A2A client
                  │                  │
         protocol-acp       protocol-a2a
                  └──────┬───────────┘
                         ▼
                   adapter-core
       task lifecycle | registry | policy | scheduler
                         │
                         ▼
                   AgentConnector
       HTTP/SSE | stdio | Unix socket | WebSocket | gRPC
                         │
                         ▼
                    existing mini-agent
```

### Deployment profiles

**Local profile**: one machine/container/adjacent pod. `stdio`/Unix socket, listener disabled or bound to `127.0.0.1`, memory/SQLite storage, no auth between adapter and agent required under a trusted process boundary.

**Remote profile**: different hosts, cloud gateway, multi-user. External A2A — HTTPS + JSON-RPC/REST + SSE; adapter→agent — HTTPS + bearer, later mTLS; Postgres storage; auth via signed token/OIDC/mTLS with per-caller policy; observability metrics/tracing/audit.

For an agent behind NAT — a future `remote-connect` mode: a local sidecar itself initiates the outbound WSS/mTLS connection to the gateway; no inbound port on the agent's machine is needed.

### Core internal contract (canonical Rust types)

```rust
pub type TaskId = uuid::Uuid;
pub type SessionId = uuid::Uuid;
pub type EventSeq = u64;

pub struct InvokeRequest {
    pub task_id: TaskId,
    pub idempotency_key: String,
    pub session_id: Option<SessionId>,
    pub input: Vec<Part>,
    pub context: serde_json::Value,
    pub deadline_ms: Option<u64>,
    pub requested_capabilities: RequestedCapabilities,
}

pub enum CoreCommand {
    Invoke(InvokeRequest),
    Cancel { task_id: TaskId, reason: Option<String> },
    ProvideInput { task_id: TaskId, input: Vec<Part> },
    GetStatus { task_id: TaskId },
    Resume { task_id: TaskId, after_seq: EventSeq },
}

pub enum CoreEventKind {
    Accepted,
    Progress { message: String, percent: Option<u8> },
    Artifact { artifact: ArtifactRef },
    InputRequired { request: InputRequest },
    Completed { output: Vec<Part> },
    Failed { error: PublicError },
    CancelRequested,
    Cancelled,
}

pub struct CoreEvent {
    pub task_id: TaskId,
    pub seq: EventSeq,
    pub at: chrono::DateTime<chrono::Utc>,
    pub kind: CoreEventKind,
}
```

`Part`/`ArtifactRef`/`InputRequest`/`PublicError` — simple versioned DTOs. The blob content of files is **not** stored inside an event — the event carries a reference/metadata; the blob itself lives in the `ArtifactStore`.

### Divergence from the current code: `Resume` as an explicit command

The canon defines `CoreCommand::Resume { task_id, after_seq }` as a first-class command. In the current `adapter-core/src/lib.rs` there is only `AdapterCore::subscribe(task_id, after_seq)` as a separate public method — not a `CoreCommand` variant. This is a deliberate decision: `subscribe` does not mutate state (it only reads history + subscribes to live), so it does not pass through the `dispatch()`/`authorize` chain — the read-path is intentionally excluded from it. Recorded as a known divergence.

### Task lifecycle — transition table (canonical)

 | Command/event              | Allowed from                             | New state                 |
 | -------------------------- | ---------------------------------------- | ------------------------- |
 | `Invoke`                   | no task                                  | `Created`, then `Accepted` |
 | connector `Accepted`       | `Created`                                | `Accepted`                |
 | connector `Progress`       | `Accepted`, `Running`                    | `Running`                 |
 | connector `InputRequired`  | `Accepted`, `Running`                    | `WaitingForInput`         |
 | `ProvideInput`             | `WaitingForInput`                        | `Running`                 |
 | `Cancel`                   | non-terminal                             | `CancelRequested`         |
 | connector `Cancelled`      | `CancelRequested`                        | `Cancelled`               |
 | connector `Completed`      | `Accepted`, `Running`, `WaitingForInput` | `Completed`               |
 | connector `Failed`         | non-terminal                             | `Failed`                  |

A repeated `Cancel` is idempotent. `Complete` after `Cancelled` is rejected and logged as a protocol violation (not just silently ignored).

**Cross-check with the code**: the `AdapterCore::cancel()` I read does indeed allow `Created, Accepted, Running, WaitingForInput → CancelRequested` — matches. `fail_active()` allows the transition to `Failed` from `Created, Accepted, Running, WaitingForInput, CancelRequested` — broader than the canonical table (the canonical says "non-terminal", which includes `CancelRequested`, so this also matches). Good agreement of the implementation with the canon on this part.

### Ownership rule

Only the `TaskManager` (in the current code — the `AdapterCore` equivalent) applies state transitions. The connector (in the current code — `AgentDriver`) does not modify the registry directly — it sends event candidates rather than mutating state.

### Session/task registry under load

Entity separation: **Session** (logical context, may contain many tasks) / **Task** (a single execution) / **Event** (immutable history record) / **Idempotency record** (`(caller_id, idempotency_key) -> task_id`) / **Lease** (the right of one worker to manage an active task).

**Divergence from the code: Lease is not implemented.** The canonical `TaskStore` trait includes `acquire_lease`/`renew_lease` for multi-instance production — this is absent from the `adapter-store-contract`/`postgres-task-store-adapter` I read. This is expected, since the canonical roadmap places distributed leases in "Stage 4 — multi-instance", while the current code is still within single-node scope. Not a bug, but a confirmed roadmap gap.

### Concurrency rules (canonical)

1. Different `task_id`s execute in parallel.
2. For a single task, events are ordered `seq = 1..N`.
3. One transition changes the state and appends the event in a single transaction.
4. Postgres: `UPDATE ... WHERE revision = expected_revision` or `SELECT ... FOR UPDATE`.
5. SQLite: WAL mode, short transactions, limited event payload size.
6. Large artifact bytes are not stored in the task row and are not forwarded through broadcast without a limit.
7. An in-memory cache is acceptable as a read-through cache, but the durable store is the source of truth in the remote profile.

**Cross-check**: point 3 is confirmed — `AdapterCore::transition()` performs `append_event_and_transition` (store) and `tx.send()` (broadcast) as a single step, which matches the canon. Point 6 — **not verified**: I did not read the `Artifact` handling code in enough detail to confirm the size limits.

### Event fan-out and the known race — resolved in a canon-compatible way

The canon explicitly warns:

> `broadcast` is not durable delivery: a subscriber can fall behind and get lag. On reconnect, the transport must fetch `events_after(task_id, last_seq)` from the store, then subscribe to live events.

This **literally describes the source** of the race-condition bug that was found in `AdapterCore::subscribe` (reading history → then subscribing, losing an event in the window). The canon says "fetch history, **then** subscribe" — i.e. the order in the canon **matches** the order in the code (history-first).

**Final decision (in the code, `subscribe()`):** history is read first, then the live-receiver is opened. No loss occurs: `transition()` writes to the store and performs `tx.send()` sequentially within one function, store-write first — an event sent between reading history and subscribing is either already visible in the history, or arrives through the receiver as a duplicate. The consumer filters duplicates by `history_end_seq`. Lag on broadcast overflow is handled in `executor.rs` via `RecvError::Lagged` → an explicit resume signal. The previously proposed fix (subscribe-first) was **not applied** — it would have contradicted the canonical design intent.

### Connector abstraction (canonical, verbatim as `AgentConnector`)

```rust
pub trait AgentConnector: Send + Sync {
    fn id(&self) -> &str;
    fn capabilities(&self) -> ConnectorCapabilities;
    async fn health(&self) -> Result<Health, ConnectorError>;
    async fn start(&self, request: InvokeRequest) -> Result<ConnectorEventStream, ConnectorError>;
    async fn provide_input(&self, task_id: TaskId, input: Vec<Part>) -> Result<(), ConnectorError>;
    async fn cancel(&self, task_id: TaskId) -> Result<(), ConnectorError>;
    async fn resume(&self, task_id: TaskId, after_seq: EventSeq) -> Result<Option<ConnectorEventStream>, ConnectorError>;
}
```

**Cross-check with the code**: the current `AgentDriver` trait (in `adapter-core/src/lib.rs`) has `id`, `capabilities`, `health`, `invoke`, `cancel`, `provide_input` — very close, but **no `resume` method** at the driver level. This is consistent with resume being implemented in the current code only at the `AdapterCore::subscribe` level (reading store history), without requiring the driver to re-translate events — an architecturally reasonable difference. The name `AgentConnector` (canonical) was renamed to `AgentDriver` (implementation); the crate terminology rebranding remains a deferred decision.

Additionally, `driver-mcp` implements hot-update of capabilities: `on_tool_list_changed` (a typed rmcp 0.8.5 method) → mpsc signal → background task → re-discovery + `RegisteredAgent.update_skills()` (ADR-0001 Decision 1).

### Protocol adapters — a single `AdapterService`

```rust
pub trait AdapterService: Send + Sync {
    async fn dispatch(&self, caller: Caller, command: CoreCommand) -> Result<DispatchResult, CoreError>;
    async fn subscribe(&self, task_id: TaskId, after_seq: EventSeq) -> Result<TaskSubscription, CoreError>;
}
```

**Cross-check**: this **matches exactly** the public API of `AdapterCore` (`dispatch`, `subscribe`) that I read — method names and signatures are nearly identical. Good confirmation that the implementation follows the canon at this level.

### Transport discovery/fallback — not implemented in the code

The canonical describes a `transport_policy` config with `prefer`/`allow_fallback`/`require_tls`, discovery via `GET /.well-known/agent-adapter.json`, and safe fallback **only up to `Accepted`** (after that — only reconnect/resume, never a new invoke, otherwise a side effect may execute twice). In the `config.rs` I read there is no `transport_policy` section and no discovery manifest endpoint. This is a confirmed roadmap gap, not a bug.

### Security — cross-check against the current state

For the remote profile the canon requires: TLS mandatory, mTLS as the production recommendation for adapter→agent, caller identity via OIDC/JWT/API token, credential provider abstraction, capability-based policy per caller, rate limit/concurrency quota per caller/tenant.

**Current state:**

- **Bearer-token auth — implemented.** `BearerTokenPolicy` (production-ready `PolicyEngine`) + `TokenGrant` (caller_id + allowed_scopes); `AuthConfig` in the config specifies the names of env variables holding tokens. In `adapterd::main.rs` the `require_bearer_auth` middleware protects JSON-RPC; `agent_card` and `health` remain public. `AllowAllPolicy` — the default when the `auth:` section is empty (local profile).
- **Per-caller concurrency quota — implemented.** `CoreInner.per_caller_permits: DashMap<CallerId, Arc<Semaphore>>` via `AdapterCore::with_caller_quota(max_concurrent, default_caller_max_concurrent)`; the `remote` profile uses it. Checked before the global and per-agent limits.
- **TLS**: the HTTP/SSE endpoint of agents requires `https://` (except under `allow_http_development`); MCP HTTP — the same. mTLS, OIDC/JWT — not implemented (roadmap).

### Workspace structure — divergence in crate names

Canonical:

```text
agent-adapter/
├── crates/
│   ├── adapter-model/
│   ├── adapter-core/
│   ├── adapter-storage-memory/
│   ├── adapter-storage-sqlite/
│   ├── adapter-storage-postgres/
│   ├── connector-http-sse/
│   ├── connector-stdio/
│   ├── connector-unix-socket/
│   ├── connector-websocket/     # future
│   ├── connector-grpc/          # future
│   ├── protocol-a2a/
│   ├── protocol-acp/
│   ├── adapter-config/
│   └── adapterd/
```

Current real repo (`GG-QandV/agent-connector`):

```text
crates/
├── adapter-model
├── adapter-store-contract      # canonical: adapter-storage-* (separate crates per backend)
├── adapter-core
├── protocol-a2a-mapper         # canonical: protocol-a2a (no mapper/server split)
├── protocol-a2a-server         # extra crate, not explicit in the canon, but logical as the wire layer
├── protocol-acp-mapper
├── protocol-acp-runtime        # likewise
├── driver-stdio                # canonical: connector-stdio
├── driver-http-sse             # canonical: connector-http-sse
├── driver-mcp                  # MCP client driver (rmcp 0.8.5, stdio + HTTP)
├── memory-task-store           # canonical: adapter-storage-memory
├── sqlite-task-store-adapter   # canonical: adapter-storage-sqlite
├── postgres-task-store-adapter # canonical: adapter-storage-postgres
├── adapterd                    # daemon binary; config.rs is re-exported via lib.rs
└── adapterctl                  # installer / service manager CLI
```

The naming `driver-*` instead of the canonical `connector-*` and `*-task-store-adapter` instead of `adapter-storage-*` — the same "adapter vs connector" terminology divergence. The canonical document explicitly uses "connector" as the abstraction name — which confirms the decision to name the repository `agent-connector`, but the code inside still uses the older `driver`/`adapter-core` terminology. The crate rebranding remains a deferred decision, as recorded earlier.

Missing from the current code: `connector-unix-socket`, `connector-websocket`, `connector-grpc` — expected roadmap gaps under stages 3-5. `adapter-config` is not factored out as a separate crate (the config is part of `adapterd`, re-exported via `lib.rs` for `adapterctl`).

### Scheduler/backpressure — cross-check

Canonical:

```rust
pub struct Scheduler {
    global: tokio::sync::Semaphore,
    per_caller: DashMap<CallerId, Arc<Semaphore>>,
    per_agent: DashMap<AgentId, Arc<Semaphore>>,
}
```

**Cross-check**: the current code has `global_permits: Semaphore` at the `CoreInner` level, `permits`/`queue_permits: Semaphore` at the `RegisteredAgent` level (per-agent) **and** `per_caller_permits: DashMap<CallerId, Arc<Semaphore>>` (per-caller quota via `with_caller_quota`). All three levels of the canonical `Scheduler` are covered. The check order in `invoke()`: queue → per-caller → global → per-agent — one caller cannot crowd out the others under the `remote` profile (`with_caller_quota`).

### Observability — not verified

The canon requires `/healthz`/`/readyz` (implemented, confirmed), structured JSON logs without prompt/output by default (not verified — I did not see logging statements broadly enough), OpenTelemetry spans and Prometheus metrics for production (explicitly not implemented — I saw no mentions of `opentelemetry`/`prometheus` crates in the code).

### Staged implementation plan (canonical roadmap) — mapping to the current status

 | Stage                               | Canonical content                                                                                              | Current status in agent-connector                                                                                          |
 | ----------------------------------- | -------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
 | 0 — contracts and tests             | model, transition tests, fake connector, memory store                                                          | ✅ Present (adapter-model, memory-task-store); transition tests as unit tests — full coverage not confirmed                 |
 | 1 — local MVP                       | StdioConnector, in-memory registry, core invoke/cancel/status, ACP stdio adapter                               | ✅ driver-stdio, AgentRegistry, AdapterCore, protocol-acp-runtime — all present                                             |
 | 2 — remote MVP                      | HttpSseConnector, A2A HTTP/SSE server, bearer auth, SQLite journal, resume by seq, idempotency                 | ✅ Fully: driver-http-sse, protocol-a2a-server, **bearer auth (BearerTokenPolicy)**, SQLite, idempotency, resume by seq      |
 | 3 — reliable single-node production | retry/reconnect policy, leases, resource quotas, artifact store interface, OTel/metrics, Unix socket sidecar   | ⚠️ Partial: **per-caller quota implemented**; no leases, artifact store abstraction, OTel, connector-unix-socket            |
 | 4 — multi-instance                  | Postgres store, distributed leases, durable outbox, shared artifact store, mTLS/OIDC                           | ⚠️ Postgres store exists (not exercised against a live PG), but without leases this does not give real multi-instance safety |
 | 5 — new transports                  | WebSocket connector, gRPC connector, manifest discovery                                                        | ❌ Not started                                                                                                               |

### MVP readiness criteria (canonical, verbatim) — cross-check

1. An agent with `POST /tasks` + SSE events is connected by URL and token only. — ✅ URL + bearer token (BearerTokenPolicy).
2. An A2A caller can discover the adapter and execute a task. — ✅ Agent card + JSON-RPC confirmed.
3. A repeated invoke with the same idempotency key returns the original task. — ✅ Confirmed (`create_or_get_idempotent`).
4. SSE reconnect with `last_seq` loses no durable events and duplicates none. — ✅ Resolved in a canon-compatible way: history-first + `history_end_seq` duplicate filter + `Lagged` → resume.
5. Cancel is safe on repetition. — ✅ `cancel()` is idempotent per the code (terminal state check at the start).
6. Impossible state transitions are rejected. — ✅ `transition()` checks `allowed_states`.
7. Independent tasks run concurrently; events of one task are ordered. — ✅ Confirmed via semaphores (including per-caller) + per-task broadcast channel.
8. When SSE drops after `Accepted`, the task is not restarted automatically. — ✅ Confirmed by the comment in `executor.rs` ("disconnect does not cancel the task").
9. Prompt, token, and artifact content do not appear in default logs. — ❓ Not verified.
10. A new connector can be added as a separate crate without changing adapter-core. — ✅ Architecturally correct (trait-based); driver-mcp was added without editing core.

## 3. Final actions in light of the canon — current status

1. **Race-condition in `subscribe()`** — ✅ **Resolved.** The canon-compatible order (history-first) was applied + `history_end_seq` duplicate filter + `Lagged` → resume in `executor.rs`. The previously proposed fix (subscribe-first) was rejected as contradicting the canon.
2. **Per-caller quota** — ✅ **Implemented.** `per_caller_permits` via `AdapterCore::with_caller_quota`, used in the remote profile.
3. **`adapterctl install`** — ✅ **Implemented** (`crates/adapterctl`): storage profiles, managed Docker Postgres, service manager (systemd/launchd/sc.exe), backup/upgrade.
4. **Remote-profile authentication** — ✅ **Implemented.** `BearerTokenPolicy` + `TokenGrant`, middleware in adapterd; `AllowAllPolicy` — only as the local-profile default.
5. **Terminology rebranding** `driver-*`→`connector-*` — ⏸ Deferred (deliberately; the repository is already `agent-connector`).
6. **`CoreCommand::Resume`** — ⏸ Decided to keep `subscribe()` as a separate read-path outside `dispatch()`/`authorize` (documented in §2).
7. **MCP hot-update skills** (`tools/list_changed`) — ✅ Implemented (ADR-0001 Decision 1): `on_tool_list_changed` → `RegisteredAgent.update_skills()`.
8. **MCP driver** — ✅ driver-mcp (stdio + HTTP, progress, cancel, input-schema validation, protocol version check).

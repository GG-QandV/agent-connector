# User Guide — agent-connector

> **Language:** English · [Русская версия](./user-guide-ru.md) · [Українська версія](./user-guide-uk.md)

Guide for the operator/user of adapterd: installation, configuration,
service management, and day-to-day operation.

## 1. What this is

`agent-connector` is a layer that brings different agents into a single task
lifecycle: local (stdio), remote (HTTP/SSE), and MCP servers. From the outside
the `adapterd` daemon speaks A2A (HTTP/JSON-RPC) and ACP (stdio); inside, a
unified `adapter-core` stores tasks, idempotency, and events.

The architecture in a nutshell:

```
client (A2A/ACP)
   │
   ▼
adapterd ── adapter-core ── driver-stdio / driver-http-sse / driver-mcp ── agent
   │
   └── TaskStore (memory / sqlite / postgres)
```

## 2. Installation

### Option A: via adapterctl (recommended)

```bash
# from the repository root (cargo build --release runs there too)
sudo adapterctl install --storage sqlite --start
```

`adapterctl install` will:
1. build `adapterd` in release mode;
2. create a service user (`_adapterd` / `adapterd`);
3. copy the binary and write `adapter.yaml` + `.env` into the install-prefix
   (default `/opt/agent-connector`; change with `--prefix`);
4. register the service: systemd unit (Linux), LaunchDaemon (macOS),
   Windows service (sc.exe);
5. with `--start` — launch it right away.

Storage profiles (`--storage`):
| Value | What happens |
|---|---|
| `sqlite` | DB file in `data/` — nothing else |
| `existing-postgres` | you provide the DSN (`--postgres-dsn`), the installer checks `SELECT 1` |
| `managed-docker-postgres` | the installer spins up an isolated Postgres container itself (requires `--confirm-docker`) |
| `external-managed` | RDS/Neon/Supabase, etc. (same as existing, different name) |

Example install with managed Docker Postgres:

```bash
sudo adapterctl install --storage managed-docker-postgres --confirm-docker --start
```

Example with your own Postgres:

```bash
sudo adapterctl install --storage existing-postgres \
  --postgres-dsn "postgres://user:pass@127.0.0.1:5432/agent" \
  --config ./adapter.yaml --start
```

### Option B: manually (dev / without root)

```bash
cp config/adapter.example.yaml adapter.yaml
cargo build --release -p adapterd
./target/release/adapterd adapter.yaml
```

Secrets (Postgres DSN, bearer tokens) go into `.env` next to the config:
`adapterd` reads `.env` from the same directory itself on manual runs, and
when running as a service systemd (`EnvironmentFile=`) / launchd (via
`ADAPTERD_ENV_FILE`) does it.

## 3. Managing the service

| Command | Action |
|---|---|
| `adapterctl start` | start the service |
| `adapterctl stop` | stop (service registration is kept) |
| `adapterctl restart` | restart |
| `adapterctl uninstall` | remove the service (config/`.env` are deleted too) |
| `adapterctl uninstall --purge-data` | additionally delete `data/` and the managed Docker volume |
| `adapterctl backup-postgres backup.sql` | pg_dump the managed-Docker Postgres |
| `adapterctl upgrade-postgres postgres:17.0-alpine` | change the Postgres image (backup required beforehand) |

Requires root/sudo (or administrative rights on Windows).

## 4. Configuration

Base `adapter.yaml`:

```yaml
mode: local              # local | remote

storage:
  type: sqlite           # memory | sqlite | postgres
  path: ./data/adapter.db

runtime:
  max_concurrent_tasks: 32
  cleanup_interval_seconds: 3600

auth:
  bearer_tokens:
    - token_env: ADAPTER_BEARER_TOKEN   # name of the env var, not the token itself!
      caller_id: primary-client
      allowed_scopes: []

retention:
  task_ttl_days: 7
  event_ttl_days: 7
  idempotency_ttl_hours: 24
  cleanup_batch_size: 1000

agents:
  - id: stdio-agent
    skills: [code-review]
    driver: stdio
    command: ./agent
```

### Agents

**stdio** — local subprocess, speaks UAIC/1 (one JSON line at a time on
stdin/stdout):

```yaml
- id: local-agent
  driver: stdio
  command: /path/to/agent
  args: ["--flag"]
  working_dir: /path/to/work
  env:
    SOME_VAR: value
```

**http-sse** — remote agent over HTTP+SSE:

```yaml
- id: remote-agent
  driver: http-sse
  endpoint: https://agent.example.com
  token_env: AGENT_TOKEN      # optional
  allow_http_development: false   # true only for http:// in dev
```

**mcp** — connection to an MCP server (stdio or HTTP):

```yaml
- id: mcp-search
  driver: mcp
  mcp_transport: stdio        # stdio | http
  command: ./mcp-servers/search-server
  allowed_tools: [web_search, fetch_page]   # allowlist: which tools are exposed
  discovery_timeout_seconds: 10
```

Important about MCP:
- `allowed_tools` is **required in remote mode**. An empty list allows
  all of the server's tools (acceptable only in local/dev).
- Input arguments are validated against the server's `inputSchema` before the call.
- Supported MCP protocol versions: 2024-11-05, 2025-03-26, 2025-06-18.

### Authentication

An empty `auth:` section disables auth (`AllowAllPolicy`). To enable it,
provide the names of env vars holding bearer tokens. The token value goes only
in `.env`, never in `adapter.yaml`:

```yaml
auth:
  bearer_tokens:
    - token_env: ADAPTER_BEARER_TOKEN
      caller_id: primary-client
```

```bash
# .env
ADAPTER_BEARER_TOKEN=secret-token-value
```

## 5. Running the daemon

Locally (dev):

```bash
export RUST_LOG=info
cargo run -p adapterd -- adapter.yaml
```

As a service — `sudo systemctl start adapterd` / `launchctl kickstart -k
system/com.agent-connector.adapterd` / `sc start adapterd`.

Health and readiness (A2A HTTP):
- `GET /healthz` — process is alive
- `GET /readyz` — storage and registry are ready

## 6. Working with tasks (A2A)

adapterd listens on HTTP (default `0.0.0.0:8348`, change via the
`ADAPTERD_LISTEN` env var). JSON-RPC methods: `tasks/send`, `tasks/get`,
`tasks/cancel`, `session/update`, `message/send` — per the A2A specification.

Idempotency: the same `idempotencyKey` never creates a second task —
the existing one is returned.

## 7. Postgres lifecycle (managed Docker)

- The password is generated at install time and lives only in `.env`.
- The container/volume are marked with an ownership label — the installer will
  not touch a foreign resource with the same name.
- `upgrade-postgres` always takes a backup BEFORE changing the image.
- The volume is **not** deleted on `uninstall` without `--purge-data`.

## 8. Troubleshooting

| Symptom | What to check |
|---|---|
| service does not start | `journalctl -u adapterd -e` (Linux), `sudo launchctl print system/com.agent-connector.adapterd` (macOS), Event Viewer (Windows) |
| "environment variable is missing: X" | variable not set in `.env`/environment |
| "MCP endpoint must use https" | remote mode requires https; for dev enable `allow_http_development` |
| "unknown or disallowed MCP tool" | tool is not in `allowed_tools` or not declared by the server |
| Postgres validation failed | DSN is wrong; `SELECT 1` does not pass — check reachability/password |
| secrets not picked up | `.env` must sit next to the config; as a service — set the path via `ADAPTERD_ENV_FILE` (macOS) |
| no TTY available | non-interactive environment: pass `--storage` explicitly |

## 9. Known limitations

- MCP hot-update of skills on `tools/list_changed` — implemented (ADR-0001 R1,
  commit `625545b`), works without restarting the agent.
- MCP multi-turn (`input_required`) — not supported (`provide_input`
  returns an error).
- MCP `prompts`/`resources` are not mapped into skills/context.
- The macOS layer has no sandbox-exec isolation (Unix permissions only).

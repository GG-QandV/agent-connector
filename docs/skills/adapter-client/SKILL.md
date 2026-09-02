---
name: adapter-client
description: >-
  How to bring up and use agent-connector (the Universal Agent Adapter Runtime):
  where to get the binaries, how to start adapterd, what the config keys mean, how
  to attach an agent through each driver, how to call it as an A2A client, how to
  install it as a service with adapterctl, and what breaks in practice. Triggers:
  "start the adapter/connector", "deploy agent-connector", "attach an agent to the
  adapter", "call the adapter over A2A", "adapterctl install", "adapterd will not
  start", "where does the adapter listen".
---

> **Language:** English only. This is a machine-facing runbook; human documentation is in
> [`docs/guides/`](../../guides/) (EN/RU/UA).

# adapter-client — run and use agent-connector

`agent-connector` exposes one or more agents (local stdio processes, HTTP/SSE, MCP servers,
remote A2A/ACP agents) behind a single A2A task lifecycle, with durable storage. Two shipped
binaries: **`adapterd`** (the daemon) and **`adapterctl`** (installer/service manager).
Do not confuse it with `ACP-A2A_gateway`: the gateway routes *between* clients and agents;
this is the runtime that *makes an agent speak A2A*.

## 1. Get the binary

From the [releases page](https://github.com/GG-QandV/agent-connector/releases), one asset per
platform, each with a `.sha256` sidecar:
`adapterd-v<ver>-{linux-x86_64,windows-x86_64,darwin-arm64,darwin-x86_64}` (and the same four
for `adapterctl`).

```bash
sha256sum -c adapterd-v1.0.2-linux-x86_64.sha256
chmod +x adapterd-v1.0.2-linux-x86_64
```

TLS is `rustls` and SQLite is vendored, so **no OpenSSL is required on any OS**.
Building instead: `cargo build --release -p adapterd -p adapterctl` (needs a C compiler for
`ring`/SQLite; `rust-toolchain.toml` pins `stable`).

## 2. Start it

```bash
cp config/adapter.example.yaml adapter.yaml   # then edit
./adapterd adapter.yaml                        # config path is argv[1], default ./adapter.yaml
```

Startup order matters and is fixed: `.env` is loaded **before** logging, so `RUST_LOG` may come
from the env file. Env file resolution: `ADAPTERD_ENV_FILE` if set, else `.env` next to the
config file. Secrets (bearer values, Postgres DSN) live only in `.env`, never in YAML.

Default bind is `0.0.0.0:8348` — on a shared or public host set `ADAPTERD_LISTEN=127.0.0.1:8348`
(or a unix-scoped interface) unless you deliberately want inbound from the LAN.

## 3. Prove it is alive

```bash
curl -s localhost:8348/healthz        # process up
curl -s localhost:8348/readyz         # storage reachable, drivers up
curl -s localhost:8348/.well-known/agent-card.json   # A2A card: name "agent-connector", streaming=true
```

If `/readyz` is red, read `tracing` output for the failing driver — a mis-spawned stdio command
or an unreachable `endpoint` surfaces there, not on `/healthz`.

## 4. Talk to it (client side)

JSON-RPC 2.0 is served at `/` (methods from the pinned A2A SDK: `message/send`, `tasks/get`,
`tasks/cancel`). With auth configured, every JSON-RPC call needs the bearer token; the agent
card and health endpoints stay public.

```bash
curl -s -X POST localhost:8348/ -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"message/send","params":{
        "message":{"role":"user","parts":[{"kind":"text","text":"hello"}]}}}'
```

Skills are how you select an agent: each attached agent contributes its `skills` list to the
card, and the executor routes the request to the agent that owns the skill.

## 5. Attach agents — `agents[]` in the config

The `driver:` tag picks the transport (kebab-case, exactly as below):

| driver | fields | notes |
|---|---|---|
| `stdio` | `command`, `args`, `working_dir`, `env` | adapterd spawns the process; UAIC/1 NDJSON on stdio |
| `http-sse` | `endpoint`, `token_env`, `allow_http_development` | UAIC/1 over HTTP+SSE |
| `a2a-client` | `endpoint`, `token_env`, `wire_format`, `agent_card_url`, `request_timeout_seconds`, `allow_http_development` | reaches any A2A agent, including another adapter or the gateway; `wire_format: auto` probes SDK vs Spec dialect, card `protocolVersion` wins over the probe |
| `acp-client` | `command`, `args`, `working_dir` | spawns an external **ACP** agent (e.g. `opencode acp`, `hermes acp`, `gemini --acp`, or adapters `claude-agent-acp` / `codex-acp`) |
| `mcp` | `mcp_transport: stdio\|http`, `command`/`args` or `url`, `allowed_tools`, `discovery_timeout_seconds` | MCP tools become skills; `allowed_tools: []` means *all* tools — set an allowlist for anything remote |
| `anp` | `endpoint`, `peer_did`, `trust_policy`, `expected_key_ids`, `require_e2ee` | **experimental**; `require_e2ee` must be `false`; `insecure_dev` still requires an explicitly pinned `peer_did` or `expected_key_ids` |

Per-agent `limits`: `max_concurrent_tasks`, `max_queued_tasks`, `max_input_bytes`,
`max_event_bytes`, `default_timeout_seconds`.

## 6. Auth

```yaml
auth:
  bearer_tokens:
    - token_env: ADAPTER_BEARER_TOKEN   # name only; value comes from the environment
      caller_id: primary-client
      allowed_scopes: []                # empty = all skills of this adapter
```

Empty `bearer_tokens` = `AllowAllPolicy`: fine for local dev, never for a reachable host.
A `token_env` that is not set makes startup fail loudly by design — a partially loaded auth
policy is worse than no startup.

## 7. Storage, limits, retention

`storage.type`: `memory` (tests) · `sqlite` with `path` · `postgres` with `dsn_env`, `schema`,
`max_connections`. `runtime`: `max_concurrent_tasks`, `cleanup_interval_seconds`,
`shutdown_grace_seconds`. `retention`: `task_ttl_days`, `event_ttl_days`,
`idempotency_ttl_hours`, `cleanup_batch_size`. Keep data paths on persistent storage: `./data`
is git-ignored, and `/tmp` disappears on reboot (and on WSL shutdown).

## 8. Install as a service (adapterctl)

```bash
sudo adapterctl install [--prefix PATH] [--user NAME] [--storage sqlite|existing-postgres|managed-docker]
                        [--postgres-dsn DSN] [--confirm-docker] [--docker-network-only]
                        [--config PATH] [--skip-build] [--start-now]
sudo adapterctl start|stop|restart
sudo adapterctl upgrade-postgres <image-tag> [--prefix PATH]
sudo adapterctl uninstall [--prefix PATH] [--purge-data]
```

Backends: systemd unit (Linux), launchd plist (macOS), `sc.exe` (Windows — runs as the
`NT SERVICE\adapterd` virtual account). Since v1.0.2 the macOS plist starts the service as the
`--user` account the installer actually created and chowned files to. Managed Docker refuses to
act without `--confirm-docker`. Secrets go to `.env` next to the config, not into the YAML.

## 9. Where things go wrong

- **Nothing listens** → `ADAPTERD_LISTEN` collision or a failed bind: the error line names the
  address in `cannot bind http listener`.
- **`/readyz` fails, `/healthz` fine** → a driver is dead/unreachable; check `command`/`endpoint`
  and that the peer is up.
- **stdio agent dies instantly** → it must write ACP/UAIC frames to a **pipe**, not a redirected
  log file; keep `env` for headless flags (no browser, no re-auth).
- **401 on JSON-RPC but card is public** → expected: `auth` protects the RPC endpoint only.
- **`wire_format: auto` picks the wrong dialect** → set `sdk` or `spec` explicitly, or give
  `agent_card_url` so `protocolVersion` decides.
- **ANP config rejected** → `trust_policy: insecure_dev` without a pinned identity, or
  `require_e2ee: true` (not implemented).

## 10. Read next

[`docs/guides/user-guide.md`](../../guides/user-guide.md) ·
[`docs/guides/operations.md`](../../guides/operations.md) ·
[`docs/specs/driver-mcp-spec.md`](../../specs/driver-mcp-spec.md) ·
[`docs/architecture/protocol-compatibility.md`](../../architecture/protocol-compatibility.md)

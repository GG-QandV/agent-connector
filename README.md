# agent-connector
> **Language:** English · [Українська версія](./README-uk.md)
**Universal Agent Adapter Runtime** — transport-neutral middleware that exposes local
(stdio) and remote (HTTP/SSE/MCP/A2A/ACP) agents through one uniform task lifecycle with
durable storage, idempotency, retention and protocol mappers.

**Version:** 1.0.2 — release notes and asset checksums in [CHANGELOG.md](CHANGELOG.md) and
on the [releases page](https://github.com/GG-QandV/agent-connector/releases). The version
lives once in the root `Cargo.toml` (`[workspace.package]`) and is inherited by all 21 crates
via `version.workspace = true`.

## Install and run

### Option 1 — prebuilt binary

Grab `adapterd` (and `adapterctl`) for your platform from the
[release page](https://github.com/GG-QandV/agent-connector/releases); each asset has a
matching `.sha256`:

```bash
sha256sum -c adapterd-v1.0.2-linux-x86_64.sha256
```

TLS is `rustls` and SQLite is vendored through `sqlx`, so **no OpenSSL is required on any
OS**. Only a normal OS is needed at runtime.

### Option 2 — build from source

```bash
git clone https://github.com/GG-QandV/agent-connector.git
cd agent-connector
cargo build --release -p adapterd -p adapterctl
# Linux/macOS: ./target/release/adapterd adapter.yaml
# Windows:     .\target\release\adapterd.exe adapter.yaml
```

Requires Rust `stable` with `rustfmt` + `clippy` (auto-installed via `rust-toolchain.toml`)
and a C compiler for `ring`/SQLite codegen — MSVC "Desktop development with C++" on Windows,
Xcode Command Line Tools on macOS, `gcc` on Linux.

### Option 3 — first run in place

```bash
cp config/adapter.example.yaml adapter.yaml   # then edit: storage, auth, agents
./scripts/run-local.sh                        # or: cargo run -p adapterd -- adapter.yaml
```

`adapterd` creates the SQLite database under `./data/`, spawns the agents declared in
`adapter.yaml` and runs background retention cleanup. Logs go through `tracing`.

## Configuration

`config/adapter.example.yaml` documents every top-level key:

| Key | Meaning |
|---|---|
| `mode` | `local` or `remote` |
| `storage` | backend choice: `memory`, `sqlite`, `postgres` |
| `runtime` | concurrency and timeout settings |
| `auth` | bearer tokens protecting the JSON-RPC endpoint |
| `retention` | how long finished tasks and events are kept |
| `agents` | the agents exposed, each with its driver and transport |

Secrets (Postgres DSN, bearer tokens) are never stored in the YAML — `adapterctl` writes them
to a `.env` file next to the config.

## Architecture

![Architecture diagram](docs/architecture/architecture.svg)

Six layers: External Clients → Protocol Servers → Core Runtime → Storage → Drivers → Binaries.
Narrative: [docs/architecture.md](docs/architecture/architecture.md) ·
[docs/architecture/agent-connector-canonical-architecture.md](docs/architecture/agent-connector-canonical-architecture.md) ·
[docs/architecture/streaming-architecture.md](docs/architecture/streaming-architecture.md).

### Endpoints

| Route | Purpose |
|---|---|
| `/healthz` | liveness |
| `/readyz` | readiness (storage reachable, drivers up) |
| agent card + JSON-RPC | served by the pinned `a2a-server` SDK (see `Cargo.toml`) |

### Crates (21)

| Group | Crates |
|---|---|
| Contracts & core | `adapter-model`, `adapter-store-contract`, `adapter-core` |
| Protocol servers | `protocol-a2a-mapper`, `protocol-a2a-server`, `protocol-acp-mapper`, `protocol-acp-runtime`, `protocol-anp-profile` |
| Client drivers | `driver-stdio`, `driver-http-sse`, `driver-a2a-client`, `driver-acp-client`, `driver-mcp`, `driver-anp-client`, `anp-transport` |
| Storage | `memory-task-store`, `sqlite-task-store-adapter`, `postgres-task-store-adapter` |
| Binaries | `adapterd` (daemon), `adapterctl` (installer/service manager) |
| Test support | `anp-test-peer` |

### Drivers

| Driver | Transport | Status |
|---|---|---|
| `driver-stdio` | UAIC/1 NDJSON subprocess | ready |
| `driver-http-sse` | UAIC/1 HTTP+SSE | ready |
| `driver-a2a-client` | A2A SDK/Spec wire, dialect probe | ready |
| `driver-acp-client` | ACP stdio client | ready |
| `driver-mcp` | MCP (`rmcp` 0.8.5), stdio + HTTP | ready — discovery/invoke/progress/cancel via `CancellationToken`, hot skill update on `tools/list_changed` |
| `driver-anp-client` | ANP profile transport | P0 outbound (through Phase 5 sign-off) |

`driver-mcp` keeps the `RequestHandle` inside the spawned task and passes only a
`CancellationToken` outward, which avoids the moved-value conflict between
`await_response(self)` and `cancel(self, ..)`.

## Installing as a service: `adapterctl`

```bash
adapterctl install [--prefix PATH] [--user NAME] [--storage CHOICE]
                   [--postgres-dsn DSN] [--confirm-docker] [--docker-network-only]
                   [--config PATH] [--skip-build] [--start-now]
adapterctl start | stop | restart
adapterctl upgrade-postgres <image-tag> [--prefix PATH]
adapterctl uninstall [--prefix PATH] [--purge-data]
```

Service units: systemd (Linux), launchd (macOS), `sc.exe` (Windows). Managed-Docker Postgres
refuses to run without `--confirm-docker`. Ready-made unit:
[`deploy/systemd/adapterd.service`](deploy/systemd/adapterd.service); Postgres compose file:
[`deploy/docker-compose.postgres.yaml`](deploy/docker-compose.postgres.yaml).

## Development

```bash
./scripts/check.sh                       # fmt + clippy (-D warnings) + tests
cargo test --workspace                   # 244 tests at v1.0.2
cargo run -p adapterd -- adapter.yaml    # run locally
```

Test layout: `tests/contract/`, `tests/integration/`, `tests/fixtures/`. ANP message samples:
`examples/anp/*.json`.

## Documentation

Start with the [documentation index](docs/README.md). Layout: `guides/` (how-to),
`architecture/` (design narrative + diagrams), `specs/` (normative specifications),
`strategy/` (protocol strategy and roadmap), `adr/`, `schemas/`, `dev/` (technical debt).

| Topic | EN | RU | UA |
|---|---|---|---|
| User guide | [guides/user-guide.md](docs/guides/user-guide.md) | [→](docs/guides/user-guide-ru.md) | — |
| ANP user guide | [guides/anp-user-guide.md](docs/guides/anp-user-guide.md) | [→](docs/guides/anp-user-guide-ru.md) | [→](docs/guides/anp-user-guide-uk.md) |
| Operations | [guides/operations.md](docs/guides/operations.md) | [→](docs/guides/operations-ru.md) | — |
| Contributing | [guides/contributing.md](docs/guides/contributing.md) | [→](docs/guides/contributing-ru.md) | — |
| Local setup | [guides/LOCAL_AGENT_REPO_SETUP.md](docs/guides/LOCAL_AGENT_REPO_SETUP.md) | [→](docs/guides/LOCAL_AGENT_REPO_SETUP-ru.md) | — |
| Architecture | [architecture/architecture.md](docs/architecture/architecture.md) | [→](docs/architecture/architecture-ru.md) | — |
| Canonical architecture | [architecture/agent-connector-canonical-architecture.md](docs/architecture/agent-connector-canonical-architecture.md) | [→](docs/architecture/agent-connector-canonical-architecture-ru.md) | — |
| Streaming | [architecture/streaming-architecture.md](docs/architecture/streaming-architecture.md) | [→](docs/architecture/streaming-architecture-ru.md) | — |
| MCP driver spec | [specs/driver-mcp-spec.md](docs/specs/driver-mcp-spec.md) | [→](docs/specs/driver-mcp-spec-ru.md) | — |
| A2A dialects spec | [specs/SPEC-a2a-dialects-gateway-adapter.md](docs/specs/SPEC-a2a-dialects-gateway-adapter.md) | [→](docs/specs/SPEC-a2a-dialects-gateway-adapter-ru.md) | — |
| A2A protocol strategy 2026 | [strategy/A2A-protocol-strategy-2026.md](docs/strategy/A2A-protocol-strategy-2026.md) · [summary](docs/strategy/A2A-protocol-strategy-2026.summary.md) | [→](docs/strategy/A2A-protocol-strategy-2026-ru.md) | [→](docs/strategy/A2A-protocol-strategy-2026-uk.md) |
| Technical debt | [dev/TECH_DEBT.md](docs/dev/TECH_DEBT.md) | [→](docs/dev/TECH_DEBT-ru.md) | — |
| ADRs · JSON schemas | [adr/](docs/adr/) · [schemas/](docs/schemas/) | — | — |

Design specs, review comments and other working material are deliberately **not** in the
repository: they live locally under `docs/design/` and `docs/marketing/`, both ignored via
`.gitignore`.

## License

BSL 1.1 — see [LICENSE.txt](LICENSE.txt).

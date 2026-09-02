# Architecture

> **Language:** English · [Русская версия](./architecture-ru.md) · [Українська версія](./architecture-uk.md)

Agent-connector is a modular runtime on top of the **Universal Agent Integration
Contract (UAIC)**. It provides a single task lifecycle regardless of
the agent's transport (a stdio process or remote HTTP/SSE) or the client protocol
(A2A or ACP).

## Principles

- `adapter-model` — DTOs/identifiers only, no runtime.
- `adapter-core` — lifecycle, registry, policy; knows nothing of SQL, HTTP,
  the A2A SDK, or ACP transport.
- Storage adapters implement a single `TaskStore` (`adapter-store-contract`).
- Protocol mappers (`protocol-a2a-mapper`, `protocol-acp-mapper`) — semantic
  boundaries between wire formats and Core.
- Drivers (`driver-stdio`, `driver-http-sse`) implement `AgentDriver`.
- Only `adapterd` wires together config, concrete storage, drivers, and protocols.

## Dependency graph

```text
adapter-model
      ↑
adapter-store-contract ← adapter-core
      ↑                    ↑
   storage-*        protocol-* / driver-*
                           ↑
                        adapterd
```

## Full documents

Detailed architecture and specs live in `docs/design/`:

- `rust-agent-adapter-architecture.md` (Runtime: architecture)
- `universal-agent-adapter-module-specifications.md` (Per-crate specs)
- `universal-agent-adapter-production-nfr.md` (Production NFRs)
- `agent-adapter-multi-agent-section.md` (Multi-agent section)
- `a2a-sdk-pinned-dependencies.toml` (A2A SDK pins)

## What is implemented

The workspace builds, all crates compile, `cargo test --workspace` is green.
Implemented: A2A HTTP server (`protocol-a2a-server`, wired into `adapterd`,
including `/healthz`/`/readyz`), ACP stdio runtime (`protocol-acp-runtime`,
lib; running it as a separate process is deferred, see `protocol-compatibility.md`),
Postgres migrations (`migration_guard` in `postgres-task-store-adapter`),
MCP driver (including hot-update of skills on `tools/list_changed`).
Not implemented: `tests/integration` (empty directories, README only),
`tests/contract`/`tests/fixtures` — stubs. Statuses are in
[`operations.md`](../guides/operations.md) and [`protocol-compatibility.md`](protocol-compatibility.md).

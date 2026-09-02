# Contributing Guide — agent-connector

> **Language:** English · [Русская версия](./contributing-ru.md) · [Українська версія](./contributing-uk.md)

Guide for developers making changes to agent-connector:
workflow, structure, quality requirements, and how to contribute changes.

## 1. Quick start

```bash
git clone https://github.com/GG-QandV/agent-connector.git
cd agent-connector
./scripts/check.sh      # fmt + clippy + test (all at once)
```

All quality-gate commands:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`cargo clippy` and `cargo test` must pass **before** pushing to `main` (see §8). CI
(when a workflow exists) does the same thing.

## 2. Workspace structure

```
crates/
├── adapter-model/            # DTOs, identifiers, schemas (no runtime)
├── adapter-store-contract/   # TaskStore trait + retention policy
├── adapter-core/             # task lifecycle, registry, policy
├── protocol-a2a-mapper/      # A2A <-> Core semantic mapper
├── protocol-a2a-server/      # A2A HTTP router + health/readiness
├── protocol-acp-mapper/      # ACP <-> Core mapper
├── protocol-acp-runtime/     # ACP stdio runtime
├── driver-stdio/             # UAIC/1 NDJSON subprocess driver
├── driver-http-sse/          # UAIC/1 HTTP+SSE driver
├── driver-mcp/               # MCP client driver (rmcp 0.8.5)
├── memory-task-store/        # in-memory TaskStore (tests/demo)
├── sqlite-task-store-adapter/
├── postgres-task-store-adapter/
├── adapterd/                 # composition root / daemon binary (+ config, re-exported)
└── adapterctl/               # installer / service manager CLI
```

Dependency boundaries: `adapter-core` depends on `adapter-model` and
`adapter-store-contract`; drivers depend on `adapter-core` (the `AgentDriver` trait);
`adapterd` is the composition root that wires everything together. Do not create cycles.

## 3. Architectural decisions — ADR first

Large/contentious decisions are documented in `docs/design/adr-*.md` **before**
implementation: context, decision, rejected alternatives. Examples:
- `adr-0001-mcp-dynamic-capabilities.md` — hot-update, prompts/resources, input_required
- `adr-0002-mcp-server-exposure.md` — MCP server side

Rule: if a decision changes a crate's public contract or adds a new major
capability — write a short ADR first, then code.

## 4. Security (mandatory before every push)

- **Secrets via env only.** A secret value is never placed in config —
  only the env variable name. Check the diff: make sure no
  `password:`/`token:` with a value appeared in `adapter.yaml`/docs/tests.
- **Commit only the files you need.** Never `git add -A` in `ACP-A2A_gateway`;
  here too — stage only what belongs to the change
  (see "Commits").
- **MCP allowlist.** Do not make `allowed_tools` optional in remote mode —
  this is a `Config::validate()` requirement.
- **Docker ownership label.** Any mutating operation on installer resources
  checks the `io.agent-connector.managed=true` label before touching
  someone else's containers/volumes.

## 5. GitNexus — code through the graph, not through grep

The project is indexed by GitNexus. Before editing any symbol:

1. `impact(target, direction="upstream", repo="agent-connector")` — blast radius.
   If risk is HIGH/CRITICAL — warn the owner first, do not edit blindly.
2. `context(name)` — callers/callees for a specific symbol.
3. Before push — `detect_changes(repo="agent-connector")`: make sure that
   only the expected symbols/flows are affected.

After push, reindex: `node .gitnexus/run.cjs analyze` (from the repo root).
The counters in `AGENTS.md`/`CLAUDE.md` are updated automatically — commit them
as a separate small commit.

> If `.gitnexus/run.cjs` is missing — `npx gitnexus analyze`. If the FTS index is corrupted
> ("FTS index is inconsistent") — `node .gitnexus/run.cjs analyze --repair-fts`.

## 6. Tests

### Unit/integration inside crates
- Tests are written next to the code (`#[cfg(test)] mod tests`) or in the crate's `tests/` directory.
- Race conditions — `#[tokio::test(flavor = "multi_thread")]`, controlled
  delays/`Barrier`, real types instead of mocks where possible
  (examples: `driver-mcp/tests/cancel_race.rs`, `adapter-core/tests/idempotency_race.rs`).

### Docker-dependent tests
Marked `#[ignore]` and require a real Docker daemon:

```bash
cargo test -p adapterctl -- --ignored
```

These tests must NOT fail in a regular `cargo test --workspace` — only under
the `--ignored` flag.

### What must be run before pushing to main
```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

These three commands are the only mandatory gate before any push to `main`
(see §8). There is no separate PR-gate — these commands replace it.

## 7. Commits

- **Minimal and meaningful.** One commit = one logical change.
- Message format:
  - `feat(scope): ...` — new feature
  - `fix(scope): ...` — fix
  - `docs(...): ...` — documentation
  - `test(...): ...` — tests
  - `chore(...): ...` — housekeeping (index, versions)
  scope: `adapterd`, `adapter-core`, `driver-mcp`, `adapterctl`, `gitnexus`, etc.
- Stage only the files you need — no `Cargo.lock` artifacts without
  a reason, no stray files.
- Secrets in the diff = blocker.

## 8. Workflow and branches

**Repository owner decision (2026-08-22):** the only active contributor is the
repository owner. A mandatory Pull Request for every change adds only extra
steps without a real review by a second person, so the mandatory PR-gate
has been removed.

### Current workflow

- **Direct push to `main` is allowed** for the repository owner.
  Mandatory condition: before push, pass the three commands from §6
  (`fmt --check`, `clippy -D warnings`, `test --workspace`) — they replace review.
- Feature branches (`feat/...`, `fix/...`) remain an acceptable tool for
  long-running/experimental work (e.g., multi-step P0/P1 protocol
  integrations), but are not a mandatory step. You may push
  directly to `main` when an intermediate branch is not needed.
- Merging/PR-ing large feature branches into `main` is at the owner's
  discretion, without a formal second-person review requirement.
- Completed feature branches are deleted once their content has landed
  in `main` (either via push or via merge).

### Immutable rules

- `main` must stay green: the commands from §6 are mandatory before every push,
  no exceptions.
- Secrets in the diff remain a blocker regardless of where the push goes.
- Architectural decisions (§3) are still recorded in an ADR before code —
  the simplified git process does not cancel the requirement to document major
  decisions in writing.
- `docs/specs/anp-security-trust-policy.md` and other binding documents remain
  mandatory: the simplified git flow does not allow bypassing recorded
  security/trust decisions without a new ADR.

## 9. Releases / versions

- The version is single in `Cargo.toml` (`[workspace.package] version`), inherited
  by all crates. Changing the version = a bump across the whole workspace + `Cargo.lock`.
- The README contains `**Version: X.Y.Z**` — keep it in sync on a bump.
- The release process (tags) — by agreement with the owner.

## 10. Do's and don'ts

| ✅ Do | ❌ Don't |
|---|---|
| `impact()` before editing a symbol | edit a symbol with HIGH/CRITICAL risk without warning |
| `detect_changes()` before push | commit blindly, `git add -A` |
| ADR for major decisions | silently change a crate's public contract |
| stage only what is needed | drag secrets/stray files into a commit |
| `--ignored` tests only with Docker | fail workspace tests because of Docker |
| reindex GitNexus after changes | leave the counters in AGENTS.md stale |
| run fmt/clippy/test before push to main | push without the checks from §6 |

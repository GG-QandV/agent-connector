# Operations

> **Language:** English · [Русская версия](./operations-ru.md) · [Українська версія](./operations-uk.md)

Operating `adapterd` in the local and remote profile.

## Starting the SQLite profile

```bash
cp config/adapter.example.yaml adapter.yaml   # storage.type: sqlite
./scripts/check.sh
cargo run -p adapterd -- adapter.yaml
```

- The SQLite database is created automatically according to `storage.path` (default
  `./data/adapter.db`); the parent directory is created at startup.
- WAL + `synchronous=NORMAL` + a process-local write mutex — enabled by default.
- Startup check: `adapterd started` in the logs, `adapter.db` appears in `./data/`.

## Starting the PostgreSQL profile

```bash
# 1) bring up Postgres (optional)
docker compose -f deploy/docker-compose.postgres.yaml up -d

# 2) config
storage:
  type: postgres
  dsn_env: ADAPTER_PG_DSN
  schema: agent_adapter

# 3) set the DSN in the environment and start
export ADAPTER_PG_DSN='postgres://adapter:pass@127.0.0.1:5432/adapter'
cargo run -p adapterd -- adapter.yaml
```

- adapterd does **not manage** Postgres: it only connects. The
  `agent_adapter` schema is created at startup (if it does not exist), tables — `IF NOT EXISTS`.
- Each instance uses a dedicated schema; `public` is forbidden by default.

## Environment variables

| Variable | Purpose |
|---|---|
| `ADAPTER_PG_DSN` | DSN for Postgres (`storage.type: postgres`, `dsn_env`) |
| `<token_env>` | Bearer token for `driver: http-sse` (the agent's `token_env` field) |
| `RUST_LOG` | log level (tracing), e.g. `RUST_LOG=info` |

Secrets — via env or a local `.env` only (covered by `.gitignore`). Never
commit them.

## Migrations

- SQLite: applied automatically on `SqliteTaskStore::open` (idempotent,
  `CREATE TABLE IF NOT EXISTS`).
- Postgres: applied automatically in `PostgresTaskStore::connect` inside
  the guarded `migration_guard` section. There is no dedicated migrations
  CLI yet — it is planned.

## Health / readiness

Implemented in `protocol-a2a-server` (`health_router`: `/healthz` — process alive,
`/readyz` — storage/registry) and wired into `adapterd` via `build_router`.
Additionally, locally:

- process alive: `systemctl status adapterd` (if systemd) or `pgrep adapterd`;
- retention-cleanup is running: `retention cleanup complete` lines in the logs.

## Logging

- tracing to stdout; configured via `RUST_LOG`.
- Do not log secrets, prompts, or artifact contents.

## Backup / restore

- **SQLite**: stop the daemon, copy `adapter.db*` (`-wal`, `-shm`),
  restore with the same set of files.
- **Postgres**: standard `pg_dump`/`pg_restore` for the `agent_adapter` schema.

## Graceful shutdown

`adapterd` waits for SIGINT (Ctrl+C) / SIGTERM, stops retention-cleanup
and finishes the daemon. A `TaskSupervisor` is planned: stop accepting
tasks → readiness false → wait for/cancel active tasks within `shutdown_grace_seconds` →
close protocol streams. The `runtime.shutdown_grace_seconds` field is already
in the config.

## Bearer token parsing edge cases (resolve_caller)

Open code-review todos for `resolve_caller()` in
`crates/protocol-a2a-server/src/executor.rs`. The architecture is confirmed
(`ServiceParams` → `ExecutorContext.service_params`, see
`docs/design/auth-architecture.md`); deliberate edge-case decisions remain:

1. **Multiple `Authorization` headers.** `extract_service_params`
   keeps a `Vec<String>` "in insertion order" — if a client sends two
   `Authorization` headers, `resolve_caller()` currently silently takes `.first()`.
   The decision must be deliberate: take the first / reject as invalid /
   take the last.
2. **Exact `"Bearer "` prefix.** `strip_prefix("Bearer ")` is case-sensitive with
   exactly one space. The HTTP spec is case-sensitive for the scheme name, but
   decide explicitly whether to allow lowercase `"bearer"`.
3. **Empty token after `"Bearer "`.** `"Bearer "` (a space without a token) is
   a format-valid header; currently `strip_prefix` yields `Some("")` →
   `resolve("")` → `None` → 401, but an explicit check should be added for clarity.

## Incident checklist

1. Service does not start → check `RUST_LOG=debug`, YAML validity,
   existence of the `storage.path` directory.
2. `resource exhausted` → `runtime.max_concurrent_tasks` / per-agent limits.
3. Postgres `Unavailable` → DSN, network, schema, permissions.
4. SQLite `Corrupt` → corrupted data/time; check `*.db-wal` and the
   filesystem; restore from a backup.
5. Disk leak → retention TTL (7 days by default) and cleanup batch.

# Instructions for a local agent: ACP-A2A adapter structure

> **Language:** English · [Русская версия](./LOCAL_AGENT_REPO_SETUP-ru.md) · [Українська версія](./LOCAL_AGENT_REPO_SETUP-uk.md)

## Purpose

Deploy the gateway in an existing repository, keeping `adapter/` a standalone Rust workspace. For now, **do not extract** it into a separate Git repository: the boundary is already expressed by the folder and the Cargo workspace, and extraction makes sense once independent releases, CI, and ownership appear.

## Source folder

```text
$HOME/projects/AGENTS/ACP-A2A_gateway/adapter/
```

Work only inside this directory. Do not modify the parent repository without a separate task.

## Required structure

```text
adapter/
├── Cargo.toml                    # workspace root; only members/dependency versions
├── Cargo.lock
├── rust-toolchain.toml
├── README.md
├── docs/
│   ├── architecture.md
│   ├── operations.md
│   └── protocol-compatibility.md
├── config/
│   └── adapter.example.yaml
├── crates/
│   ├── adapter-model/
│   ├── adapter-store-contract/
│   ├── adapter-core/
│   ├── protocol-a2a-mapper/
│   ├── protocol-acp-mapper/
│   ├── driver-stdio/
│   ├── driver-http-sse/
│   ├── memory-task-store/
│   ├── sqlite-task-store-adapter/
│   ├── postgres-task-store-adapter/
│   └── adapterd/
│       ├── src/
│       │   ├── main.rs
│       │   └── config.rs
│       └── migrations/
├── tests/
│   ├── contract/
│   ├── integration/
│   └── fixtures/
├── scripts/
│   ├── check.sh
│   └── run-local.sh
└── deploy/
    ├── docker-compose.postgres.yaml
    └── systemd/adapterd.service
```

## Dependency rules

- `adapter-model` depends on nothing except basic serialization/ID libraries.
- `adapter-store-contract` depends on `adapter-model`.
- `adapter-core` depends only on `adapter-model` and `adapter-store-contract`; it knows nothing of SQL, Docker, Axum, the A2A SDK, or ACP transports.
- Each storage adapter depends on `adapter-store-contract` and its own DB driver.
- Protocol mappers depend on `adapter-core` and the corresponding protocol SDK, but not on concrete storage adapters.
- `driver-*` implement the driver trait from `adapter-core`.
- Only `adapterd` wires together config, concrete storage, drivers, protocol servers, and background cleanup.
- Circular dependencies and importing concrete storage/drivers into `adapter-core` are forbidden.

## Initialization

1. Check that a stable Rust toolchain is installed (`rustup show active-toolchain`).
2. In `adapter/`, create a Cargo workspace with `resolver = "2"` and list the crates above in `members`.
3. Pin common dependency versions via `[workspace.dependencies]`.
4. Add local path dependencies between crates; do not publish internal crates to crates.io.
5. Create a `.gitignore` covering at least `/target`, `/data`, `.env`, `*.db`, `*.db-wal`, `*.db-shm`.
6. Put the sample configuration in `config/adapter.example.yaml`; keep secrets only in environment variables or a local `.env`, never commit them.
7. Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.

## Git mode

- If `ACP-A2A_gateway` is already a Git repository, keep `adapter/` as an ordinary subfolder and commit changes to the parent repo.
- Do not create a Git submodule and do not run `git init` inside `adapter/` without a decision from the project owner.
- Once the adapter has its own releases, separate CI/CD, external users, and an independent owner, move the folder into a new repo while preserving history via `git filter-repo --path adapter/ --path-rename adapter/:`.

## Definition of done

The local agent must leave a workspace in which `cargo test --workspace` passes, `adapterd` starts with `config/adapter.example.yaml`, and the SQLite data directory is created locally without Docker. Docker Compose is intended only for the optional Postgres profile.

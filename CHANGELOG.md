## [Unreleased]

### Added
- `BearerTokenPolicy::from_values()` — build the policy from already-resolved token
  values, so tests no longer need the process environment; `from_env()` (the production
  path) keeps its exact error semantics. `BearerTokenPolicy` gained a redacting `Debug`
  so a `unwrap()`/log can never print live bearer tokens.

### Fixed
- Tests: `adapterd` env-file tests mutated the process-global `ADAPTERD_ENV_FILE` while
  `cargo test` runs them on parallel threads, so one test's `set_var` could land between
  another's `remove_var` and its `load_env_files` read — intermittently failing CI on
  ubuntu with `called Result::unwrap() on an Err value: NotPresent`
  (`config_sibling_env_loaded_for_manual_run`). Those six tests now share a mutex.
  Test-only change: shipped binaries are unaffected, no release required.
- Tests: `protocol-a2a-server` auth test stopped writing `ADAPTER_TEST_TOKEN` into the
  process env (it never removed it, and a second such test would have raced and could
  have produced a *passing* "no token -> 401" assertion against another test's token).
  It now injects the value via `from_values()`.

## [1.0.2]

### Fixed (patch release)
- macOS: the generated launchd plist hardcoded `UserName = _adapterd` while the installer
  created (and chowned files to) the `--user` account, so launchd was pointed at an account
  that does not exist. The plist now carries `ctx.user`, with a regression test.
- Windows: the managed-Docker connector inlined its own `npipe:////./pipe/docker_engine`
  literal instead of `docker_endpoint()`, so the single source of truth (and the test that
  guards "npipe only, never TCP") was dead code. Now both share one definition.
- CI: `clippy -D warnings` on Windows/macOS no longer trips on `ServiceContext.user` /
  `working_directory`; they are gated with `cfg_attr(target_os = "windows", allow(dead_code))`
  instead of a blanket `allow(dead_code)`, so a future Linux/macOS regression still warns.

## [1.0.1]

First generally-available release: versioned binaries are published for Linux, Windows
and macOS (Apple Silicon, Intel, universal) on every tag, so the project moves out of the
0.x line.

### Added
- Release workflow producing `adapterd` and `adapterctl` for four targets
  (linux-x86_64, windows-x86_64, darwin-arm64, darwin-x86_64) plus a universal macOS
  binary, each with a `.sha256` sidecar, attached to the GitHub Release.
- CI workflow: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
  and `cargo test --workspace` on ubuntu, windows and macOS runners.
- `README.md` rewritten from the actual tree (install options, crate map, driver matrix,
  `adapterctl` surface, endpoints), `CHANGELOG.md`, documentation index `docs/README.md`.

### Changed
- Documentation layout: `docs/` split into `guides/`, `architecture/`, `specs/`,
  `strategy/`, `dev/` (plus existing `adr/`, `schemas/`); all cross-links re-pointed.
- Documentation is English-primary: the English file carries the plain name, translations
  use the `-ru` / `-uk` suffix, each with a switcher line.
- Code comments are English across the workspace (~960 lines in 52 files); runtime string
  literals (protocol frames, log and assertion messages) were intentionally left as-is.
- `TECH_DEBT.md` moved from the repository root into `docs/dev/`.

### Removed
- Working material left the repository and is git-ignored: `docs/design/`,
  `docs/marketing/`, `docs/anp-p0-agent-report.md`. Deployment host details (IP, domain,
  systemd unit name, local paths) were replaced with placeholders and scrubbed from history.

## [0.7.2]

### Added
- `driver-mcp`: MCP client driver on `rmcp` 0.8.5 — stdio and HTTP transports,
  tool discovery, invoke, progress and cancel through `CancellationToken`,
  input-schema validation, protocol-version check, and hot skill update on
  `tools/list_changed` (ADR-ANP/0001 R1).
- `adapterctl`: installer and service manager for Linux (systemd), macOS
  (launchd) and Windows (`sc.exe`) — `install`, `uninstall`, `start`, `stop`,
  `restart`, `upgrade-postgres`, with managed-Docker Postgres behind
  `--confirm-docker`.
- ANP layer: `anp-transport`, `driver-anp-client`, `protocol-anp-profile`,
  `anp-test-peer` (outbound P0 through Phase 5 sign-off, PR #4).
- A2A/ACP client drivers with SDK/Spec dialect probing (`driver-a2a-client`,
  `driver-acp-client`).
- `CHANGELOG.md`, release workflow building Linux/Windows/macOS binaries per tag.

### Changed
- Workspace layout: flat prototype files became crates (`adapter-core`,
  `adapter-model`, `adapter-store-contract`, `protocol-a2a-*`, `protocol-acp-*`).
- A2A SDK pinned to commit `02ee560` of `a2aproject/a2a-rs` (see
  `[workspace.dependencies.a2a*]` in the root `Cargo.toml`).
- Documentation is English-primary; translations live next to the original under
  the `-ru` / `-uk` suffix.

### Removed
- Working material is no longer tracked and is covered by `.gitignore`:
  `docs/design/` (specs, review comments, handoffs) and `docs/marketing/`.

### Known limitations
- MCP driver does not support multi-turn `input_required` (`provide_input`
  returns an error); prompts/resources are not mapped.
- ACP runtime ships as a library; the standalone launch path is deferred.

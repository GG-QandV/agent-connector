# Changelog

All notable changes to **agent-connector** are documented in this file.

The project version is declared once in the root `Cargo.toml` under
`[workspace.package] version`; every crate inherits it via `version.workspace = true`.
A release means: bump that single line, add an entry here, tag `vX.Y.Z`. The
`.github/workflows/release.yml` builds the binaries and attaches them to the
GitHub Release. Versions follow [Semantic Versioning](https://semver.org/).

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

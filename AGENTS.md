# agent-connector — instructions for agents working in this repo

## What this project is

Universal Agent Adapter Runtime: one A2A task lifecycle over stdio / HTTP+SSE / MCP / ACP /
ANP agents. Workspace of 21 Rust crates, version lives once in `[workspace.package]` in the
root `Cargo.toml`. Two shipped binaries: `adapterd` (daemon) and `adapterctl` (installer).

## Always

- Read [`docs/README.md`](docs/README.md) (index) and
  [`docs/skills/adapter-client/SKILL.md`](docs/skills/adapter-client/SKILL.md) (runbook) before
  changing behaviour or docs.
- Before editing any symbol, get its blast radius from the GitNexus MCP (`impact`,
  `repo: "agent-connector"`) and report HIGH/CRITICAL to the human before proceeding.
- Before committing: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`. CI runs the same three on ubuntu, windows and macOS — a warning on
  any of them is a failure.
- Comments in code are English. String literals that are runtime behaviour (protocol frames,
  log and assertion messages) are not translated as a side effect of a comment pass.
- Tests that read or write `std::env` must take the crate's `env_guard()`; the process
  environment is shared by every test thread, so an unsynchronised `set_var` is a race, not a
  flake.
- Docs follow the language scheme: the English file has the plain name, `-ru` and `-uk` are its
  copies; a new user-facing doc needs all three.

## Never

- Do not add generated/vendored blocks or tool scratch files to tracked paths.
- `git add -A` is not allowed here — stage the files you changed by name.
- Do not commit secrets: bearer tokens and DSNs are referenced by *env variable name* in
  `config/*.yaml`, their values live in `.env` (git-ignored).
- Do not push without an explicit human instruction; a commit is not a push.

## Release

1. Bump `version` in the root `Cargo.toml` only.
2. Add a `## [x.y.z]` section to `CHANGELOG.md`.
3. `git tag -a vX.Y.Z` and push the tag: `.github/workflows/release.yml` builds `adapterd` and
   `adapterctl` for four targets and attaches them, with `.sha256`, to the GitHub Release.
4. Put the release notes (three install options + checksum table) into the release body.

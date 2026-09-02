# TECH_DEBT

> **Language:** English · [Русская версия](./TECH_DEBT-ru.md)

## Open

### 2026-08-17: hand-written SDK-wire parser instead of a typed a2a::Task (item 2, spec §2.4.3)
- **What**: `crates/driver-a2a-client/src/wire/sdk.rs::parse_task` parses the response by hand via `serde_json::Value`, although the SDK provides typed `a2a::Task`/`TaskState`/`Part` (`a2a/src/types.rs`).
- **Why a deliberate trade-off (not unfinished work)**: the `a2a` crate (workspace dep, pinned `02ee560`) is **v0.3.0, pre-1.0**, with no `#[non_exhaustive]` on any type and only 3 commits in `types.rs`. The SDK may add an enum variant or a mandatory field without warning (e.g. `Task.context_id` has no `#[serde(default)]`) — a typed parser would then break entirely, a hand-written one would not.
- **Impact**: low (working code, covered by tests); the risk is divergence from the wire format in future SDK versions.
- **Closing trigger**: a new SDK version → switch to `a2a::Task` in `sdk.rs` (check `context_id` and `#[non_exhaustive]` in the new versions).

### 2026-08-17: detect_from_agent_card is non-functional (item 3, spec §3.2 item 4 / DoD §3.5)
- **What**: `crates/driver-a2a-client/src/dialect_probe.rs::detect_from_agent_card` always returns `None`. The channel was cancelled by the owner (decision of 2026-08-17): mapping `protocolVersion` → wire dialect is semantically wrong (protocol version ≠ wire-implementation choice). The key dialect determinant is the probe (`probe_wire_format`), and it is correct. The `card → probe` order in `resolve_auto_wire()` is kept as an extension point.
- **Why**: the AgentCard spec contains no field that reliably distinguishes the wire implementation.
- **Impact**: none (the card does not participate in resolution; the probe decides everything correctly).
- **Closing trigger**: a new AgentCard spec version with a field that distinguishes the wire implementation → implement detection in `detect_from_agent_card`, the order in `resolve_auto_wire()` is already ready.

## Resolved

### 2026-08-17: live E2E spec/auto through the gateway → hermes (spec §2.6 item 4)
- **Resolved**: `crates/driver-a2a-client/tests/e2e_live.rs` (ignored by default): spec-wire invoke → Completed ("E2E_OK"), auto-wire probe against the real gateway → Completed ("E2E_AUTO"), smoke with a bounded timeout. Verified live: 3 passed. Run: `cargo test -p driver-a2a-client --test e2e_live -- --ignored --nocapture`.
- **SDK branch resolved** (commit `9d057a5`): driver (sdk) → adapterd (SDK server) → A2aClient agent (spec) → gateway → hermes, Completed "SDK_OK". Along the way, the sdk-wire parser was fixed (concatenation of all status.message.parts, regression test). 4/4 live passed.
- **E2E infrastructure** (not in the repo): gateway `/tmp/gateway-e2e/config.yaml` (hermes-main = `hermes acp`, token `t-e2e-001`, port 8348), adapterd `/tmp/adapter-e2e-sdk.yaml` (agent a2a-client spec to the gateway, port 8349, `E2E_GW_TOKEN=t-e2e-001`).

### 2026-08-17: DriverEvent error codes did not match spec §2.5
- **Resolved**: `a2a_task_failed` → `a2a_remote_error` (task Failed/Rejected); `a2a_call_failed` was split via `send_error_to_a2a_code` into `a2a_no_task` (no result/task) and `a2a_remote_error` (everything else). 4 tests pin the mapping. Commit `9166c52`.

### 2026-08-17: dialect recognition defects D1–D4
- **Resolved** (commit `9ba5bb9`): D1 — the probe recognizes `-32601` (standard JSON-RPC) and normalized "method not found" text (three wording variants); D2 — an honest `None` for AgentCard (see the open item above); D3 — one-shot retry on MethodNotFound during a real call (full invalidation of the OnceCell cache — TODO); D4 — an integration test for recovery.

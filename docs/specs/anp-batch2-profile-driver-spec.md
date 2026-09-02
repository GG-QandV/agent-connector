# Batch 2: Profile-Aware Driver + Independent Peer + E2E — Senior/Agent Spec
> **Language:** English
**Status:** ready for implementation, blocked on Batch 1 acceptance.
**Branch:** `feat/anp-p0-foundation` (current HEAD `e15b0b1`).
**Depends on:** `crates/anp-transport` with `RealAnpTransport` (real signing confirmed by report, verify directly before starting — see §0), `crates/protocol-anp-profile`, `crates/driver-anp-client` foundation (state machine, `NegotiatedProfile`/TTL), `docs/schemas/anp-task-v1.schema.json`, `docs/specs/anp-security-trust-policy.md`.

## 0. Mandatory pre-check before starting Batch 2

Do not assume Batch 1 is complete from a chat report. Before writing any Batch 2 code, read directly from the repo on `feat/anp-p0-foundation`:

```text
1. crates/anp-transport/src/real.rs — confirm signed_request() calls
   generate_http_signature_headers (or equivalent) and attaches real
   Signature/Signature-Input/Content-Digest headers, not a placeholder.
2. crates/anp-transport/src/real.rs:135 (or wherever the reported TODO
   lives) — confirm it is scoped to "full DID resolution when SDK
   integration matures" and NOT to signing itself.
3. crates/driver-anp-client/src/lib.rs and state.rs — confirm current
   AgentDriver wiring and where FakeAnpTransport is currently injected.
4. crates/protocol-anp-profile/src/mapper.rs — confirm exact CoreCommand/
   CoreEvent mapping signatures already implemented, to avoid duplicating
   or diverging from them in the driver.
```

If any of these do not match the report, stop and re-scope before continuing — do not build Batch 2 on top of an unverified Batch 1.

## 1. Goal

Wire `RealAnpTransport` into `driver-anp-client` so that, when a peer negotiates `agent-connector.anp-task.v1`, the driver exposes a **real, fully functional `AgentDriver`** — not just the state-machine skeleton and mock-transport tests already built. Prove this against an **independent** profile-capable peer (not the same code path as `FakeAnpTransport`), with full E2E coverage of the task lifecycle and stream reconnect.

## 2. Scope

### In scope

1. Replace `FakeAnpTransport` with `RealAnpTransport` in the driver's production construction path (config-driven), keeping `FakeAnpTransport` only for existing unit tests.
2. Implement full `AgentDriver` methods (`invoke`, `cancel`, `provide_input`, `health`, `capabilities`) backed by the negotiated `agent-connector.anp-task.v1` profile, using `protocol-anp-profile`'s existing mapper — do not re-implement mapping logic in the driver.
3. Implement the driver-side event stream loop consuming `task.progress` / `task.artifact` / `task.input_required` / `task.completed` / `task.failed` / `task.cancelled` from the transport and feeding them into `AdapterCore` via the existing `DriverEvent` → `CoreEvent` path.
4. Implement reconnect behavior per `docs/specs/anp-p0-integration-spec.md` §9: on disconnect after `Accepted`, attempt reconnect using the peer's `task.events(after_seq)` if the negotiated profile declares `resume: true`; otherwise surface `stream_unavailable` (retryable) without inventing false resume guarantees.
5. Build one independent, profile-capable local test peer (see §4) — not a copy of the driver's own code, so the test actually exercises wire-level interoperability.
6. Full E2E test suite (see §5) against that independent peer.

### Out of scope (do not touch)

- `AdapterCore`, `ReliableTaskStream`, A2A, ACP — no changes.
- Direct E2EE / MLS — still deferred per security policy §4.
- Public inbound ANP server for `agent-connector` itself.
- ANDA/ANS/ANIP work.
- Multi-peer routing, `AgentDescriptor` capability advertisement beyond what already exists for A2A/HTTP drivers.

## 3. Driver wiring requirements

```text
AdapterCore
  → AgentDriver (driver-anp-client)
      → NegotiatedProfile check: is it "agent-connector.anp-task.v1"?
          yes → full task operations via protocol-anp-profile mapper
          no  → MessagingOnly (existing behavior, unchanged)
      → RealAnpTransport (production) | FakeAnpTransport (tests only)
```

Rules:

- `invoke()` must reuse `InvokeRequest.idempotency_key` as the profile's `operation_id` — do not generate a new one per attempt. A retried `invoke()` with the same `idempotency_key` after a transport failure before `task.accepted` must be safe to resend (per upstream `direct.send` delivery idempotency and the profile's `operation_id` semantics already documented in `docs/anp-driver-tz-revised.md` §10).
- `cancel()` and `provide_input()` must return `CoreError::InvalidRequest` (or the existing `UnsupportedCapability` error the agent already introduced) if the negotiated profile's capabilities do not declare them — do not silently no-op.
- The driver must never claim `resume: true` capability unless the actual negotiated `NegotiatedProfile.capabilities` says so for this specific peer connection, not as a hardcoded assumption.
- `remote_task_id` from the profile stays correlation-only metadata (already established in ADR-ANP-001) — the `TaskId` used with `AdapterCore` is always the local one generated/passed by `AdapterCore::invoke`.
- `request_id` for `task.input_required` must be taken verbatim from the profile message's `payload.request_id` (per schema) and never regenerated by the driver on replay/reconnect — this was already flagged as a defect class in earlier A2A/ACP mapper review; do not repeat it here.

## 4. Independent profile-capable peer (required, not optional)

Build this as a **separate, minimal Rust binary or test harness** under e.g. `crates/anp-transport/tests/fixtures/profile_peer/` (or a new small dev-only crate `xtask-anp-peer` if that's cleaner given the existing workspace layout) that:

1. Serves its own DID document (reuse `anp_sdk::authentication::did_wba::create_did_wba_document` for key generation, independent of the driver's identity).
2. Verifies incoming HTTP Message Signatures on every request (using `anp_sdk` verification primitives directly — this is the "independent" part: it must not call into `crates/anp-transport`'s own signing/verification code, only the shared upstream `anp` crate).
3. Answers `anp.get_capabilities` declaring support for `agent-connector.anp-task.v1`.
4. Answers `anp.negotiate` selecting `agent-connector.anp-task.v1` with a `valid_until` a few minutes in the future.
5. Implements a minimal in-memory task store keyed by `operation_id`:
   - `task.invoke` → creates a task, assigns a `remote_task_id`, stores durable `task.accepted`/`task.progress`/`task.completed` events with monotonic `seq`.
   - `task.get_status` → returns current state without side effects.
   - `task.cancel` → idempotent, emits `task.cancelled` once.
   - `task.provide_input` → only if a prior `task.input_required` was emitted for that task.
   - `task.events(after_seq)` → returns durable events with `seq > after_seq`.
6. Deliberately supports the negative/edge cases needed for §5 tests below (duplicate `operation_id`, sequence gap simulation, disconnect mid-stream, terminal-then-nothing-more).

This peer is a **test fixture**, not a product deliverable — keep it small, do not add production hardening beyond what the tests need, and do not wire it into `adapterd`/`adapterctl`.

## 5. E2E test matrix (all against the independent peer, all must pass)

| Test | Expected behavior |
|---|---|
| Full invoke → accepted → progress(N) → completed | Driver surfaces `DriverEvent::Accepted`, `Progress`, `Completed` in order via `AdapterCore` |
| Cancel before completion | `task.cancel` sent once, `Cancelled` observed, idempotent on retry |
| `provide_input` after `task.input_required` | Correct `request_id` round-trips unchanged |
| Duplicate `invoke()` with same `idempotency_key` before first `task.accepted` | No duplicate remote task created; same result returned |
| Transport disconnect after `Accepted`, profile declares `resume: true` | Driver reconnects using `task.events(after_seq)`, no duplicate/missed events downstream |
| Transport disconnect after `Accepted`, profile declares `resume: false` | Driver surfaces `stream_unavailable` (retryable), does not claim false resume |
| Peer returns a sequence gap (simulate dropped event) | Driver/`ReliableTaskStream` catch-up path exercised, no event loss, no duplicate delivery to `AdapterCore` |
| Terminal event (`completed`/`failed`/`cancelled`) received | No further reconnect attempted; stream closes cleanly |
| Identity mismatch (peer DID does not match configured `peer_did`) | Connection rejected with `anp_identity_untrusted`, no task operations attempted |
| `NegotiatedProfile` expired (`valid_until` in the past) | Driver blocks task ops with `NegotiationExpired` and renegotiates before retrying, per existing TTL logic |
| Peer capabilities lack `cancellation`/`provide_input` | Driver returns the existing unsupported-capability error instead of attempting the call |

Mark all of these `#[ignore]` if they require starting the fixture peer as a separate process; otherwise, if the fixture runs in-process (e.g. as a `tokio::spawn`'d local server), they can run in the normal suite. Follow whichever pattern the agent already used for the Batch 1 local signed-peer fixture for consistency.

## 6. Observability

Reuse the fields already defined in `docs/specs/anp-security-trust-policy.md` §5 and `docs/specs/anp-p0-integration-spec.md` §11 — do not add new telemetry fields without checking against the redaction rules there first. In particular, verify no test accidentally logs the fixture peer's private key or raw signature headers (the security policy's redaction rules apply to test code too, not just production).

## 7. Checks before this PR is considered done

```bash
cargo fmt --all --check
cargo check --workspace
cargo check --workspace --features anp
cargo test --workspace
cargo test --workspace --features anp -- --ignored   # with fixture peer running/spawned
cargo clippy --workspace --all-targets -- -D warnings
```

## 8. Definition of done

- [ ] §0 pre-check performed and documented in the PR/commit message (what was actually read, not assumed).
- [ ] `RealAnpTransport` wired into `driver-anp-client` production path; `FakeAnpTransport` retained only for unit tests.
- [ ] Full `AgentDriver` (`invoke`/`cancel`/`provide_input`/`health`/`capabilities`) implemented for the negotiated `agent-connector.anp-task.v1` profile, using the existing `protocol-anp-profile` mapper.
- [ ] `operation_id` reuse and retry-safety implemented exactly as in §3.
- [ ] `request_id` stability for `task.input_required` verified by a test (not just implemented).
- [ ] Reconnect logic distinguishes `resume: true` vs `resume: false` per negotiated capability, with no false guarantees.
- [ ] Independent profile-capable peer fixture built per §4, using upstream `anp_sdk` primitives directly (not reusing `crates/anp-transport`'s own code for its verification side).
- [ ] Every test in the §5 matrix exists and passes.
- [ ] All §7 commands green.
- [ ] No changes to `AdapterCore`, `ReliableTaskStream`, A2A, ACP, or out-of-scope items from §2.

## 9. What happens after Batch 2

Only after this is architect-reviewed and DoD is confirmed by direct file inspection (not report alone) does P0 move to: experimental config exposure in `adapterd`/`config/adapter.example.yaml` (`driver: anp`), `docs/specs/anp-integration.md` user-facing docs, and dashboards/alerts per `docs/specs/anp-p0-integration-spec.md` §12 Phase 5. None of that is part of Batch 2.

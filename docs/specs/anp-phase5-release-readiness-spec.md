# Phase 5: ANP Experimental Release Readiness — Senior/Agent Spec
> **Language:** English
**Status:** ready for implementation, blocked on Batch 2 acceptance (confirmed: commit `110c51f`, `feat/anp-p0-foundation`).
**Depends on:** `docs/specs/anp-p0-integration-spec.md` §12 Phase 5, `docs/specs/anp-security-trust-policy.md`, `docs/specs/anp-batch2-profile-driver-spec.md` (closed), `crates/anp-transport`, `crates/protocol-anp-profile`, `crates/driver-anp-client`, `crates/anp-test-peer`.
**Scope boundary:** this phase does not add features. It exposes what already exists behind explicit, reviewed configuration, documents it honestly (including limitations), and adds the observability needed to safely run one real pilot peer. No new protocol behavior.

## 0. Mandatory pre-check before starting

Read directly from `feat/anp-p0-foundation` before writing anything:

```text
1. crates/driver-anp-client/src/lib.rs — exact public constructor signature
   for wiring RealAnpTransport with config (peer_did, endpoint,
   expected_key_ids, trust_policy, timeouts) — do not guess field names.
2. crates/anp-transport/src/real.rs — RealAnpTransportConfig fields as
   they exist now (post Batch 2b fixes), including whatever config surface
   already exists for endpoint/DID/trust policy.
3. crates/adapterd/src/config.rs — current AgentTransportConfig enum/struct
   shape used for a2a/acp/http-sse/mcp drivers, to match the same pattern
   for an anp variant instead of inventing a divergent shape.
4. config/adapter.example.yaml — current structure for other drivers, to
   keep the anp example consistent in style.
```

If driver construction requires fields not yet exposed by `RealAnpTransportConfig`/`driver-anp-client`, add the minimal plumbing needed for config-driven construction as part of this phase — do not redesign the transport/profile contract itself.

## 1. Goal

Make ANP usable by a real operator for exactly one purpose: connecting to **one explicitly configured, trusted pilot peer** that speaks `agent-connector.anp-task.v1`, with enough documentation and observability to run it safely and debug it when it breaks. This is explicitly not general availability — it stays an experimental, opt-in feature.

## 2. Configuration exposure

### 2.1 `adapterd` wiring

Add an `anp` variant to whatever driver/transport configuration enum already exists in `crates/adapterd/src/config.rs` (read it first per §0.3), following the same shape/validation pattern already used for `a2a`/`acp`/`http-sse`/`mcp` drivers. Required fields, matching `docs/specs/anp-p0-integration-spec.md` §5 and `docs/specs/anp-security-trust-policy.md`:

```yaml
agents:
  - id: <agent-id>
    driver: anp
    anp:
      endpoint: https://peer.example/rpc
      peer_did: did:wba:peer.example:agents:worker
      trust_policy: pinned_did        # pinned_did | pinned_key | insecure_dev
      expected_key_ids: []            # required if trust_policy: pinned_key
      require_e2ee: false             # must stay false; E2EE is Phase-6+, not this phase
      private_key_env: ANP_AGENT_PRIVATE_KEY_PEM
      connect_timeout_ms: 5000
      request_timeout_ms: 30000
      stream_idle_timeout_ms: 60000
      reconnect_attempts: 8
```

Validation rules (mirror `Config::validate()` patterns already used for MCP `allowed_tools`, per `docs/guides/contributing.md` §4):

- `driver: anp` requires the `anp` feature to be compiled in; if the binary was built without it, fail config validation with a clear error naming the missing feature — do not silently ignore the agent entry.
- `trust_policy: insecure_dev` is rejected at config-validate time unless a separate, explicit `allow_insecure_dev: true` top-level flag is also set (mirroring the existing `allow_http_development` pattern for A2A/MCP HTTP). Document this flag as "tests and local development only" — never recommend it in the example config's default/commented block.
- `private_key_env` must be an env var **name**, never a literal key. Reject any value that looks like PEM content (`-----BEGIN`) at validation time with an explicit error — this directly enforces `docs/specs/anp-security-trust-policy.md` §3.
- `expected_key_ids` required and non-empty when `trust_policy: pinned_key`; `peer_did` required and non-empty when `trust_policy: pinned_did`.
- `require_e2ee: true` is rejected at config-validate time in this phase (return an explicit "not yet supported, see docs/anp-security-trust-policy.md §4" error) — do not accept the flag silently only to ignore it.

### 2.2 `config/adapter.example.yaml`

Add one **commented-out** example agent entry using the shape above, with a comment block explaining:

```yaml
# EXPERIMENTAL — see docs/anp-integration.md before enabling.
# Requires building with `--features anp` and one explicitly trusted,
# pinned peer. Do not point this at an untrusted or discovered endpoint.
```

Do not enable it by default in the example file; it stays commented like other optional/advanced sections already do.

## 3. Documentation: `docs/specs/anp-integration.md`

Write this as an honest, limitations-first operator guide, not marketing copy. Required sections:

1. **What this is** — one paragraph: outbound ANP transport + negotiated `agent-connector.anp-task.v1` profile, per ADR-ANP-001.
2. **What this is not** — explicit: not a third A2A dialect, not a public inbound server, not a general ANP-network client for arbitrary peers, not E2EE-capable yet.
3. **Prerequisites** — build with `--features anp`; one pilot peer that implements `agent-connector.anp-task.v1` (link to `docs/specs/anp-batch2-profile-driver-spec.md` §4 as the reference implementation shape); a private key referenced via env var only.
4. **Configuration** — the full example from §2.1, field-by-field, cross-referencing `docs/specs/anp-security-trust-policy.md` for trust-policy semantics.
5. **Capability negotiation and fallback behavior** — explicitly state: if the peer does not negotiate `agent-connector.anp-task.v1`, the connector does not fabricate task lifecycle; describe exactly what happens instead (per the existing `MessagingOnly`/`UnsupportedCapability` behavior already implemented — read `crates/driver-anp-client/src/state.rs` to describe this accurately, do not guess).
6. **Resume/reconnect guarantees** — explicitly state that resume is only honored when the negotiated profile declares `resume: true`, and what `stream_unavailable` means when it does not.
7. **Known limitations** — E2EE not implemented, no inbound server, single-peer-per-agent-entry (no fan-out), no automatic peer discovery, `InsecureDev` requires explicit expected identity (link security policy §1) and is gated by `allow_insecure_dev`.
8. **Troubleshooting** — map the error taxonomy from `docs/anp-driver-tz-revised.md` §10 to operator-facing symptoms (e.g. `anp_identity_untrusted` → "check peer_did/expected_key_ids match the peer's actual DID document"; `NegotiationExpired` → "profile TTL elapsed, will renegotiate automatically on next connect").
9. **Compatibility matrix** — SDK pin (`anp` crate, commit `aaca169c3e5b051e48875b023b60364a1dd93022`), MSRV, enabled features (`jwt-pem`, `network`; explicitly note `mls` is not enabled), profile version (`agent-connector.anp-task.v1`).

Cross-link this file from `docs/strategy/protocol-integrations-roadmap.md`'s ANP section and from `docs/architecture/protocol-compatibility.md`.

## 4. Observability

### 4.1 Structured fields (already specified, now actually wire them)

Confirm/implement the fields from `docs/specs/anp-security-trust-policy.md` §5 are actually emitted in `crates/driver-anp-client` and `crates/anp-transport` tracing spans — read the current code first (§0) to see what's already there versus what's missing:

```text
protocol="anp", local_task_id, remote_task_id_hash, peer_did_hash,
endpoint_host, negotiated_version, negotiated_profile, stream_seq,
reconnect_attempt, capability_resume, terminal_state, latency_ms
```

If `peer_did_hash`/`remote_task_id_hash` are not yet implemented as one-way hashes anywhere in the codebase, implement one small shared helper (e.g. in `crates/anp-transport`) rather than duplicating hashing logic per call site.

### 4.2 Metrics

Add counters/histograms per `docs/strategy/protocol-integrations-roadmap.md` "Общие задачи" and `docs/specs/anp-p0-integration-spec.md` §11:

```text
anp_invocations_total{outcome}
anp_identity_verification_total{outcome}
anp_stream_reconnects_total
anp_stream_gap_total
anp_negotiation_expired_total
anp_request_duration_seconds
```

Check first whether `adapterd` already has a metrics facade (Prometheus/OpenTelemetry) wired for other drivers — per `docs/architecture/agent-connector-canonical-architecture.md`, OTel/Prometheus were flagged as **not yet implemented** for the project as a whole. If that facade does not exist yet, do not build a one-off ANP-specific metrics system: add the tracing fields from §4.1 (which work today via existing structured logging) and leave metrics counters as a follow-up TODO explicitly tied to the project-wide metrics gap, not invented ad hoc for ANP alone.

### 4.3 Alerting (only if a metrics backend exists)

If and only if §4.2 finds an existing metrics pipeline: add alert rule suggestions (not necessarily wired dashboards) for sustained `anp_identity_verification_total{outcome="failure"}` and `anp_stream_reconnects_total` growth, documented in `docs/guides/operations.md`. If no metrics backend exists, skip this and note it as an explicit gap in `docs/specs/anp-integration.md` §7 (Known limitations).

## 5. Final security/interoperability review checklist (architect sign-off required)

This is a review gate, not new code. Architect verifies each item against the actual merged code, not against reports:

- [ ] `insecure_dev` still requires explicit expected identity (re-verify against current `real.rs`/`fake.rs`, not just the earlier fix commit `465967ea`).
- [ ] No private key, raw DID document, decrypted content, or raw signature header appears in any log statement added during Phases 0–5 (grep the diff, don't assume).
- [ ] `require_e2ee: true` is rejected, not silently ignored (§2.1).
- [ ] Config validation rejects literal key material in `private_key_env` (§2.1).
- [ ] `docs/specs/anp-integration.md` §2 ("what this is not") is accurate against current behavior, not aspirational.
- [ ] At least one of the Batch 2b real E2E tests (`real_e2e.rs`) is run as part of this review, not just read.

## 6. Checks before this phase is considered done

```bash
cargo fmt --all --check
cargo check --workspace
cargo check --workspace --features anp
cargo test --workspace
cargo test --workspace --features anp -- --ignored
cargo clippy --workspace --all-targets -- -D warnings
```

## 7. Definition of done

- [ ] `anp` driver variant added to `adapterd` config with validation rules from §2.1.
- [ ] Example entry added to `config/adapter.example.yaml`, commented out, with the experimental-warning comment block.
- [ ] `docs/specs/anp-integration.md` written per §3, cross-linked from roadmap and compatibility docs.
- [ ] Observability fields from §4.1 confirmed wired (or gaps explicitly closed).
- [ ] Metrics either added (if a facade exists) or explicitly deferred with a documented reason (§4.2) — no ad hoc one-off system.
- [ ] Architect security/interoperability checklist (§5) signed off against actual code, not reports.
- [ ] All §6 commands green.
- [ ] No changes to `AdapterCore`, `ReliableTaskStream`, A2A, ACP, or the `agent-connector.anp-task.v1` wire schema itself.

## 8. Explicit non-goals for this phase

- E2EE / MLS enablement.
- Inbound ANP server for `agent-connector` itself.
- Multi-peer fan-out per agent entry.
- Automatic WNS-based peer discovery or registration.
- ANDA/ANS/ANIP work.
- Production key-management/rotation tooling beyond the env-var reference already established.

## 9. After this phase

Only after §5 sign-off does the pilot become eligible for a real (non-fixture) counterparty, chosen and approved by the product owner per `docs/specs/anp-p0-integration-spec.md` §13 acceptance criteria — that is a separate, explicit decision, not automatic once this spec's DoD is met.

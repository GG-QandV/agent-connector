# ANP Developer Guide
> **Language:** English · [Українська версія](./anp-dev-guide-uk.md)
**Audience:** engineers extending, debugging, or reviewing the ANP integration in `agent-connector`.
**Status:** P0 complete, merged to `main` at `f6330704c56b34e86593eeec13362fabb411a745`.

This guide covers the crate layout, key types, extension points, and how to run/extend the test suite. For the operator-facing config walkthrough, see `docs/specs/anp-integration.md` / `anp-user-guide.md`.

---

## 1. Crate layout

```
crates/
  anp-transport/         transport abstraction + real HTTP implementation
    src/transport.rs     AnpTransport trait, PeerRef, VerifiedAnpPeer
    src/peer.rs          PeerIdentity, trust matching logic
    src/capabilities.rs  capability parsing, deterministic profile negotiation
    src/fake.rs          FakeAnpTransport — insecure-dev fixture for unit tests
    src/real.rs          RealAnpTransport — actual HTTP + Ed25519 signing (feature = "anp")
    src/error.rs         AnpError / AnpResult
  protocol-anp-profile/  agent-connector.anp-task.v1 DTOs + CoreCommand/CoreEvent mapper
  driver-anp-client/     AgentDriver implementation, connection state machine
  anp-test-peer/         in-process HTTP peer fixture used by real_e2e.rs
  adapterd/               config wiring (AgentTransportConfig::Anp) + driver construction
```

Everything ANP-specific outside of `adapterd`'s config enum is gated behind the `anp` Cargo feature, which is **off by default** at every level (workspace `Cargo.toml`, `anp-transport`, `adapterd`).

---

## 2. Key abstractions

### `AnpTransport` trait (`anp-transport/src/transport.rs`)

The core seam between protocol logic and wire implementation. Two implementations exist:

- `FakeAnpTransport` — in-memory, used by unit/integration tests that don't need a real socket. Still enforces identity checks (see §4).
- `RealAnpTransport` — actual HTTP client using `anp-sdk` (pinned to commit `aaca169c3e5b051e48875b023b60364a1dd93022`, features `jwt-pem` + `network`, explicitly **not** `mls`).

Both are exercised by the same driver code — `driver-anp-client` doesn't know which one it's talking to.

### `PemKeyProvider` (`anp-transport/src/real.rs`)

```rust
pub struct PemKeyProvider { private_key: anp_sdk::PrivateKeyMaterial }

impl PemKeyProvider {
    pub fn from_pem(pem: &str) -> Result<Self, Box<dyn Error + Send + Sync>>;
}
```

Parses Ed25519 keys from PEM, supporting both PKCS#8 (34-byte DER with the standard Ed25519 OID prefix) and raw 32-byte seed formats. Errors never include the key material itself — only format/length diagnostics. If you add support for another key type or format, keep that property: **no key bytes in error strings, ever.**

### `PeerIdentity` and trust matching (`anp-transport/src/peer.rs`)

```rust
pub struct PeerIdentity { pub did: String, pub key_fingerprint: String }
```

`PeerIdentity::matches_expected` is **strict-by-configured-field**: an empty `expected` identity matches nothing. This was a deliberate fix (`465967ea`, pre-P0-merge) — `insecure_dev` must not silently become "trust anyone." When you touch this logic, preserve that invariant and add a regression test for the empty-identity case specifically.

### `AnpTrustPolicy` (`adapterd/src/config.rs`)

```rust
pub enum AnpTrustPolicy { PinnedDid, PinnedKey, InsecureDev }
```

Maps 1:1 to `anp_transport::TrustPolicy` at driver-construction time in `adapterd/src/main.rs::build_driver`. If you add a new policy variant, you must update **three** places in lockstep:
1. `AnpTrustPolicy` enum + its `Config::validate()` rule
2. The `match` in `build_driver` that constructs `TrustPolicy`
3. `anp_expected_key_fingerprint()` — the helper that decides whether `expected_key_ids` gets propagated as a driver-level fingerprint

Missing step 3 is exactly the bug that was found and fixed in commit `511f5e1`: `expected_key_fingerprint` was hardcoded to `None`, silently disabling key pinning for `pinned_key`. There is no compiler error for this class of bug — only tests catch it. Always add a fingerprint-propagation test when touching this path.

### Connection state machine (`driver-anp-client`)

```
Disconnected → Connecting → { TaskProfileReady | MessagingOnly | Failed }
```

- `MessagingOnly` is a **distinct, valid** terminal-ish state, not an error. It means negotiation succeeded but the peer didn't accept `agent-connector.anp-task.v1`. Task-lifecycle calls (`invoke`, `cancel`, `provide_input`) return `UnsupportedCapability`, not a generic error.
- `AgentDriver` capabilities reported for a `MessagingOnly` connection must **not** claim task support — this was an explicit architect decision to avoid false capability advertisement.
- Reconnects redo identity verification and negotiation from `Connecting`; there is no "trust the old handshake" shortcut.

---

## 3. Config validation rules (`adapterd/src/config.rs::Config::validate`)

All ANP validation happens at config-load time, not at connect time, so misconfiguration fails fast before any network I/O:

```rust
// endpoint must be https unless insecure_dev + explicit allow flag
// insecure_dev requires allow_insecure_dev: true
// insecure_dev requires peer_did OR expected_key_ids non-empty   (added in 511f5e1)
// private_key_env rejects literal "-----BEGIN" content
// pinned_key requires non-empty expected_key_ids
// pinned_did requires non-empty peer_did
// require_e2ee: true is always rejected (not implemented)
```

When adding a new validation rule, follow the existing pattern: return `ConfigError::Validation(format!("agent {} ...", agent.id))` with a message specific enough that an operator can act on it without reading source code. Add both a positive and negative test in the `#[cfg(test)] mod tests` block in the same file — see `insecure_dev_without_peer_did_or_key_ids_rejected` for the template.

---

## 4. Security invariants (do not regress these)

These are enforced by tests today. If you're refactoring nearby code, re-run the specific tests named below, not just the full suite summary:

| Invariant | Enforced in | Test to check |
|---|---|---|
| No literal PEM in `private_key_env` | `config.rs::validate` | config validation tests, `starts_with("-----BEGIN")` |
| `require_e2ee: true` always rejected | `config.rs::validate` | same file |
| `insecure_dev` requires explicit identity | `config.rs::validate` + `PeerIdentity::matches_expected` | `insecure_dev_*` tests in both `config.rs` and `peer.rs` |
| Expected key fingerprint actually reaches the driver | `main.rs::anp_expected_key_fingerprint` | `anp_driver_config_tests` in `main.rs` |
| No secrets/signature headers in logs | `real.rs`, `main.rs` | manual `grep -iE "BEGIN (PRIVATE|ED25519)|Signature:|Signature-Input:"` over test/run logs — not currently automated, consider adding a log-scraping test |
| No false task capability advertisement in `MessagingOnly` | `driver-anp-client` state machine | driver state-machine tests |

The last row (no automated log-scraping check) is a known gap — if you're picking up follow-on work, that's a good first task: turn the manual `grep` sign-off step into a CI-enforced test.

---

## 5. Testing

```bash
# Unit + integration tests, feature off (config/driver code that doesn't need anp-sdk)
cargo test --workspace

# Full feature-gated suite
cargo test --workspace --features anp

# Real E2E — spins up anp-test-peer as a real in-process HTTP server,
# exercises RealAnpTransport over actual HTTP + Ed25519 signing
cargo test -p driver-anp-client --features anp --test real_e2e -- --ignored --nocapture

# Lint (run both variants — feature flag changes trait bounds in a few places)
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features anp -- -D warnings
```

### `real_e2e.rs` test matrix (`crates/driver-anp-client/tests/real_e2e.rs`)

1. `real_e2e_happy_path_invoke_complete` — full invoke → accepted → progress → completed lifecycle over real HTTP.
2. `real_e2e_identity_mismatch_rejects` — peer presents an identity that doesn't match the pinned expectation; connection must be rejected, not silently downgraded.
3. `real_e2e_invoke_progress_then_complete` — multi-step task with a `provide_input` round trip.

These are `#[ignore]`d by default (they spin up a real server and take longer) — always run them explicitly with `--ignored` before signing off on any change to `real.rs`, `peer.rs`, or the driver state machine. A green `cargo test --workspace --features anp` alone is **not sufficient** to claim ANP transport correctness — it skips these by default.

### `anp-test-peer`

A minimal in-process HTTP server implementing just enough of `agent-connector.anp-task.v1` to drive the real E2E tests. If you need to test a new wire-level scenario (malformed signature, slow response, mid-stream disconnect), extend this crate rather than mocking at the `AnpTransport` trait level — that keeps the real transport code path under test.

---

## 6. Extending the integration

Likely next-phase work, based on the documented limitations:

- **Inbound ANP server** — currently out of scope entirely; would need a new `protocol-anp-server` crate mirroring `protocol-a2a-server`.
- **E2EE** — `require_e2ee` is already threaded through config and rejected explicitly; implementing it means removing that rejection and building the actual encryption layer, likely in `anp-transport`.
- **Multi-peer / discovery** — would require changing `AgentTransportConfig::Anp` from a single-peer struct to something list-based, plus rethinking how `adapterd` registers multiple ANP-backed agents under one config entry.
- **Key management** — vault/HSM integration would replace `private_key_env` with a pluggable `KeyProvider` source; the `KeyProvider` trait already exists in `real.rs` specifically to make this swap possible without touching the driver.
- **Metrics** — no ANP-specific Prometheus/OTel counters yet; tracing spans exist as the foundation to build on.

When picking up any of these, update `docs/specs/anp-integration.md` §2 ("What this is not") and §7 ("Known limitations") in the same PR — that document is treated as a contract with operators, and letting it drift from reality was explicitly called out as a risk during the P0 sign-off.

---

## 7. Reference documents

- `docs/specs/anp-p0-integration-spec.md` — overall roadmap and phase breakdown
- `docs/specs/anp-batch2-profile-driver-spec.md` — reference profile-driver design
- `docs/specs/anp-real-transport-spec.md` — real transport implementation spec
- `docs/specs/anp-phase5-release-readiness-spec.md` — Phase 5 DoD and security checklist (source of the sign-off items verified in this repo's PR #4 review)
- `docs/specs/anp-security-trust-policy.md` — binding trust policy semantics
- `docs/architecture/protocol-compatibility.md` — cross-protocol compatibility matrix, SDK pin details

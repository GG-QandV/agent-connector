# ANP Integration Guide
> **Language:** English
## 1. What this is

Outbound ANP (Agent-to-Agent Networking Protocol) transport for `agent-connector`, implementing the `agent-connector.anp-task.v1` negotiated profile per ADR-ANP-001. This allows `adapterd` to connect to a single, explicitly pinned ANP peer and run task lifecycle operations (invoke, cancel, provide_input, events polling) over ANP's JSON-RPC wire format with HTTP Message Signature authentication.

**Status:** Experimental. Requires `--features anp` at build time. Not enabled by default.

## 2. What this is not

- **Not a third A2A dialect.** ANP is a distinct protocol with its own identity model (DID-based), negotiation, and transport. It does not replace or extend A2A/ACP.
- **Not an inbound server.** `agent-connector` does not accept inbound ANP connections. This is outbound-only.
- **Not a general ANP-network client.** This connects to one explicitly configured peer per agent entry. There is no multi-peer fan-out, peer discovery, or ANP network participation.
- **Not E2EE-capable.** End-to-end encryption is not implemented. The `require_e2ee: true` config option is rejected at validation time. See `docs/anp-security-trust-policy.md §4`.
- **Not production-ready key management.** Private keys are loaded from environment variables. There is no rotation, vault integration, or HSM support.

## 3. Prerequisites

1. **Build with `anp` feature:**
   ```bash
   cargo build --release --features anp
   ```

2. **A pilot peer** implementing `agent-connector.anp-task.v1` profile. See `docs/anp-batch2-profile-driver-spec.md §4` for the reference implementation shape.

3. **A private key** (Ed25519) referenced via an environment variable. The env var must contain a PEM-encoded Ed25519 private key (PKCS#8 or raw Ed25519 format).

4. **The peer's DID** for identity verification (when using `trust_policy: pinned_did`).

## 4. Configuration

Add an agent entry to `config/adapter.yaml`:

```yaml
agents:
  - id: anp-worker
    skills: [code-review, search]
    limits:
      max_concurrent_tasks: 4
      max_queued_tasks: 32
      max_input_bytes: 1048576
      max_event_bytes: 262144
      default_timeout_seconds: 300
    driver: anp
    endpoint: https://peer.example/rpc
    peer_did: did:wba:peer.example:agents:worker
    trust_policy: pinned_did
    expected_key_ids: []
    require_e2ee: false
    private_key_env: ANP_AGENT_PRIVATE_KEY_PEM
    connect_timeout_ms: 5000
    request_timeout_ms: 30000
    stream_idle_timeout_ms: 60000
    reconnect_attempts: 8
    allow_insecure_dev: false
```

### Field reference

| Field | Required | Default | Description |
|-------|----------|---------|-------------|
| `endpoint` | yes | — | ANP peer JSON-RPC endpoint (must be `https://` unless `allow_insecure_dev: true`) |
| `peer_did` | conditional | — | Peer DID for identity verification. Required when `trust_policy: pinned_did` |
| `trust_policy` | no | `pinned_did` | `pinned_did`, `pinned_key`, or `insecure_dev` |
| `expected_key_ids` | conditional | `[]` | Key IDs from peer's DID document `authentication` relationship. Required and non-empty when `trust_policy: pinned_key` |
| `require_e2ee` | no | `false` | Must be `false` in this phase (E2EE not implemented) |
| `private_key_env` | yes | — | Env var name containing Ed25519 PEM private key. Never a literal key |
| `connect_timeout_ms` | no | `5000` | Connection timeout |
| `request_timeout_ms` | no | `30000` | Per-request timeout |
| `stream_idle_timeout_ms` | no | `60000` | Stream idle timeout |
| `reconnect_attempts` | no | `8` | Max reconnect attempts before giving up |
| `allow_insecure_dev` | no | `false` | Must be `true` to use `insecure_dev` trust policy |

See `docs/specs/anp-security-trust-policy.md` for trust policy semantics and security implications.

### Validation rules

- `driver: anp` requires the `anp` feature. If built without it, config validation fails with a clear error.
- `trust_policy: insecure_dev` is rejected unless `allow_insecure_dev: true`.
- `private_key_env` must be an env var name. Values starting with `-----BEGIN` are rejected.
- `require_e2ee: true` is rejected with an explicit "not yet supported" error.
- `expected_key_ids` must be non-empty when `trust_policy: pinned_key`.
- `peer_did` must be non-empty when `trust_policy: pinned_did`.

## 5. Capability negotiation and fallback behavior

When `adapterd` connects to an ANP peer:

1. **Identity verification** — the transport resolves the peer's DID document and verifies identity per the configured `trust_policy`.
2. **Profile negotiation** — the driver offers `agent-connector.anp-task.v1` to the peer. If the peer accepts, the driver transitions to `TaskProfileReady` and task commands (invoke, cancel, provide_input, events) are available.
3. **If the peer does NOT negotiate `agent-connector.anp-task.v1`** — the driver enters `MessagingOnly` state. In this state:
   - Task commands (`invoke`, `cancel`, `provide_input`) return `UnsupportedCapability` errors.
   - The agent is registered but cannot run tasks.
   - This is not an error — it means the peer does not support the task profile.

4. **If negotiation fails** — the driver enters `Failed` state and the agent is not registered.

## 6. Resume/reconnect guarantees

- Resume is only honored when the negotiated profile declares `resume: true` (via the `supports_resume` flag in `NegotiatedProfile`).
- When `supports_resume` is `false`, a reconnect starts a fresh session. Pending task state on the peer is not recovered.
- `stream_unavailable` means the peer does not support stream-based event delivery. Events are polled via `task.events` at a fixed interval instead.
- The driver will attempt `reconnect_attempts` reconnections before giving up. Each attempt resets the identity verification and negotiation handshake.

## 7. Known limitations

1. **No E2EE.** Content is encrypted in transit (TLS) but not end-to-end. See `docs/anp-security-trust-policy.md §4`.
2. **No inbound server.** `agent-connector` cannot accept ANP connections from other agents.
3. **Single-peer-per-agent-entry.** Each agent config connects to one peer. No multi-peer fan-out.
4. **No automatic peer discovery.** Peers must be explicitly configured with a DID and endpoint.
5. **No production key management.** Private keys are loaded from env vars. No rotation, vault, or HSM integration.
6. **No metrics/observability pipeline.** Structured tracing fields are logged, but there is no Prometheus/OTel metrics facade for ANP-specific counters. See §4.2 of the Phase 5 spec for the deferred metrics plan.
7. **`InsecureDev` requires explicit expected identity.** Even in dev mode, the peer must present a DID that matches the configured `peer_did`. See `docs/anp-security-trust-policy.md §1`.

## 8. Troubleshooting

| Symptom | Likely cause | Fix |
|---------|-------------|-----|
| `agent {} uses driver: anp but adapterd was built without the anp feature` | Binary built without `--features anp` | Rebuild with `cargo build --features anp` |
| `ANP endpoint must use https` | Endpoint uses `http://` without `allow_insecure_dev: true` | Use `https://` or set `allow_insecure_dev: true` for local testing |
| `trust_policy: insecure_dev requires allow_insecure_dev: true` | Missing explicit dev flag | Add `allow_insecure_dev: true` to the agent config |
| `private_key_env must be an environment variable name, not a literal key` | PEM content in config | Use only the env var name, set the actual key in the environment |
| `ANP private key parse failed` | Invalid PEM or wrong key type | Ensure the env var contains a valid Ed25519 PEM (PKCS#8 or raw) |
| `trust_policy: pinned_key requires non-empty expected_key_ids` | Missing key IDs | Add the peer's verification method key IDs to `expected_key_ids` |
| `trust_policy: pinned_did requires a non-empty peer_did` | Missing peer DID | Set `peer_did` to the peer's DID string |
| `require_e2ee: true is not yet supported` | E2EE not implemented | Set `require_e2ee: false` |
| `peer is not connected` | Driver in `Disconnected` or `Failed` state | Check peer endpoint availability, check logs for connection errors |
| `task command requires agent-connector.anp-task.v1 profile` | Peer did not negotiate the task profile | Verify peer supports `agent-connector.anp-task.v1`; driver is in `MessagingOnly` |
| `negotiated profile expired` | Profile TTL elapsed | Will renegotiate automatically on next connect; increase `negotiation_validity` if needed |

## 9. Compatibility matrix

| Component | Version / Reference |
|-----------|-------------------|
| ANP SDK | `anp` crate, commit `aaca169c3e5b051e48875b023b60364a1dd93022` |
| SDK features enabled | `jwt-pem`, `network` (NOT `mls`) |
| Profile version | `agent-connector.anp-task.v1` |
| Rust edition | 2021 |
| Wire format | JSON-RPC 2.0 over HTTP with HTTP Message Signatures |
| Key type | Ed25519 |
| TLS | Required (unless `insecure_dev` + `allow_insecure_dev`) |

## 10. Cross-references

- `docs/specs/anp-p0-integration-spec.md` — overall ANP integration roadmap
- `docs/specs/anp-batch2-profile-driver-spec.md` — Batch 2 profile driver spec (reference implementation)
- `docs/specs/anp-security-trust-policy.md` — trust policy semantics, security model
- `docs/anp-driver-tz-revised.md` — error taxonomy and troubleshooting
- `docs/strategy/protocol-integrations-roadmap.md` — protocol integration overview
- `docs/architecture/protocol-compatibility.md` — protocol compatibility matrix

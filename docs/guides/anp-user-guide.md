# ANP User Guide

> **Language:** English · [Русская версия](./anp-user-guide-ru.md) · [Українська версія](./anp-user-guide-uk.md)

**Audience:** operators configuring `agent-connector` (`adapterd`) to connect to an ANP node.
**Status:** Experimental (P0). Merged into `main` in commit `f6330704c56b34e86593eeec13362fabb411a745`.
**Disabled by default** — requires `--features anp` at build time.

See [`docs/specs/anp-integration.md`](../specs/anp-integration.md) in the repository for the full field reference and the diagnostics table. This guide walks through the same material step by step.

---

## 1. What ANP support gives you

`adapterd` can act as an **outbound** client to one explicitly configured ANP node (Agent-to-Agent Networking Protocol), using the negotiated profile `agent-connector.anp-task.v1`. Once connected and negotiated, the node behaves like any other agent driver: `invoke`, `cancel`, `provide_input`, and event streaming/polling work through the same `AgentDriver` interface as your stdio-, HTTP/SSE-, MCP-, A2A-, and ACP-agents.

### What it does **not** give you

Read before configuring — these limitations are enforced in code, not merely documented:

- **No inbound ANP server.** `adapterd` cannot accept ANP connections from other agents. Outbound connections only.
- **No end-to-end encryption.** The transport is protected by TLS, but not E2EE. Setting `require_e2ee: true` in the config is rejected at startup with an explicit error.
- **One node per agent entry.** No multicast, no ANP network discovery. You configure a single DID/endpoint pair per entry in `agents:`.
- **No production key management.** Private keys are taken from an environment variable. No rotation, vault integration, or HSM support.

---

## 2. Requirements

1. **Build with the `anp` feature:**
   ```bash
   cargo build --release --features anp
   ```
   If you run a binary built without this feature and the config specifies `driver: anp`, `adapterd` exits quickly at startup with:
   `agent {id} uses driver: anp but adapterd was built without the anp feature`

2. **An ANP node** implementing the `agent-connector.anp-task.v1` profile (a pilot deployment or another `agent-connector` instance).

3. **An Ed25519 private key** in PEM encoding (PKCS#8 `-----BEGIN PRIVATE KEY-----` or raw Ed25519 `-----BEGIN ED25519 PRIVATE KEY-----`), stored in an environment variable — never in the config file.

4. **The node's DID** (for the `pinned_did` trust policy) or its verification-method key IDs (for `pinned_key`).

---

## 3. Step by step: configuring your first ANP agent

### Step 1 — Generate or obtain an identity key

You need an Ed25519 key pair. If you don't already have a key from the ANP node onboarding process, generate one and register the public key/DID on the node out of band — `adapterd` does not perform key exchange or DID registration for you.

```bash
export ANP_AGENT_PRIVATE_KEY_PEM="$(cat my-agent-key.pem)"
```

Never paste PEM content directly into `adapter.yaml`. The config contains only the **name** of the environment variable.

### Step 2 — Choose a trust policy

| Trust policy | When to use | Required fields |
|---|---|---|
| `pinned_did` (default) | Production / any real node whose DID you know | `peer_did` must be non-empty |
| `pinned_key` | You trust a specific signing key regardless of DID resolution | `expected_key_ids` must be non-empty |
| `insecure_dev` | Local testing only | `allow_insecure_dev: true` **and** `peer_did` or `expected_key_ids` non-empty |

`insecure_dev` still requires an explicitly expected identity — it relaxes the HTTPS/localhost restriction, not the "you must know who you are talking to" rule. A config with `insecure_dev` and neither `peer_did` nor `expected_key_ids` is rejected at startup.

### Step 3 — Add the agent entry to `config/adapter.yaml`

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

A commented version of this block ships in `config/adapter.example.yaml` — copy it as a starting point.

### Step 4 — Verify before deploying

```bash
cargo build --release --features anp
./target/release/adapterd --config config/adapter.yaml
```

`adapterd` validates the entire config, including all ANP-specific rules, before starting. If validation fails, you get a specific, actionable error (see the diagnostics table below) — it never starts in a half-configured state.

---

## 4. Field reference

| Field | Required | Default | Notes |
|---|---|---|---|
| `endpoint` | yes | — | Must be `https://` unless `allow_insecure_dev: true` |
| `peer_did` | conditional | — | Required (non-empty) when `trust_policy: pinned_did` |
| `trust_policy` | no | `pinned_did` | `pinned_did` \| `pinned_key` \| `insecure_dev` |
| `expected_key_ids` | conditional | `[]` | Required (non-empty) when `trust_policy: pinned_key`; also used for driver-level key fingerprint pinning under `pinned_key`/`insecure_dev` |
| `require_e2ee` | no | `false` | Must remain `false` — `true` is rejected at config validation |
| `private_key_env` | yes | — | The **name** of the environment variable, not the key itself. Values starting with `-----BEGIN` are rejected |
| `connect_timeout_ms` | no | `5000` | |
| `request_timeout_ms` | no | `30000` | |
| `stream_idle_timeout_ms` | no | `60000` | |
| `reconnect_attempts` | no | `8` | Each attempt re-runs identity verification and profile negotiation |
| `allow_insecure_dev` | no | `false` | Must be `true` to use `trust_policy: insecure_dev` |

---

## 5. Understanding connection states

When `adapterd` connects to your ANP node, it goes through:

1. **Identity verification** — the node's presented identity is checked against your `trust_policy` and the pinned values.
2. **Profile negotiation** — the driver offers `agent-connector.anp-task.v1`.
   - **Accepted** → the driver moves to `TaskProfileReady`. The full task lifecycle is available (invoke/cancel/provide_input/events).
   - **Not accepted** → the driver moves to `MessagingOnly`. The agent is registered, but task commands return `UnsupportedCapability` — this is not an error, it means the node (for now) does not support the task profile.
   - **Negotiation failed entirely** → the driver moves to `Failed`, and the agent is not registered.
3. **Reconnection** — up to `reconnect_attempts` attempts, each re-running steps 1–2. If the negotiated profile does not advertise `supports_resume: true`, reconnection starts a new session — pending task state on the node side is not restored.

---

## 6. Diagnostics

| Symptom | Cause | Fix |
|---|---|---|
| `uses driver: anp but adapterd was built without the anp feature` | The binary was built without `--features anp` | Rebuild with the feature |
| `ANP endpoint must use https` | `http://` without `allow_insecure_dev: true` | Use `https://` or set the dev flag for local testing |
| `trust_policy: insecure_dev requires allow_insecure_dev: true` | Missing dev flag | Add `allow_insecure_dev: true` |
| `trust_policy: insecure_dev requires peer_did or expected_key_ids` | No identity configured even in dev mode | Set at least one of `peer_did` / `expected_key_ids` |
| `private_key_env must be an environment variable name, not a literal key` | PEM content pasted into the config | The config holds only the env variable name; the key goes in the environment |
| `ANP private key parse failed` | Invalid PEM or unsupported key type | Make sure the environment variable contains a valid Ed25519 PEM (PKCS#8 or raw) |
| `trust_policy: pinned_key requires non-empty expected_key_ids` | Missing key IDs | Add the node's verification-method key IDs |
| `trust_policy: pinned_did requires a non-empty peer_did` | Missing node DID | Set `peer_did` |
| `require_e2ee: true is not yet supported` | E2EE requested | Set `require_e2ee: false` — not implemented yet |
| `peer is not connected` | The driver is in `Disconnected`/`Failed` | Check endpoint availability and the logs |
| `task command requires agent-connector.anp-task.v1 profile` | The node did not negotiate the task profile | The driver is in `MessagingOnly`; confirm the node's support |
| `negotiated profile expired` | TTL expired | Re-negotiates automatically on the next connection |

---

## 7. Operational notes

- **Secrets never appear in logs.** Private key material and HTTP Message Signature headers are excluded from tracing by design — verified as part of the P0 security sign-off.
- **No metrics yet.** Structured tracing fields exist, but there are no ANP-specific Prometheus/OTel counters at this stage.
- **Treat this as a pilot integration.** Given the "no E2EE / no production key management / one node" limitations, do not route production-critical or sensitive workloads through an ANP agent until later phases close these gaps.

For deeper protocol/security details see `docs/specs/anp-security-trust-policy.md` and `docs/specs/anp-p0-integration-spec.md`.

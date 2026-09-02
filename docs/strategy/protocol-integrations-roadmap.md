# Protocol Integrations Roadmap — agent-connector

> **Language:** English · [Русская версия](./protocol-integrations-roadmap-ru.md) · [Українська версія](./protocol-integrations-roadmap-uk.md)

## Purpose

Add external protocols through isolated Rust crates without changing the canonical lifecycle in `adapter-core`:

```text
external protocol / SDK
        │
protocol-<name>-mapper  ── DTO / semantics
        │
driver-<name>-client    ── outbound transport (if needed)
        │
protocol-<name>-server  ── inbound transport (if needed)
        │
AdapterCore ── TaskId, Caller, CoreCommand, CoreEvent, TaskSubscription
        │
durable store + reliable stream / seq / after_seq
```

**Rule:** protocols do not get their own task lifecycle, storage, or event log. All adapters translate into `CoreCommand` and out of `CoreEvent`; streaming/resume goes through the shared `ReliableTaskStream`.

## SDK: verified entry points

| Protocol | Rust SDK / basis | Status for integration |
|---|---|---|
| ANP | [agent-network-protocol/anp — `rust/Cargo.toml`](https://github.com/agent-network-protocol/anp/tree/master/rust) | Rust workspace found; before wiring it in, pin the commit and check the public API/license/conformance |
| ANDA | [ldclabs/anda — `Cargo.toml`](https://github.com/ldclabs/anda/blob/main/Cargo.toml) | Rust-native framework; use as an optional integration, not as a replacement for Core |
| ANS | [godaddy/ans-sdk-rust — `Cargo.toml`](https://github.com/godaddy/ans-sdk-rust/blob/main/Cargo.toml) | Rust SDK found; use only as an identity/discovery client |
| ANIP | [anip-protocol/anip](https://github.com/anip-protocol/anip) | No Rust workspace/`Cargo.toml` in the verified root; do not add a Rust dependency until an official crate or a stable API appears |

Before merging each SDK: pin the exact Git revision/tag, `cargo deny`/license review, secret scan, conformance/interop test against an independent server.

---

## P0 — ANP: Agent Network Protocol

### Overview

ANP is a network agent-to-agent interaction protocol: discovery, messaging/task delegation, capability negotiation, and transport bindings. For `agent-connector` this is an external A2A-style peer protocol, not a replacement for the internal task model.

### Target integration

```text
ANP peer/client
  │ request, message, capability, stream
  ▼
crates/protocol-anp-mapper
  │ ANP DTO ↔ CoreCommand/CoreEvent
  ▼
AdapterCore
  │
crates/driver-anp-client         (outbound ANP agent)
crates/protocol-anp-server       (inbound ANP endpoint; optional first release)
```

### TODO

- [x] Create an ADR: ANP v1 scope — inbound, outbound, or both directions. (ADR-ANP-001; P0 = outbound-only)
- [ ] Review the specification/SDK API, supported transports, auth, task IDs, cancellation, streaming, and version negotiation.
- [ ] Pin the upstream revision in the workspace dependency (`git` + `rev` or a published crate version); do not use a floating branch.
- [x] Create `crates/protocol-anp-profile` (`agent-connector.anp-task.v1` DTO/validation/mapper) without an HTTP/storage dependency.
- [x] Define ANP request/message → `CoreCommand::Invoke`, cancel → `CoreCommand::Cancel`, input → `CoreCommand::ProvideInput` (in `crates/protocol-anp-profile/src/mapper.rs`).
- [ ] Define the `CoreEvent` → ANP event mapping; carry a stable `TaskId` and `seq`.
- [x] Use the shared `after_seq`/`ReliableTaskStream` for reconnects; do not create a separate ANP event history. (A2A/ACP mappers migrated)
- [x] Implement `crates/driver-anp-client` + `crates/anp-transport` (trait + fake) as the foundation; wiring into the binary behind the `anp` feature flag — upon driver activation.
- [ ] Add a capability adapter: remote ANP capabilities → `AgentDescriptor`/Core routing.
- [ ] Align identity: ANP peer identity → `CallerId`, scopes → `Caller.scopes`.
- [ ] Add timeout, retry, idempotency key, cancellation propagation, and error taxonomy.
- [ ] Implement an interop fixture with an independent ANP peer, not just a mock SDK.
- [ ] Tests: invoke, duplicate idempotency, cancel, input-required, stream disconnect/resume, lagged recovery, terminal event.
- [ ] Update `docs/architecture/protocol-compatibility.md` and add `docs/specs/anp-integration.md`.

### Done definition

An external ANP peer can create/continue/cancel a task; events are ordered by `seq`, reconnecting does not lose events, and the SDK revision and compatibility matrix are pinned.

---

## P1 — ANDA: Autonomous Networked Decentralized Agent

### Overview

ANDA is a Rust-native decentralized agent framework/infrastructure. It is relevant for Web3, decentralized registries, and autonomous services; it must not become the mandatory gateway foundation for ordinary HTTP/A2A/ACP scenarios.

### Target integration

```text
ANDA runtime / Anda Cloud
       │
crates/driver-anda-client        (outbound execution)
crates/protocol-anda-mapper      (optional semantic adapter)
       │
AdapterCore
       │
optional: registry/identity bridge
```

### TODO

- [ ] Create an ADR: the concrete ANDA use case (Anda Cloud, registry, remote agent execution, Web3 identity) and out-of-scope exclusions.
- [ ] Review the public Rust API of `ldclabs/anda`, license, release policy, supported runtime, and compatibility with the current Rust toolchain.
- [ ] Pin the SDK/framework revision and include the integration only behind the `anda` feature.
- [ ] Create `driver-anda-client`; map `AgentDriver::invoke/cancel/provide_input` onto Anda operations.
- [ ] Keep the agent-connector `TaskId` as the correlation ID; do not accept chain/runtime IDs as the canonical task ID.
- [ ] Normalize ANDA outputs into `DriverEvent` and then `CoreEvent`.
- [ ] Define the identity bridge: Anda principal/wallet/agent ID → `CallerId` / `AgentId`.
- [ ] Separately define a policy for signing, key custody, secrets, fees/gas, and audit; keys must not be passed through the task context.
- [ ] Review finality/retry semantics: do not repeat actions with economic effect without idempotency/transaction state.
- [ ] Add contract tests for timeout, remote failure, duplicate delivery, cancellation, and restart/recovery.
- [ ] Add a deploy example with a feature flag, a separate credentials provider, and observability.
- [ ] Update the strategy doc: ANDA = optional decentralized deployment profile.

### Done definition

An ANDA agent connects as a regular `AgentDriver`; lifecycle, audit, retry, and streaming are governed by `AdapterCore`, while Web3 credentials are isolated from the shared transport layer.

---

## P2 — ANS: Agent Name Service

### Overview

ANS is the identity/discovery/registry layer: it resolves a logical agent name into an endpoint, metadata, keys/capabilities, and trust information. This is a control plane, not a transport and not a task protocol.

### Target integration

```text
ANS Registry / Rust SDK
          │ resolve / register / verify
          ▼
crates/adapter-discovery-ans
          │
AgentDescriptor + endpoint + identity metadata
          ▼
AdapterCore routing / policy
```

### TODO

- [ ] Review the `godaddy/ans-sdk-rust` API, security model, namespace ownership, auth, expiry/TTL, revocation, and license.
- [ ] Pin the exact SDK revision; wire it in behind the `ans` feature.
- [ ] Create `crates/adapter-discovery-ans`; do not mix it with protocol mappers.
- [ ] Map ANS records → internal `AgentDescriptor`: `AgentId`, endpoint, protocol, capabilities, public key/version/TTL.
- [ ] Add a resolver cache with TTL, negative caching, and forced refresh on transport failure.
- [ ] Add a policy: which ANS namespaces/trust anchors are allowed for a tenant.
- [ ] Implement startup registration only as an explicit opt-in configuration; never register a production agent automatically.
- [ ] Verify endpoint/protocol identity after resolution; a registry record is not sufficient authorization.
- [ ] Tests: TTL expiry, revoked record, endpoint rotation, lookup failure, cache poisoning protection.
- [ ] Add configuration to `config/adapter.example.yaml`: resolver URL, allowed namespaces, cache TTL, trust policy.

### Done definition

Core can safely find an agent by logical ID through ANS and then pass the call to an existing A2A/ANP/HTTP driver without any ANS-specific task semantics appearing.

---

## P2 — ANIP: Agent-Native Internet/Interface Protocol

### Overview

ANIP is an agent-facing interface layer for websites/services: machine-readable actions, schemas, and capability discovery. Use it as an external API/interface adapter, not as a replacement for A2A, MCP, or the internal Core.

### Rust SDK limitation

As of the verification date, the official `anip-protocol/anip` root contains no Rust workspace or `Cargo.toml`. Therefore P2 starts with specification/conformance integration; a custom Rust client is acceptable only after an API review or the appearance of an official Rust crate.

### Target integration

```text
ANIP Service / specification
          │ REST / stdio binding
          ▼
crates/driver-anip-client        (after API stabilization)
crates/protocol-anip-mapper      (if ANIP task semantics are needed inbound)
          │
AdapterCore
```

### TODO

- [ ] Review `SPEC.md`, `proto`, schemas, conformance tests, and supported official bindings in `anip-protocol/anip`.
- [ ] Pin an ADR: whether ANIP is needed as an outbound client to agent-native services, an inbound facade, or both modes.
- [ ] Do not write a Rust SDK before a stable API surface and a conformance target are defined.
- [ ] If an MVP is needed before an official Rust SDK: implement a thin HTTP/JSON client in `driver-anip-client`, without copying the entire SDK/protocol runtime.
- [ ] Map discovered ANIP actions into the internal skill/agent capability model, but do not execute an action without policy authorization.
- [ ] Map ANIP calls into `InvokeRequest`; ensure an idempotency key, deadline, cancellation, and output/artifact mapping.
- [ ] For stateful/streaming actions, use the shared `TaskId`, `seq`, `after_seq`, and `ReliableTaskStream` only if the ANIP binding guarantees this.
- [ ] Add OAuth/user-delegation, consent, and confirmation hooks for write/payment/high-risk actions.
- [ ] Add allowlist origins, SSRF protection, schema validation, rate limiting, and audit.
- [ ] Create conformance fixtures against ANIP examples/contract tests.
- [ ] Document compatibility boundaries: ANIP = service interface; A2A/ANP = agent task delegation; MCP = tools/context.

### Done definition

Agent-connector invokes safely allowed ANIP actions through a thin driver, with policy enforcement and conformance to the official schemas/tests; no unvetted vendor-specific Rust SDK dependency.

---

## Shared tasks and order

### Mandatory shared prerequisites

- [ ] Complete `ReliableTaskStream`: durable history + `seq` + `after_seq` + recovery after `Lagged`/gap.
- [ ] A single mapping table: protocol status/error/capability ↔ `CoreCommand`, `CoreEvent`, `PublicError`, `TaskState`.
- [ ] Feature flags: `anp`, `anda`, `ans`, `anip`; the default build stays free of optional SDKs.
- [ ] An E2E test harness with a mock and an independent upstream fixture for each protocol.
- [ ] Supply-chain checklist: pin, license, advisories, API compatibility, release health, maintainer/governance review.
- [ ] Metrics: protocol, peer, task_id, seq, reconnect count, latency, terminal state; no secrets/PII.

### Implementation order

1. **P0 ANP** — the nearest integration for cross-agent networking.
2. **P1 ANDA** — only after a decentralized/Web3 use case is formulated.
3. **P2 ANS** — discovery/control-plane integration, can run in parallel with ANIP after P0.
4. **P2 ANIP** — spec-first; the Rust driver only after a stable interface/binding is confirmed.

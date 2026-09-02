# Documentation
> **Language:** English · [Українська версія](./README-uk.md)
Index of the `agent-connector` documentation. Conventions used here:

- **English is the source of truth.** A file without a language suffix is the English
  original; `-ru` and `-uk` siblings are translations of it.
- Every translation carries a switcher line at the top pointing at its siblings.
- Working material (design drafts, review comments, handoffs, marketing) is *not* in the
  repository — `docs/design/` and `docs/marketing/` are local-only and git-ignored.

- Ukrainian copies (`-uk`) cover the user-facing set: `README-uk.md`, `docs/guides/*-uk.md`,
  `docs/architecture/*-uk.md` and `docs/strategy/protocol-integrations-roadmap-uk.md`. Specs under
  `docs/specs/` and `docs/adr/` are English-only for now.

## skills/

- [adapter-client](skills/adapter-client/SKILL.md) — machine-facing runbook for raising and using the adapter
  (English only by design; human documentation below is available in EN/RU/UA).

## guides/ — how to use and set things up

| File | Topic |
|---|---|
| [user-guide.md](guides/user-guide.md) · [-ru](guides/user-guide-ru.md) | running the adapter, config, agents, task lifecycle |
| [anp-user-guide.md](guides/anp-user-guide.md) · [-ru](guides/anp-user-guide-ru.md) · [-uk](guides/anp-user-guide-uk.md) | ANP profile: connecting a peer, examples |
| [anp-dev-guide.md](guides/anp-dev-guide.md) | developing against the ANP transport |
| [operations.md](guides/operations.md) · [-ru](guides/operations-ru.md) | storage backends, retention, logs, service install |
| [contributing.md](guides/contributing.md) · [-ru](guides/contributing-ru.md) | how to change the code, tests, style |
| [LOCAL_AGENT_REPO_SETUP.md](guides/LOCAL_AGENT_REPO_SETUP.md) · [-ru](guides/LOCAL_AGENT_REPO_SETUP-ru.md) | wiring a local agent checkout |

## architecture/ — design narrative and diagrams

| File | Topic |
|---|---|
| [architecture.md](architecture/architecture.md) · [-ru](architecture/architecture-ru.md) | layer overview (start here) |
| [architecture.svg](architecture/architecture.svg) · [architecture.drawio](architecture/architecture.drawio) · [diagram-01.drawio](architecture/diagram-01.drawio) · [PDF](architecture/architecture_agent-connector.pdf) | the same diagram, editable and printable |
| [agent-connector-canonical-architecture.md](architecture/agent-connector-canonical-architecture.md) · [-ru](architecture/agent-connector-canonical-architecture-ru.md) | canonical requirements vs implementation |
| [streaming-architecture.md](architecture/streaming-architecture.md) · [-ru](architecture/streaming-architecture-ru.md) | event streaming, buffers, resubscribe |
| [anp-transport-profile-architecture.md](architecture/anp-transport-profile-architecture.md) | ANP transport profile |
| [protocol-compatibility.md](architecture/protocol-compatibility.md) | which protocol dialects work where |
| [reliable-task-stream-wiring.md](architecture/reliable-task-stream-wiring.md) | reliability wiring of the task stream |

## specs/ — normative specifications

| File | Topic |
|---|---|
| [anp-p0-integration-spec.md](specs/anp-p0-integration-spec.md) | ANP P0 integration |
| [anp-real-transport-spec.md](specs/anp-real-transport-spec.md) | real ANP transport |
| [anp-batch2-profile-driver-spec.md](specs/anp-batch2-profile-driver-spec.md) | profile + driver batch 2 |
| [anp-phase5-release-readiness-spec.md](specs/anp-phase5-release-readiness-spec.md) | Phase 5 release readiness |
| [anp-security-trust-policy.md](specs/anp-security-trust-policy.md) | security and trust policy |
| [anp-integration.md](specs/anp-integration.md) | ANP integration notes |
| [driver-mcp-spec.md](specs/driver-mcp-spec.md) · [-ru](specs/driver-mcp-spec-ru.md) | MCP driver contract |
| [SPEC-a2a-dialects-gateway-adapter.md](specs/SPEC-a2a-dialects-gateway-adapter.md) · [-ru](specs/SPEC-a2a-dialects-gateway-adapter-ru.md) | A2A dialect probing (shared with the gateway repo) |

## strategy/ — direction, not implementation

| File | Topic |
|---|---|
| [A2A-protocol-strategy-2026.md](strategy/A2A-protocol-strategy-2026.md) · [-ru](strategy/A2A-protocol-strategy-2026-ru.md) · [-uk](strategy/A2A-protocol-strategy-2026-uk.md) | which A2A dialect is primary, fallback chain, why |
| [A2A-protocol-strategy-2026.summary.md](strategy/A2A-protocol-strategy-2026.summary.md) · [-ru](strategy/A2A-protocol-strategy-2026-ru.summary.md) · [-uk](strategy/A2A-protocol-strategy-2026-uk.summary.md) | one-page summary of the above |
| [protocol-integrations-roadmap.md](strategy/protocol-integrations-roadmap.md) · [-ru](strategy/protocol-integrations-roadmap-ru.md) | integration roadmap and sequencing |

## adr/, schemas/, dev/

- [adr/](adr/) — architecture decision records (see the [ANP profile ADR](adr/ADR-ANP-001-anp-transport-negotiated-profile.md)).
- [schemas/](schemas/) — JSON Schemas ([anp-task-v1](schemas/anp-task-v1.schema.json)).
- [dev/TECH_DEBT.md](dev/TECH_DEBT.md) · [-ru](dev/TECH_DEBT-ru.md) — open technical-debt register.

## Where to start

1. New user → [guides/user-guide.md](guides/user-guide.md), then [guides/operations.md](guides/operations.md).
2. Contributing code → [guides/contributing.md](guides/contributing.md).
3. Understanding the design → [architecture/architecture.md](architecture/architecture.md) with the
   [diagram](architecture/architecture.svg).
4. Choosing a wire format → [specs/SPEC-a2a-dialects-gateway-adapter.md](specs/SPEC-a2a-dialects-gateway-adapter.md)
   and [strategy/A2A-protocol-strategy-2026.md](strategy/A2A-protocol-strategy-2026.md).

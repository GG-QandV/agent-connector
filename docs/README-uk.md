# Документація
> **Мова:** українська · [English version](./README.md)
Індекс документації `agent-connector`. Угоди, прийнятні тут:

- **Англійська — джерело істини.** Файл без мовного суфікса — англомовний оригінал; сусідні
  файли `-ru` та `-uk` — його переклади.
- Кожен переклад має рядок-перемикач угорі з посиланнями на споріднені файли.
- Робочі матеріали (проєктні чернетки, коментарі рецензування, handoff, маркетинг) *не*
  зберігаються в репозиторії — `docs/design/` і `docs/marketing/` існують лише локально та
  ігнуються git'ом.

- Українські копії (`-uk`) покривають користувацький набір: `README-uk.md`, `docs/guides/*-uk.md`,
  `docs/architecture/*-uk.md` і `docs/strategy/protocol-integrations-roadmap-uk.md`. Специфікації у
  `docs/specs/` та `docs/adr/` поки що лише англійською.

## skills/

- [adapter-client](skills/adapter-client/SKILL.md) — машинний runbook підняття та використання адаптера
  (навмисно лише англійською; документація нижче є EN/RU/UA).

## guides/ — як користуватися та налаштовувати

| Файл | Тема |
|---|---|
| [user-guide.md](guides/user-guide.md) · [-ru](guides/user-guide-ru.md) | запуск adapter, config, agent'и, життєвий цикл задач |
| [anp-user-guide.md](guides/anp-user-guide.md) · [-ru](guides/anp-user-guide-ru.md) · [-uk](guides/anp-user-guide-uk.md) | профіль ANP: підключення піра, приклади |
| [anp-dev-guide.md](guides/anp-dev-guide.md) | розробка проти ANP transport |
| [operations.md](guides/operations.md) · [-ru](guides/operations-ru.md) | backend сховища, retention, логи, встановлення сервісу |
| [contributing.md](guides/contributing.md) · [-ru](guides/contributing-ru.md) | як змінювати код, тести, стиль |
| [LOCAL_AGENT_REPO_SETUP.md](guides/LOCAL_AGENT_REPO_SETUP.md) · [-ru](guides/LOCAL_AGENT_REPO_SETUP-ru.md) | підключення локального checkout agent |

## architecture/ — опис дизайну та діаграми

| Файл | Тема |
|---|---|
| [architecture.md](architecture/architecture.md) · [-ru](architecture/architecture-ru.md) | огляд шарів (почніть тут) |
| [architecture.svg](architecture/architecture.svg) · [architecture.drawio](architecture/architecture.drawio) · [diagram-01.drawio](architecture/diagram-01.drawio) · [PDF](architecture/architecture_agent-connector.pdf) | та сама діаграма, редагована й придатна до друку |
| [agent-connector-canonical-architecture.md](architecture/agent-connector-canonical-architecture.md) · [-ru](architecture/agent-connector-canonical-architecture-ru.md) | канонічні вимоги проти реалізації |
| [streaming-architecture.md](architecture/streaming-architecture.md) · [-ru](architecture/streaming-architecture-ru.md) | стримінг подій, буфери, resubscribe |
| [anp-transport-profile-architecture.md](architecture/anp-transport-profile-architecture.md) | профіль ANP transport |
| [protocol-compatibility.md](architecture/protocol-compatibility.md) | які діалекти протоколів де працюють |
| [reliable-task-stream-wiring.md](architecture/reliable-task-stream-wiring.md) | wiring надійності потоку задач |

## specs/ — нормативні специфікації

| Файл | Тема |
|---|---|
| [anp-p0-integration-spec.md](specs/anp-p0-integration-spec.md) | інтеграція ANP P0 |
| [anp-real-transport-spec.md](specs/anp-real-transport-spec.md) | справжній ANP transport |
| [anp-batch2-profile-driver-spec.md](specs/anp-batch2-profile-driver-spec.md) | профіль + driver, партія 2 |
| [anp-phase5-release-readiness-spec.md](specs/anp-phase5-release-readiness-spec.md) | готовність до release Фази 5 |
| [anp-security-trust-policy.md](specs/anp-security-trust-policy.md) | політика безпеки та довіри |
| [anp-integration.md](specs/anp-integration.md) | нотатки з інтеграції ANP |
| [driver-mcp-spec.md](specs/driver-mcp-spec.md) · [-ru](specs/driver-mcp-spec-ru.md) | контракт MCP driver |
| [SPEC-a2a-dialects-gateway-adapter.md](specs/SPEC-a2a-dialects-gateway-adapter.md) · [-ru](specs/SPEC-a2a-dialects-gateway-adapter-ru.md) | probe діалектів A2A (спільно з репозиторієм gateway) |

## strategy/ — напрямок, а не реалізація

| Файл | Тема |
|---|---|
| [A2A-protocol-strategy-2026.md](strategy/A2A-protocol-strategy-2026.md) · [-ru](strategy/A2A-protocol-strategy-2026-ru.md) · [-uk](strategy/A2A-protocol-strategy-2026-uk.md) | який діалект A2A є основним, ланцюжок fallback, чому |
| [A2A-protocol-strategy-2026.summary.md](strategy/A2A-protocol-strategy-2026.summary.md) · [-ru](strategy/A2A-protocol-strategy-2026-ru.summary.md) · [-uk](strategy/A2A-protocol-strategy-2026-uk.summary.md) | односторінкове резюме вищезгаданого |
| [protocol-integrations-roadmap.md](strategy/protocol-integrations-roadmap.md) · [-ru](strategy/protocol-integrations-roadmap-ru.md) | roadmap інтеграцій і послідовність |

## adr/, schemas/, dev/

- [adr/](adr/) — записи архітектурних рішень (див. [ADR профілю ANP](adr/ADR-ANP-001-anp-transport-negotiated-profile.md)).
- [schemas/](schemas/) — JSON Schema ([anp-task-v1](schemas/anp-task-v1.schema.json)).
- [dev/TECH_DEBT.md](dev/TECH_DEBT.md) · [-ru](dev/TECH_DEBT-ru.md) — реєстр відкритого технічного боргу.

## З чого почати

1. Новий користувач → [guides/user-guide.md](guides/user-guide.md), потім [guides/operations.md](guides/operations.md).
2. Внесок у код → [guides/contributing.md](guides/contributing.md).
3. Розуміння дизайну → [architecture/architecture.md](architecture/architecture.md) разом з
   [діаграмою](architecture/architecture.svg).
4. Вибір wire-формату → [specs/SPEC-a2a-dialects-gateway-adapter.md](specs/SPEC-a2a-dialects-gateway-adapter.md)
   та [strategy/A2A-protocol-strategy-2026.md](strategy/A2A-protocol-strategy-2026.md).

# Архітектура

> **Мова:** українська · [English version](./architecture.md) · [Русская версия](./architecture-ru.md)

Agent-connector — модульний runtime поверх **Universal Agent Integration
Contract (UAIC)**. Він дає єдиний життєвий цикл задачі незалежно від
транспорту агента (локальний stdio-процес або віддалений HTTP/SSE) й від
протоколу клієнта (A2A чи ACP).

## Принципи

- `adapter-model` — лише DTO та ідентифікатори, без runtime.
- `adapter-core` — життєвий цикл, реєстр, політика; нічого не знає про SQL, HTTP,
  A2A SDK чи ACP-транспорт.
- Адаптери сховища реалізують один `TaskStore` (`adapter-store-contract`).
- Маппери протоколів (`protocol-a2a-mapper`, `protocol-acp-mapper`) — семантичні
  межі між wire format та Core.
- Драйвери (`driver-stdio`, `driver-http-sse`) реалізують `AgentDriver`.
- Лише `adapterd` з'єднує конфіг, конкретне сховище, драйвери та протоколи.

## Граф залежностей

```text
adapter-model
      ↑
adapter-store-contract ← adapter-core
      ↑                    ↑
   storage-*        protocol-* / driver-*
                            ↑
                         adapterd
```

## Повні документи

Детальні архітектура та специфікації лежать у `docs/design/`:

- `rust-agent-adapter-architecture.md` (Архітектура runtime)
- `universal-agent-adapter-module-specifications.md` (Специфікації окремих crate'ів)
- `universal-agent-adapter-production-nfr.md` (NFR для продакшену)
- `agent-adapter-multi-agent-section.md` (Розділ про кілька агентів)
- `a2a-sdk-pinned-dependencies.toml` (Піни A2A SDK)

## Що реалізовано

Workspace збирається, усі crate компілюються, `cargo test --workspace` зелений.
Реалізовано: A2A HTTP-сервер (`protocol-a2a-server`, під'єднаний до `adapterd`,
включно з `/healthz`/`/readyz`), ACP stdio runtime (`protocol-acp-runtime`,
як бібліотека; запуск окремим процесом відкладено, див. `protocol-compatibility.md`),
міграції Postgres (`migration_guard` у `postgres-task-store-adapter`),
MCP-драйвер (включно з гарячим оновленням skills на `tools/list_changed`).
Не реалізовано: `tests/integration` (порожні каталоги, лише README),
`tests/contract`/`tests/fixtures` — заглушки. Статуси — у
[`operations.md`](../guides/operations.md) та [`protocol-compatibility.md`](protocol-compatibility.md).

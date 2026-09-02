# Експлуатація

> **Мова:** українська · [English version](./operations.md) · [Русская версия](./operations-ru.md)

Експлуатація `adapterd` у локальному та віддаленому профілях.

## Запуск профілю SQLite

```bash
cp config/adapter.example.yaml adapter.yaml   # storage.type: sqlite
./scripts/check.sh
cargo run -p adapterd -- adapter.yaml
```

- База даних SQLite створюється автоматично згідно з `storage.path` (типово
  `./data/adapter.db`); батьківську директорію створюють під час запуску.
- WAL + `synchronous=NORMAL` + process-local м'ютекс запису — увімкнено типово.
- Перевірка запуску: `adapterd started` у логах, `adapter.db` з'являється у `./data/`.

## Запуск профілю PostgreSQL

```bash
# 1) підняти Postgres (необов'язково)
docker compose -f deploy/docker-compose.postgres.yaml up -d

# 2) конфіг
storage:
  type: postgres
  dsn_env: ADAPTER_PG_DSN
  schema: agent_adapter

# 3) встановіть DSN у середовищі та запускайте
export ADAPTER_PG_DSN='postgres://adapter:pass@127.0.0.1:5432/adapter'
cargo run -p adapterd -- adapter.yaml
```

- adapterd **не керує** Postgres: він лише підключається. Схему
  `agent_adapter` створюють під час запуску (якщо її ще немає), таблиці — `IF NOT EXISTS`.
- Кожен екземпляр використовує власну окрему схему; `public` заборонено типово.

## Змінні середовища

| Змінна | Призначення |
|---|---|
| `ADAPTER_PG_DSN` | DSN для Postgres (`storage.type: postgres`, `dsn_env`) |
| `<token_env>` | Bearer token для `driver: http-sse` (поле `token_env` агента) |
| `RUST_LOG` | рівень логування (tracing), напр. `RUST_LOG=info` |

Секрети — лише через env або локальний `.env` (покритий `.gitignore`). Ніколи
не комітьте їх.

## Міграції

- SQLite: застосовуються автоматично в `SqliteTaskStore::open` (ідемпотентні,
  `CREATE TABLE IF NOT EXISTS`).
- Postgres: застосовуються автоматично в `PostgresTaskStore::connect`
  усередині guarded-секції `migration_guard`. Окремої CLI для міграцій
  поки немає — вона запланована.

## Health / readiness

Реалізовано в `protocol-a2a-server` (`health_router`: `/healthz` — процес живий,
`/readyz` — сховище/реєстр) і підключено до `adapterd` через `build_router`.
Додатково локально:

- процес живий: `systemctl status adapterd` (якщо systemd) або `pgrep adapterd`;
- retention-прибирання працює: рядки `retention cleanup complete` у логах.

## Логування

- tracing до stdout; налаштовується через `RUST_LOG`.
- Не логувати секрети, промпти та вміст артефактів.

## Backup / відновлення

- **SQLite**: зупинити daemon, скопіювати `adapter.db*` (`-wal`, `-shm`),
  відновлювати тим самим набором файлів.
- **Postgres**: стандартні `pg_dump`/`pg_restore` для схеми `agent_adapter`.

## Коректне завершення роботи

`adapterd` чекає на SIGINT (Ctrl+C) / SIGTERM, зупиняє retention-прибирання
і завершує роботу daemon. Заплановано `TaskSupervisor`: перестати приймати
задачі → readiness false → дочекатися/скасувати активні задачі в межах `shutdown_grace_seconds` →
закрити протокольні потоки. Поле `runtime.shutdown_grace_seconds` уже є
у конфізі.

## Особливі випадки розбору bearer token (resolve_caller)

Відкриті todo з code-review для `resolve_caller()` у
`crates/protocol-a2a-server/src/executor.rs`. Архітектура підтверджена
(`ServiceParams` → `ExecutorContext.service_params`, див.
`docs/design/auth-architecture.md`); лишаються свідомі рішення щодо особливих випадків:

1. **Кілька заголовків `Authorization`.** `extract_service_params`
   зберігає `Vec<String>` «в порядку вставки» — якщо клієнт надішле два
   заголовки `Authorization`, `resolve_caller()` зараз мовчки бере `.first()`.
   Рішення має бути свідомим: брати перший / відхилити як недійсний /
   брати останній.
2. **Точний префікс `"Bearer "`.** `strip_prefix("Bearer ")` чутливий до регістру
   й рівно з одним пробілом. HTTP-специфікація чутлива до регістру назви схеми, але
   явно вирішіть, чи дозволяти нижній регістр `"bearer"`.
3. **Порожній token після `"Bearer "`.** `"Bearer "` (пробіл без token) —
   валідний за форматом заголовок; зараз `strip_prefix` дає `Some("")` →
   `resolve("")` → `None` → 401, але варто додати явну перевірку для ясності.

## Чек-ліст інцидентів

1. Сервіс не стартує → перевірте `RUST_LOG=debug`, валідність YAML,
   існування директорії `storage.path`.
2. `resource exhausted` → `runtime.max_concurrent_tasks` / ліміти на агента.
3. Postgres `Unavailable` → DSN, мережа, схема, права доступу.
4. SQLite `Corrupt` → зіпсовані дані/час; перевірте `*.db-wal` і
   файлову систему; відновіться з backup.
5. Витік диска → retention TTL (типово 7 днів) і пакет прибирання.

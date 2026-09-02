# agent-connector
> **Мова:** українська · [English version](./README.md)


**Universal Agent Adapter Runtime** — транспортно-нейтральне проміжне ПЗ, яке надає локальні
(stdio) та віддалені (HTTP/SSE/MCP/A2A/ACP) agent'и через єдиний однорідний життєвий цикл задач
із надійним сховищем, ідемпотентністю, retention та протокольними маперами.

**Версія:** 1.0.2 — нотатки до release і checksum активів у [CHANGELOG.md](CHANGELOG.md) та
на [сторінці релізів](https://github.com/GG-QandV/agent-connector/releases). Версія записана
одного разу в кореневому `Cargo.toml` (`[workspace.package]`) і успадковується всіма 21 crate
через `version.workspace = true`.

## Встановлення та запуск

### Варіант 1 — готовий бінарний файл

Завантажте `adapterd` (і `adapterctl`) для вашої платформи зі
[сторінки релізів](https://github.com/GG-QandV/agent-connector/releases); кожен актив має
відповідний `.sha256`:

```bash
sha256sum -c adapterd-v1.0.2-linux-x86_64.sha256
```

TLS реалізовано через `rustls`, а SQLite vendored через `sqlx`, тому **OpenSSL не потрібен на
жодній ОС**. Для runtime потрібна лише звичайна ОС.

### Варіант 2 — збірка з вихідного коду

```bash
git clone https://github.com/GG-QandV/agent-connector.git
cd agent-connector
cargo build --release -p adapterd -p adapterctl
# Linux/macOS: ./target/release/adapterd adapter.yaml
# Windows:     .\target\release\adapterd.exe adapter.yaml
```

Потрібен Rust `stable` з `rustfmt` + `clippy` (встановлюються автоматично через
`rust-toolchain.toml`) та C-компілятор для кодогенерації `ring`/SQLite — MSVC "Desktop
development with C++" на Windows, Xcode Command Line Tools на macOS, `gcc` на Linux.

### Варіант 3 — перший запуск на місці

```bash
cp config/adapter.example.yaml adapter.yaml   # потім відредагуйте: storage, auth, agents
./scripts/run-local.sh                        # або: cargo run -p adapterd -- adapter.yaml
```

`adapterd` створює базу даних SQLite у `./data/`, запускає agent'и, оголошені в `adapter.yaml`,
і виконує фонове прибирання retention. Логи йдуть через `tracing`.

## Конфігурація

`config/adapter.example.yaml` документує кожен ключ верхнього рівня:

| Ключ | Значення |
|---|---|
| `mode` | `local` або `remote` |
| `storage` | вибір backend: `memory`, `sqlite`, `postgres` |
| `runtime` | налаштування конкурентності та timeout |
| `auth` | bearer token, що захищають JSON-RPC endpoint |
| `retention` | як довго зберігаються завершені задачі та події |
| `agents` | agent'и, які надаються, кожен зі своїм driver і transport |

Секрети (Postgres DSN, bearer token) ніколи не зберігаються в YAML — `adapterctl` записує їх
у файл `.env` поруч із config.

## Архітектура

![Architecture diagram](docs/architecture/architecture.svg)

Шість шарів: External Clients → Protocol Servers → Core Runtime → Storage → Drivers → Binaries.
Опис: [docs/architecture.md](docs/architecture/architecture.md) ·
[docs/architecture/agent-connector-canonical-architecture.md](docs/architecture/agent-connector-canonical-architecture.md) ·
[docs/architecture/streaming-architecture.md](docs/architecture/streaming-architecture.md).

### Ендпоінти

| Маршрут | Призначення |
|---|---|
| `/healthz` | liveness |
| `/readyz` | readiness (сховище доступне, драйвери запущені) |
| agent card + JSON-RPC | обслуговується закріпленою SDK `a2a-server` (див. `Cargo.toml`) |

### Крейти (21)

| Група | Крейти |
|---|---|
| Контракти та ядро | `adapter-model`, `adapter-store-contract`, `adapter-core` |
| Протокольні сервери | `protocol-a2a-mapper`, `protocol-a2a-server`, `protocol-acp-mapper`, `protocol-acp-runtime`, `protocol-anp-profile` |
| Клієнтські драйвери | `driver-stdio`, `driver-http-sse`, `driver-a2a-client`, `driver-acp-client`, `driver-mcp`, `driver-anp-client`, `anp-transport` |
| Сховище | `memory-task-store`, `sqlite-task-store-adapter`, `postgres-task-store-adapter` |
| Бінарні файли | `adapterd` (демон), `adapterctl` (інсталятор/керування сервісом) |
| Тестова підтримка | `anp-test-peer` |

### Драйвери

| Драйвер | Транспорт | Статус |
|---|---|---|
| `driver-stdio` | субпроцес UAIC/1 NDJSON | ready |
| `driver-http-sse` | UAIC/1 HTTP+SSE | ready |
| `driver-a2a-client` | wire A2A SDK/Spec, probe діалектів | ready |
| `driver-acp-client` | клієнт ACP stdio | ready |
| `driver-mcp` | MCP (`rmcp` 0.8.5), stdio + HTTP | ready — discovery/invoke/progress/cancel через `CancellationToken`, гаряче оновлення skill на `tools/list_changed` |
| `driver-anp-client` | транспорт профілю ANP | P0 outbound (до sign-off Фази 5) |

`driver-mcp` тримає `RequestHandle` всередині запущеного task і назовні передає лише
`CancellationToken`, що уникає конфлікту moved-value між `await_response(self)` і
`cancel(self, ..)`.

## Встановлення як сервіс: `adapterctl`

```bash
adapterctl install [--prefix PATH] [--user NAME] [--storage CHOICE]
                   [--postgres-dsn DSN] [--confirm-docker] [--docker-network-only]
                   [--config PATH] [--skip-build] [--start-now]
adapterctl start | stop | restart
adapterctl upgrade-postgres <image-tag> [--prefix PATH]
adapterctl uninstall [--prefix PATH] [--purge-data]
```

Сервісні одиниці: systemd (Linux), launchd (macOS), `sc.exe` (Windows). Керований Docker
Postgres відмовляється запускатися без `--confirm-docker`. Готова одиниця:
[`deploy/systemd/adapterd.service`](deploy/systemd/adapterd.service); compose-файл Postgres:
[`deploy/docker-compose.postgres.yaml`](deploy/docker-compose.postgres.yaml).

## Розробка

```bash
./scripts/check.sh                       # fmt + clippy (-D warnings) + тести
cargo test --workspace                   # 244 тести у v1.0.2
cargo run -p adapterd -- adapter.yaml    # локальний запуск
```

Структура тестів: `tests/contract/`, `tests/integration/`, `tests/fixtures/`. Приклади
повідомлень ANP: `examples/anp/*.json`.

## Документація

Почніть з [індексу документації](docs/README.md). Структура: `guides/` (how-to),
`architecture/` (опис дизайну + діаграми), `specs/` (нормативні специфікації),
`strategy/` (стратегія протоколів і roadmap), `adr/`, `schemas/`, `dev/` (технічний борг).

| Тема | EN | RU | UA |
|---|---|---|---|
| Посібник користувача | [guides/user-guide.md](docs/guides/user-guide.md) | [→](docs/guides/user-guide-ru.md) | — |
| ANP-посібник користувача | [guides/anp-user-guide.md](docs/guides/anp-user-guide.md) | [→](docs/guides/anp-user-guide-ru.md) | [→](docs/guides/anp-user-guide-uk.md) |
| Експлуатація | [guides/operations.md](docs/guides/operations.md) | [→](docs/guides/operations-ru.md) | — |
| Внесок | [guides/contributing.md](docs/guides/contributing.md) | [→](docs/guides/contributing-ru.md) | — |
| Локальне налаштування | [guides/LOCAL_AGENT_REPO_SETUP.md](docs/guides/LOCAL_AGENT_REPO_SETUP.md) | [→](docs/guides/LOCAL_AGENT_REPO_SETUP-ru.md) | — |
| Архітектура | [architecture/architecture.md](docs/architecture/architecture.md) | [→](docs/architecture/architecture-ru.md) | — |
| Канонічна архітектура | [architecture/agent-connector-canonical-architecture.md](docs/architecture/agent-connector-canonical-architecture.md) | [→](docs/architecture/agent-connector-canonical-architecture-ru.md) | — |
| Стрімінг | [architecture/streaming-architecture.md](docs/architecture/streaming-architecture.md) | [→](docs/architecture/streaming-architecture-ru.md) | — |
| Специфікація MCP driver | [specs/driver-mcp-spec.md](docs/specs/driver-mcp-spec.md) | [→](docs/specs/driver-mcp-spec-ru.md) | — |
| Специфікація діалектів A2A | [specs/SPEC-a2a-dialects-gateway-adapter.md](docs/specs/SPEC-a2a-dialects-gateway-adapter.md) | [→](docs/specs/SPEC-a2a-dialects-gateway-adapter-ru.md) | — |
| Стратегія протоколу A2A 2026 | [strategy/A2A-protocol-strategy-2026.md](docs/strategy/A2A-protocol-strategy-2026.md) · [резюме](docs/strategy/A2A-protocol-strategy-2026.summary.md) | [→](docs/strategy/A2A-protocol-strategy-2026-ru.md) | [→](docs/strategy/A2A-protocol-strategy-2026-uk.md) |
| Технічний борг | [dev/TECH_DEBT.md](docs/dev/TECH_DEBT.md) | [→](docs/dev/TECH_DEBT-ru.md) | — |
| ADR · JSON-схеми | [adr/](docs/adr/) · [schemas/](docs/schemas/) | — | — |

Проєктні специфікації, коментарі рецензування та інші робочі матеріали навмисно **не**
знаходяться в репозиторії: вони зберігаються локально в `docs/design/` і `docs/marketing/`,
обидві ігнуються через `.gitignore`.

## Ліцензія

BSL 1.1 — див. [LICENSE.txt](LICENSE.txt).

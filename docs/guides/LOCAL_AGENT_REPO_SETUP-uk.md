# Інструкції для локального agent: структура ACP-A2A adapter

> **Мова:** українська · [English version](./LOCAL_AGENT_REPO_SETUP.md) · [Русская версия](./LOCAL_AGENT_REPO_SETUP-ru.md)

## Мета

Розгорнути gateway в існуючому репозиторії, зберігаючи `adapter/` окремим Rust workspace. Наразі **не виносьте** його в окремий Git-репозиторій: межа вже виражена текою та Cargo workspace, а винесення має сенс, коли з'являться незалежні release, CI та власник.

## Вихідна тека

```text
$HOME/projects/AGENTS/ACP-A2A_gateway/adapter/
```

Працюйте лише в межах цієї директорії. Не змінюйте батьківський репозиторій без окремого завдання.

## Обов'язкова структура

```text
adapter/
├── Cargo.toml                    # корінь workspace; лише members/версії залежностей
├── Cargo.lock
├── rust-toolchain.toml
├── README.md
├── docs/
│   ├── architecture.md
│   ├── operations.md
│   └── protocol-compatibility.md
├── config/
│   └── adapter.example.yaml
├── crates/
│   ├── adapter-model/
│   ├── adapter-store-contract/
│   ├── adapter-core/
│   ├── protocol-a2a-mapper/
│   ├── protocol-acp-mapper/
│   ├── driver-stdio/
│   ├── driver-http-sse/
│   ├── memory-task-store/
│   ├── sqlite-task-store-adapter/
│   ├── postgres-task-store-adapter/
│   └── adapterd/
│       ├── src/
│       │   ├── main.rs
│       │   └── config.rs
│       └── migrations/
├── tests/
│   ├── contract/
│   ├── integration/
│   └── fixtures/
├── scripts/
│   ├── check.sh
│   └── run-local.sh
└── deploy/
    ├── docker-compose.postgres.yaml
    └── systemd/adapterd.service
```

## Правила залежностей

- `adapter-model` не залежить ні від чого, окрім базових бібліотек серіалізації/ID.
- `adapter-store-contract` залежить від `adapter-model`.
- `adapter-core` залежить лише від `adapter-model` і `adapter-store-contract`; він нічого не знає про SQL, Docker, Axum, A2A SDK чи ACP transports.
- Кожен storage-adapter залежить від `adapter-store-contract` і свого власного DB-драйвера.
- Протокольні мапера залежать від `adapter-core` та відповідної протокольної SDK, але не від конкретних storage-adapter.
- `driver-*` реалізують trait driver з `adapter-core`.
- Лише `adapterd` з'єднує config, конкретне сховище, драйвери, протокольні сервери та фонове прибирання.
- Циклічні залежності та імпорт конкретних storage/drivers до `adapter-core` заборонені.

## Ініціалізація

1. Перевірте, що встановлено стабільний Rust toolchain (`rustup show active-toolchain`).
2. У `adapter/` створіть Cargo workspace з `resolver = "2"` і перелічіть наведені вище крейти у `members`.
3. Закріпіть спільні версії залежностей через `[workspace.dependencies]`.
4. Додайте локальні path-залежності між крейтами; не публікуйте внутрішні крейти на crates.io.
5. Створіть `.gitignore`, що покриває щонайменше `/target`, `/data`, `.env`, `*.db`, `*.db-wal`, `*.db-shm`.
6. Приклад конфігурації покладіть у `config/adapter.example.yaml`; тримайте секрети лише у змінних середовища або локальному `.env`, ніколи не комітьте їх.
7. Віддайте `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` та `cargo test --workspace`.

## Режим Git

- Якщо `ACP-A2A_gateway` уже є Git-репозиторієм, тримайте `adapter/` як звичайну підтеку і коммитьте зміни до батьківського репозиторію.
- Не створюйте Git submodule і не запускайте `git init` усередині `adapter/` без рішення власника проєкту.
- Щойно adapter матиме власні release, окремий CI/CD, зовнішніх користувачів та незалежного власника, перенесіть теку в новий репозиторій, зберігши історію через `git filter-repo --path adapter/ --path-rename adapter/:`.

## Ознака виконання

Локальний agent має залишити workspace, у якому `cargo test --workspace` проходить, `adapterd` запускається з `config/adapter.example.yaml`, і директорія даних SQLite створюється локально без Docker. Docker Compose призначений лише для опціонального профілю Postgres.

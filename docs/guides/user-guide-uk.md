# Інструкція користувача — agent-connector

> **Мова:** українська · [English version](./user-guide.md) · [Русская версия](./user-guide-ru.md)

Інструкція для оператора/користувача adapterd: встановлення, налаштування,
керування сервісом і щоденна експлуатація.

## 1. Що це таке

`agent-connector` — це шар, що зводить різних агентів в єдиний життєвий
цикл задач: локальні (stdio), віддалені (HTTP/SSE) та MCP-сервери. Ззовні
демон `adapterd` говорить A2A (HTTP/JSON-RPC) та ACP (stdio); всередині —
єдине `adapter-core`, що зберігає задачі, idempotency та події.

Архітектура коротко:

```
client (A2A/ACP)
   │
   ▼
adapterd ── adapter-core ── driver-stdio / driver-http-sse / driver-mcp ── agent
   │
   └── TaskStore (memory / sqlite / postgres)
```

## 2. Встановлення

### Варіант A: через adapterctl (рекомендовано)

```bash
# з кореня репозиторію (cargo build --release теж запускається там)
sudo adapterctl install --storage sqlite --start
```

`adapterctl install` виконає:
1. збірку `adapterd` у release-режимі;
2. створення сервісного користувача (`_adapterd` / `adapterd`);
3. копіювання бінарника та запис `adapter.yaml` + `.env` у install-prefix
   (типово `/opt/agent-connector`; змінюється через `--prefix`);
4. реєстрацію сервісу: systemd unit (Linux), LaunchDaemon (macOS),
   Windows service (sc.exe);
5. з `--start` — одразу запустить його.

Профілі сховища (`--storage`):
| Значення | Що відбувається |
|---|---|
| `sqlite` | файл БД у `data/` — і нічого більше |
| `existing-postgres` | ви надаєте DSN (`--postgres-dsn`), інсталятор перевіряє `SELECT 1` |
| `managed-docker-postgres` | інсталятор сам піднімає ізольований контейнер Postgres (потребує `--confirm-docker`) |
| `external-managed` | RDS/Neon/Supabase тощо (те саме, що existing, інша назва) |

Приклад встановлення з керованим Docker Postgres:

```bash
sudo adapterctl install --storage managed-docker-postgres --confirm-docker --start
```

Приклад із власним Postgres:

```bash
sudo adapterctl install --storage existing-postgres \
  --postgres-dsn "postgres://user:pass@127.0.0.1:5432/agent" \
  --config ./adapter.yaml --start
```

### Варіант B: вручну (dev / без root)

```bash
cp config/adapter.example.yaml adapter.yaml
cargo build --release -p adapterd
./target/release/adapterd adapter.yaml
```

Секрети (DSN Postgres, bearer tokens) кладуть у `.env` поруч із конфігом:
`adapterd` сам читає `.env` з того самого каталогу при ручному запуску, а
при запуску як сервіс це роблять systemd (`EnvironmentFile=`) / launchd (через
`ADAPTERD_ENV_FILE`).

## 3. Керування сервісом

| Команда | Дія |
|---|---|
| `adapterctl start` | запустити сервіс |
| `adapterctl stop` | зупинити (реєстрацію сервісу зберігається) |
| `adapterctl restart` | перезапустити |
| `adapterctl uninstall` | видалити сервіс (конфіг/`.env` також видаляються) |
| `adapterctl uninstall --purge-data` | додатково видалити `data/` та керований Docker-volume |
| `adapterctl backup-postgres backup.sql` | pg_dump керованої Docker Postgres |
| `adapterctl upgrade-postgres postgres:17.0-alpine` | змінити образ Postgres (попередня резервна копія обов'язкова) |

Потрібен root/sudo (або адміністративні права у Windows).

## 4. Налаштування

Базовий `adapter.yaml`:

```yaml
mode: local              # local | remote

storage:
  type: sqlite           # memory | sqlite | postgres
  path: ./data/adapter.db

runtime:
  max_concurrent_tasks: 32
  cleanup_interval_seconds: 3600

auth:
  bearer_tokens:
    - token_env: ADAPTER_BEARER_TOKEN   # назва змінної середовища, а не сам токен!
      caller_id: primary-client
      allowed_scopes: []

retention:
  task_ttl_days: 7
  event_ttl_days: 7
  idempotency_ttl_hours: 24
  cleanup_batch_size: 1000

agents:
  - id: stdio-agent
    skills: [code-review]
    driver: stdio
    command: ./agent
```

### Агенти

**stdio** — локальний підпроцес, говорить UAIC/1 (один рядок JSON за раз на
stdin/stdout):

```yaml
- id: local-agent
  driver: stdio
  command: /path/to/agent
  args: ["--flag"]
  working_dir: /path/to/work
  env:
    SOME_VAR: value
```

**http-sse** — віддалений агент поверх HTTP+SSE:

```yaml
- id: remote-agent
  driver: http-sse
  endpoint: https://agent.example.com
  token_env: AGENT_TOKEN      # необов'язково
  allow_http_development: false   # true лише для http:// у dev
```

**mcp** — підключення до MCP-сервера (stdio або HTTP):

```yaml
- id: mcp-search
  driver: mcp
  mcp_transport: stdio        # stdio | http
  command: ./mcp-servers/search-server
  allowed_tools: [web_search, fetch_page]   # allowlist: які інструменти оприлюднюються
  discovery_timeout_seconds: 10
```

Важливо про MCP:
- `allowed_tools` є **обов'язковим у віддаленому режимі**. Порожній список
  дозволяє всі інструменти сервера (припустимо лише в local/dev).
- Аргументи входу перевіряються за `inputSchema` сервера перед викликом.
- Підтримувані версії протоколу MCP: 2024-11-05, 2025-03-26, 2025-06-18.

### Автентифікація

Порожня секція `auth:` вимикає автентифікацію (`AllowAllPolicy`). Щоб її
увімкнути, вкажіть назви змінних середовища з bearer tokens. Значення токена —
лише у `.env`, ніколи в `adapter.yaml`:

```yaml
auth:
  bearer_tokens:
    - token_env: ADAPTER_BEARER_TOKEN
      caller_id: primary-client
```

```bash
# .env
ADAPTER_BEARER_TOKEN=secret-token-value
```

## 5. Запуск демона

Локально (dev):

```bash
export RUST_LOG=info
cargo run -p adapterd -- adapter.yaml
```

Як сервіс — `sudo systemctl start adapterd` / `launchctl kickstart -k
system/com.agent-connector.adapterd` / `sc start adapterd`.

Стан здоров'я та готовності (A2A HTTP):
- `GET /healthz` — процес живий
- `GET /readyz` — сховище та реєстр готові

## 6. Робота із задачами (A2A)

adapterd слухає HTTP (типово `0.0.0.0:8348`, змінюється через
змінну середовища `ADAPTERD_LISTEN`). Методи JSON-RPC: `tasks/send`, `tasks/get`,
`tasks/cancel`, `session/update`, `message/send` — згідно зі специфікацією A2A.

Idempotency: однаковий `idempotencyKey` ніколи не створює другу задачу —
повертається наявна.

## 7. Життєвий цикл Postgres (managed Docker)

- Пароль генерується під час встановлення й живе лише в `.env`.
- Контейнер/том позначені ownership-міткою — інсталятор не чіпатиме чужий
  ресурс із такою самою назвою.
- `upgrade-postgres` завжди робить резервну копію ПЕРЕД зміною образу.
- Том **не** видаляється при `uninstall` без `--purge-data`.

## 8. Усунення негараздів

| Ознака | Що перевірити |
|---|---|
| сервіс не запускається | `journalctl -u adapterd -e` (Linux), `sudo launchctl print system/com.agent-connector.adapterd` (macOS), Event Viewer (Windows) |
| "environment variable is missing: X" | змінна не встановлена в `.env`/середовищі |
| "MCP endpoint must use https" | віддалений режим вимагає https; для dev увімкніть `allow_http_development` |
| "unknown or disallowed MCP tool" | інструмента немає в `allowed_tools` або він не оголошений сервером |
| Postgres validation failed | DSN невірний; `SELECT 1` не проходить — перевірте доступність/пароль |
| секрети не підхоплені | `.env` має лежати поруч із конфігом; як сервіс — вкажіть шлях через `ADAPTERD_ENV_FILE` (macOS) |
| no TTY available | неінтерактивне середовище: передайте `--storage` явно |

## 9. Відомі обмеження

- Гаряче оновлення skills MCP на `tools/list_changed` — реалізовано (ADR-0001 R1,
  коміт `625545b`), працює без перезавантаження агента.
- Багатотходовість MCP (`input_required`) — не підтримується (`provide_input`
  повертає помилку).
- MCP `prompts`/`resources` не відображаються у skills/context.
- Шар macOS не має ізоляції sandbox-exec (лише Unix-права доступу).

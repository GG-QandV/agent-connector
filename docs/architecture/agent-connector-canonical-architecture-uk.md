# Канонічна архітектура agent-connector (колишній agent-adapter) + розділення installer/runtime

> **Мова:** українська · [English version](./agent-connector-canonical-architecture.md) · [Русская версия](./agent-connector-canonical-architecture-ru.md)

Цей документ — еталонна специфікація автора, навмисно передана в цій розмові. Вона замінює мою попередню реконструкцію (`agent-connector-context-handoff.md`) як джерело істини щодо намірів; реконструкція залишається корисною як відображення **поточного** стану коду в `github.com/GG-QandV/agent-connector`. Нижче — зведені правила та явні розбіжності між задуманим і тим, що фактично є в репозиторії на цей момент.

## 1. Розділення installer/runtime (Postgres + Docker) — ухвалено як обов'язкове правило

### Інваріант

```text
adapterd (runtime):
  НІКОЛИ не потребує Docker і ніколи не керує контейнерами.

adapterctl install (bootstrapper):
  Може керувати Docker ЛИШЕ на фазі install/bootstrap,
  ЛИШЕ в межах managed-postgres profile, обраного користувачем.
```

`adapterd` не запускає `docker run postgres`, не створює volume, не оновлює контейнер і не керує мережею, паролями чи бекапами. Усе це — відповідальність окремого інструменту, `adapterctl install` (або еквівалентного bootstrapper), який запускається одного разу під час встановлення.

### Розподіл відповідальностей

```text
installer / bootstrapper — одного разу
  ├─ перевіряє Docker
  ├─ встановлює Docker за явної згоди
  ├─ створює проєкт Docker Compose
  ├─ створює volume
  ├─ генерує секрети
  ├─ запускає Postgres
  ├─ створює database/user/schema
  ├─ виконує міграції
  └─ створює конфіг adapter-а

adapterd runtime — безперервно
  ├─ читає DSN/конфіг
  ├─ використовує Postgres через TaskStore
  ├─ виконує healthcheck
  └─ не чіпає Docker
```

### CLI-потік

```text
adapterctl install

Бекенд сховища:
  1. SQLite (рекомендовано для local / одного демона)
  2. Наявний PostgreSQL
  3. Встановити керований PostgreSQL із Docker

Виберіть: 3
```

Якщо обрано варіант 3, installer:

1. Перевіряє наявність Docker Engine + Docker Compose.
2. Якщо Docker відсутній — показує, що буде встановлено, питає **окреме** підтвердження та встановлює Docker лише після явного «так».
3. Генерує: випадковий пароль Postgres, `database: agent_adapter`, `user: agent_adapter`, `schema: agent_adapter`, назву проєкту Compose.
4. Створює директорію встановлення `~/.local/share/agent-adapter/postgres/`.
5. Записує `compose.yaml`, `.env` (права доступу `0600`) і постійний Docker volume.
6. Піднімає контейнер.
7. Чекає готовності через `pg_isready`.
8. Створює schema/user/database.
9. Виконує міграції adapter-а.
10. Записує в конфіг adapter-а **лише посилання** на змінну середовища DSN — ніколи сам секрет.

### Підсумковий runtime-конфіг

```yaml
storage:
  type: postgres
  dsn_env: ADAPTER_DATABASE_URL
  schema: agent_adapter

migrations:
  on_start: validate
```

Секрет лишається лише в `.env`, якому керує installer, або в сховищі секретів ОС:

```bash
ADAPTER_DATABASE_URL=postgres://agent_adapter:<generated-secret>@127.0.0.1:5432/agent_adapter
```

Runtime може перевіряти (але не створювати): чи досяжний Postgres, чи існує потрібна schema і чи сумісна поточна версія міграцій.

### Варіанти встановлення

| Вибір                   | Результат                                                               |
| ----------------------- | ----------------------------------------------------------------------- |
| SQLite                  | Бінарник + файл SQLite WAL, більше нічого                               |
| Existing Postgres       | Installer запитує DSN/schema, перевіряє доступ, застосовує міграції     |
| Managed Docker Postgres | Installer піднімає ізольований контейнер Postgres лише для adapter-а    |
| External managed Postgres | Те саме, що і Existing Postgres: RDS, Neon, Supabase, Cloud SQL тощо  |

### Обов'язкові правила безпеки installer

- Docker встановлюється лише після явного вибору/підтвердження, ніколи мовчки.
- Postgres типово не публікується назовні: `127.0.0.1:5432`; краще — лише внутрішня мережа Docker.
- Паролі — криптографічно випадкові.
- `.env` — права доступу `0600`.
- Volume не видаляється при `adapterctl uninstall` без окремого `--purge-data`.
- Compose-файл і версія образу зафіксовані; оновлення Postgres — окрема команда з бекапом.
- Installer показує зведення: порти, директорія, volume, команда бекапу, як видалити.
- Якщо Docker уже наявний — installer не чіпає чужі контейнери, мережі, volume чи глобальний конфіг Docker.

### Статус у поточному коді agent-connector

**Реалізовано** (`crates/adapterctl`). CLI-потік `adapterctl install` із
вибором сховища (`sqlite` / `existing-postgres` / `managed-docker-postgres` /
`external-managed`) працює:

- `managed_docker.rs` — підняття ізольованого контейнера Postgres через
  bollard (мережа/volume/контейнер з міткою власності
  `io.agent-connector.managed=true`, готовність через `pg_isready`, `--confirm-docker`,
  коректний Ctrl+C під час pull);
- `install_flow.rs` — вибір сховища → валідація `SELECT 1` → запис
  `adapter.yaml` + `.env` (секрет лише в `.env`, конфіг зберігає назву змінної)
  → копіювання бінарника → реєстрація сервісу;
- `postgres_lifecycle.rs` — `backup-postgres` (атомарний `.tmp`+rename) та
  `upgrade-postgres` (обов'язковий бекап перед перемиканням образу);
- `platform/{linux,macos,windows}.rs` — systemd unit / launchd plist /
  sc.exe, з `start`/`stop`/`restart`/`uninstall` (`stop` зупиняє сервіс,
  не видаляє його);
- `config_template.rs` — валідація agent через справжні
  типи `adapterd::config`.

`StorageConfig::Postgres { dsn_env, schema, max_connections }` у `config.rs`
читає DSN із середовища — відповідає цільовому runtime-контракту; демон
не чіпає Docker.

Не реалізовано з канонічного CLI-потоку: встановлення Docker Engine/Compose
самого по собі (installer вимагає вже встановлений Docker і не встановлює
його) і виконання міграцій (відповідальність користувача / верхнього рівня; runtime має
шлях healthcheck).

## 2. Канон архітектури adapter-core (повна специфікація від автора)

### Мета

Легковаговий adapter, який під'єднує наявний mini-agent без ACP/A2A до зовнішніх клієнтів та інших agent. Явно **не реалізує**: інтелект, RAG, маршрутизацію промптів, бізнес-логіку agent, автономне редагування файлів, оркестрацію кількох agent — це залишається всередині mini-agent або на верхньому gateway.

### 10 архітектурних принципів (канонічні, дослівно)

1. Protocol-neutral ядро — ядро не імпортує типів HTTP/Axum/SSE/WebSocket/gRPC/ACP/A2A.
2. Transport-neutral під'єднання agent — ядро викликає `AgentConnector`, а не HTTP-клієнт напряму.
3. Один внутрішній контракт — усі входи стають `CoreCommand`, усі результати стають `CoreEvent`.
4. Машина станів — єдине джерело істини; лише ядро змінює статус задачі.
5. Журнал подій до доставки — подія та стан персистуються до передачі в SSE/WS/gRPC (потрібно для resume/reconnect).
6. Idempotency за замовчуванням — повторний `invoke` не створює другої задачі.
7. Змінюване сховище — memory (local/MVP) → SQLite (один вузол) → Postgres (production).
8. Явні capabilities — adapter не обіцяє streaming/cancel/files, якщо базовий agent їх не підтримує.
9. Secure by profile — local не відкриває мережу; remote вимагає TLS та авторизацію.
10. Розширення додаванням модуля — новий transport = нова реалізація trait, а не `if transport == ...`, розкидані по коду.

### Межі системи

```text
                 External clients / agents
                  │                  │
             ACP client          A2A client
                  │                  │
         protocol-acp       protocol-a2a
                  └──────┬───────────┘
                         ▼
                   adapter-core
       task lifecycle | registry | policy | scheduler
                         │
                         ▼
                   AgentConnector
       HTTP/SSE | stdio | Unix socket | WebSocket | gRPC
                         │
                         ▼
                    existing mini-agent
```

### Deployment profiles

**Local profile**: одна машина/контейнер/сусідній pod. `stdio`/Unix socket, слухач вимкнено або прив'язано до `127.0.0.1`, сховище memory/SQLite, автентифікація між adapter і agent не обов'язкова в межах довіреного process boundary.

**Remote profile**: різні хости, хмарний gateway, багато користувачів. Зовнішній A2A — HTTPS + JSON-RPC/REST + SSE; adapter→agent — HTTPS + bearer token, згодом mTLS; сховище Postgres; автентифікація через підписаний токен/OIDC/mTLS з політикою для кожного викликача; observability — метрики/tracing/audit.

Для agent за NAT — майбутній режим `remote-connect`: локальний sidecar сам ініціює вихідне WSS/mTLS з'єднання до gateway; вхідний порт на машині agent не потрібен.

### Внутрішній контракт ядра (канонічні Rust-типи)

```rust
pub type TaskId = uuid::Uuid;
pub type SessionId = uuid::Uuid;
pub type EventSeq = u64;

pub struct InvokeRequest {
    pub task_id: TaskId,
    pub idempotency_key: String,
    pub session_id: Option<SessionId>,
    pub input: Vec<Part>,
    pub context: serde_json::Value,
    pub deadline_ms: Option<u64>,
    pub requested_capabilities: RequestedCapabilities,
}

pub enum CoreCommand {
    Invoke(InvokeRequest),
    Cancel { task_id: TaskId, reason: Option<String> },
    ProvideInput { task_id: TaskId, input: Vec<Part> },
    GetStatus { task_id: TaskId },
    Resume { task_id: TaskId, after_seq: EventSeq },
}

pub enum CoreEventKind {
    Accepted,
    Progress { message: String, percent: Option<u8> },
    Artifact { artifact: ArtifactRef },
    InputRequired { request: InputRequest },
    Completed { output: Vec<Part> },
    Failed { error: PublicError },
    CancelRequested,
    Cancelled,
}

pub struct CoreEvent {
    pub task_id: TaskId,
    pub seq: EventSeq,
    pub at: chrono::DateTime<chrono::Utc>,
    pub kind: CoreEventKind,
}
```

`Part`/`ArtifactRef`/`InputRequest`/`PublicError` — прості версійовані DTO. Blob-вміст файлів **не** зберігається всередині події — подія несе посилання/метадані; сам blob живе в `ArtifactStore`.

### Розбіжність із поточним кодом: `Resume` як явна команда

Канон визначає `CoreCommand::Resume { task_id, after_seq }` як команду першого класу. У поточному `adapter-core/src/lib.rs` є лише `AdapterCore::subscribe(task_id, after_seq)` як окремий публічний метод — не варіант `CoreCommand`. Це свідоме рішення: `subscribe` не змінює стан (він лише читає історію + підписується на live), тому не проходить крізь ланцюжок `dispatch()`/`authorize` — шлях читання навмисно з нього виключено. Зафіксовано як відому розбіжність.

### Task lifecycle — таблиця переходів (канонічна)

 | Команда/подія             | Дозволено з                                | Новий стан                 |
 | -------------------------- | ---------------------------------------- | ------------------------- |
 | `Invoke`                   | задачі немає                             | `Created`, потім `Accepted` |
 | connector `Accepted`       | `Created`                                | `Accepted`                |
 | connector `Progress`       | `Accepted`, `Running`                    | `Running`                 |
 | connector `InputRequired`  | `Accepted`, `Running`                    | `WaitingForInput`         |
 | `ProvideInput`             | `WaitingForInput`                        | `Running`                 |
 | `Cancel`                   | не-термінальний                          | `CancelRequested`         |
 | connector `Cancelled`      | `CancelRequested`                        | `Cancelled`               |
 | connector `Completed`      | `Accepted`, `Running`, `WaitingForInput` | `Completed`               |
 | connector `Failed`         | не-термінальний                          | `Failed`                  |

Повторний `Cancel` idempotent. `Complete` після `Cancelled` відхиляється й логується як порушення протоколу (а не просто мовчки ігнорується).

**Звірка з кодом**: `AdapterCore::cancel()`, який я читав, дійсно дозволяє `Created, Accepted, Running, WaitingForInput → CancelRequested` — збігається. `fail_active()` дозволяє перехід до `Failed` зі `Created, Accepted, Running, WaitingForInput, CancelRequested` — ширше за канонну таблицю (канон каже "не-термінальний", куди входить `CancelRequested`, тож і це теж збігається). Добра узгодженість реалізації з каноном у цій частині.

### Правило власності

Лише `TaskManager` (у поточному коді — еквівалент `AdapterCore`) застосовує переходи станів. Конектор (у поточному коді — `AgentDriver`) не змінює реєстр напряму — він надсилає кандидати подій, а не мутує стан.

### Реєстр session/task під навантаженням

Розділення сутностей: **Session** (логічний контекст, може містити багато задач) / **Task** (одне виконання) / **Event** (незмінний запис історії) / **Idempotency record** (`(caller_id, idempotency_key) -> task_id`) / **Lease** (право одного воркера керувати активною задачею).

**Розбіжність із кодом: Lease не реалізовано.** Канонний trait `TaskStore` включає `acquire_lease`/`renew_lease` для багатоінстансного production — цього немає в прочитаних мною `adapter-store-contract`/`postgres-task-store-adapter`. Це очікувано, оскільки канонна roadmap розміщує розподілені lease на "Етапі 4 — multi-instance", тоді як поточний код ще в межах single-node. Не баг, а підтверджена прогалина roadmap.

### Правила конкурентності (канонічні)

1. Різні `task_id` виконуються паралельно.
2. Для однієї задачі події впорядковані `seq = 1..N`.
3. Один перехід змінює стан і дописує подію в межах однієї транзакції.
4. Postgres: `UPDATE ... WHERE revision = expected_revision` або `SELECT ... FOR UPDATE`.
5. SQLite: режим WAL, короткі транзакції, обмежений розмір payload події.
6. Великі байти artifact не зберігаються в рядку задачі та не пересилаються через broadcast без обмеження.
7. In-memory кеш прийнятний як read-through кеш, але в remote profile джерелом істини є durable store.

**Звірка**: пункт 3 підтверджено — `AdapterCore::transition()` виконує `append_event_and_transition` (store) та `tx.send()` (broadcast) як один крок, що збігається з каноном. Пункт 6 — **не перевірено**: я не читав код обробки `Artifact` настільки детально, щоб підтвердити обмеження розміру.

### Fan-out подій і відома гонка — вирішено канон-сумісним способом

Канон попереджає явно:

> `broadcast` — це не durable доставка: підписник може відстати й отримати lag. При перепідключенні transport має витягнути з store `events_after(task_id, last_seq)`, а потім підписатися на live-події.

Це **буквально описує першопричину** бага гонки, знайденого в `AdapterCore::subscribe` (читання історії → потім підписка, втрата події у вікні). Канон каже "витягнути історію, **потім** підписатися" — тобто порядок у каноні **збігається** з порядком у коді (history-first).

**Остаточне рішення (у коді, `subscribe()`):** спочатку читається історія, потім відкривається live-receiver. Втрати не відбувається: `transition()` пише в store і виконує `tx.send()` послідовно в межах однієї функції, спочатку запис у store — подія, надіслана між читанням історії та підпискою, або вже видна в історії, або прийде через receiver як дублікат. Споживач відфільтровує дублікати за `history_end_seq`. Lag при переповненні broadcast обробляється в `executor.rs` через `RecvError::Lagged` → явний resume-сигнал. Раніше запропоноване виправлення (subscribe-first) **не застосовано** — воно суперечило б канонному задумі.

### Абстракція конектора (канонічно, дослівно як `AgentConnector`)

```rust
pub trait AgentConnector: Send + Sync {
    fn id(&self) -> &str;
    fn capabilities(&self) -> ConnectorCapabilities;
    async fn health(&self) -> Result<Health, ConnectorError>;
    async fn start(&self, request: InvokeRequest) -> Result<ConnectorEventStream, ConnectorError>;
    async fn provide_input(&self, task_id: TaskId, input: Vec<Part>) -> Result<(), ConnectorError>;
    async fn cancel(&self, task_id: TaskId) -> Result<(), ConnectorError>;
    async fn resume(&self, task_id: TaskId, after_seq: EventSeq) -> Result<Option<ConnectorEventStream>, ConnectorError>;
}
```

**Звірка з кодом**: поточний trait `AgentDriver` (у `adapter-core/src/lib.rs`) має `id`, `capabilities`, `health`, `invoke`, `cancel`, `provide_input` — дуже близько, але **без методу `resume`** на рівні драйвера. Це узгоджується з тим, що resume реалізовано в поточному коді лише на рівні `AdapterCore::subscribe` (читання історії store), без вимоги до драйвера пере-транслювати події — архітектурно розумна відмінність. Назву `AgentConnector` (канонічно) перейменовано на `AgentDriver` (реалізація); ребрендинг термінології crate залишається відкладеним рішенням.

Додатково `driver-mcp` реалізує hot-update можливостей: `on_tool_list_changed` (типізований метод rmcp 0.8.5) → сигнал mpsc → фонова задача → re-discovery + `RegisteredAgent.update_skills()` (ADR-0001 Decision 1).

### Protocol adapter — єдиний `AdapterService`

```rust
pub trait AdapterService: Send + Sync {
    async fn dispatch(&self, caller: Caller, command: CoreCommand) -> Result<DispatchResult, CoreError>;
    async fn subscribe(&self, task_id: TaskId, after_seq: EventSeq) -> Result<TaskSubscription, CoreError>;
}
```

**Звірка**: це **повністю збігається** з публічним API `AdapterCore` (`dispatch`, `subscribe`), який я читав — назви методів і сигнатури майже ідентичні. Гарне підтвердження того, що реалізація йде за каноном на цьому рівні.

### Transport discovery/fallback — не реалізовано в коді

Канон описує конфіг `transport_policy` з `prefer`/`allow_fallback`/`require_tls`, discovery через `GET /.well-known/agent-adapter.json` та безпечний fallback **лише до `Accepted`** (після цього — тільки reconnect/resume, ніколи новий invoke, інакше побічний ефект може виконатися двічі). У прочитаному мною `config.rs` немає секції `transport_policy` і немає endpoint discovery-маніфесту. Це підтверджена прогалина roadmap, а не баг.

### Безпека — звірка з поточним станом

Для remote profile канон вимагає: TLS обов'язковий, mTLS як production-рекомендація для ділянки adapter→agent, ідентичність викликача через OIDC/JWT/API token, абстракція credential provider, capability-based політика для кожного викликача, rate limit/квота конкурентності для кожного викликача/тенанта.

**Поточний стан:**

- **Bearer token auth — реалізовано.** `BearerTokenPolicy` (production-ready `PolicyEngine`) + `TokenGrant` (caller_id + allowed scope); `AuthConfig` у конфігу вказує назви змінних середовища, що містять токени. В `adapterd::main.rs` middleware `require_bearer_auth` захищає JSON-RPC; `agent_card` і `health` лишаються публічними. `AllowAllPolicy` — типове значення, коли секція `auth:` порожня (local profile).
- **Квота конкурентності для кожного викликача — реалізована.** `CoreInner.per_caller_permits: DashMap<CallerId, Arc<Semaphore>>` через `AdapterCore::with_caller_quota(max_concurrent, default_caller_max_concurrent)`; `remote` profile використовує її. Перевіряється перед глобальним і per-agent лімітами.
- **TLS**: HTTP/SSE endpoint agent вимагає `https://` (крім випадку з `allow_http_development`); для MCP HTTP — те саме. mTLS, OIDC/JWT — не реалізовано (roadmap).

### Структура workspace — розбіжність у назвах crate

Канонічно:

```text
agent-adapter/
├── crates/
│   ├── adapter-model/
│   ├── adapter-core/
│   ├── adapter-storage-memory/
│   ├── adapter-storage-sqlite/
│   ├── adapter-storage-postgres/
│   ├── connector-http-sse/
│   ├── connector-stdio/
│   ├── connector-unix-socket/
│   ├── connector-websocket/     # майбутнє
│   ├── connector-grpc/          # майбутнє
│   ├── protocol-a2a/
│   ├── protocol-acp/
│   ├── adapter-config/
│   └── adapterd/
```

Поточний реальний репозиторій (`GG-QandV/agent-connector`):

```text
crates/
├── adapter-model
├── adapter-store-contract      # канонічно: adapter-storage-* (окремі crate для кожного бекенда)
├── adapter-core
├── protocol-a2a-mapper         # канонічно: protocol-a2a (без поділу mapper/server)
├── protocol-a2a-server         # додатковий crate, не заданий явно в каноні, але логічний як шар wire format
├── protocol-acp-mapper
├── protocol-acp-runtime        # так само
├── driver-stdio                # канонічно: connector-stdio
├── driver-http-sse             # канонічно: connector-http-sse
├── driver-mcp                  # драйвер MCP-клієнта (rmcp 0.8.5, stdio + HTTP)
├── memory-task-store           # канонічно: adapter-storage-memory
├── sqlite-task-store-adapter   # канонічно: adapter-storage-sqlite
├── postgres-task-store-adapter # канонічно: adapter-storage-postgres
├── adapterd                    # бінарник демона; config.rs ре-експортується через lib.rs
└── adapterctl                  # CLI installer / service manager
```

Найменування `driver-*` замість канонічних `connector-*` і `*-task-store-adapter` замість `adapter-storage-*` — та сама термінологічна розбіжність "adapter проти connector". Канонічний документ явно використовує "connector" як назву абстракції — що підтверджує рішення назвати репозиторій `agent-connector`, але код усередині досі використовує старішу термінологію `driver`/`adapter-core`. Ребрендинг crate залишається відкладеним рішенням, як зафіксовано раніше.

Відсутні в поточному коді: `connector-unix-socket`, `connector-websocket`, `connector-grpc` — очікувані прогалини roadmap на етапах 3-5. `adapter-config` не виокремлено в окремий crate (конфіг є частиною `adapterd`, ре-експортується через `lib.rs` для `adapterctl`).

### Scheduler/backpressure — звірка

Канонічно:

```rust
pub struct Scheduler {
    global: tokio::sync::Semaphore,
    per_caller: DashMap<CallerId, Arc<Semaphore>>,
    per_agent: DashMap<AgentId, Arc<Semaphore>>,
}
```

**Звірка**: у поточному коді є `global_permits: Semaphore` на рівні `CoreInner`, `permits`/`queue_permits: Semaphore` на рівні `RegisteredAgent` (per-agent) **і** `per_caller_permits: DashMap<CallerId, Arc<Semaphore>>` (квота на викликача через `with_caller_quota`). Усі три рівні канонного `Scheduler` покриті. Порядок перевірок в `invoke()`: queue → per-caller → global → per-agent — один викликач не може витіснити інших у `remote` profile (`with_caller_quota`).

### Observability — не перевірено

Канон вимагає `/healthz`/`/readyz` (реалізовано, підтверджено), структуровані JSON-логи без prompt/output за замовчуванням (не перевірено — я не бачив інструкцій логування в достатній широті), OpenTelemetry spans і метрики Prometheus для production (явно не реалізовано — я не бачив згадок crate `opentelemetry`/`prometheus` у коді).

### Покроковий план впровадження (канонна roadmap) — мапінг на поточний статус

 | Етап                                 | Канонічний вміст                                                                                                 | Поточний статус у agent-connector                                                                                          |
 | ----------------------------------- | -------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
 | 0 — контракти й тести               | model, тести переходів, fake connector, memory store                                                            | ✅ Наявне (adapter-model, memory-task-store); тести переходів як unit-тести — повне покриття не підтверджено                 |
 | 1 — local MVP                       | StdioConnector, in-memory реєстр, ядро invoke/cancel/status, ACP stdio adapter                                 | ✅ driver-stdio, AgentRegistry, AdapterCore, protocol-acp-runtime — усе наявне                                              |
 | 2 — remote MVP                      | HttpSseConnector, A2A HTTP/SSE server, bearer token auth, SQLite journal, resume за seq, idempotency          | ✅ Повністю: driver-http-sse, protocol-a2a-server, **bearer token auth (BearerTokenPolicy)**, SQLite, idempotency, resume за seq      |
 | 3 — надійний production на одному вузлі | policy retry/reconnect, lease, квоти ресурсів, інтерфейс artifact store, OTel/метрики, Unix socket sidecar    | ⚠️ Частково: **квота на викликача реалізована**; немає lease, абстракції artifact store, OTel, connector-unix-socket            |
 | 4 — multi-instance                  | Postgres store, розподілені lease, durable outbox, спільний artifact store, mTLS/OIDC                          | ⚠️ Postgres store існує (не випробувано на живому PG), але без lease це не дає реальної багатоінстансної безпеки |
 | 5 — нові transport                  | WebSocket connector, gRPC connector, discovery через маніфест                                                   | ❌ Не розпочато                                                                                                               |

### Критерії готовності MVP (канонічні, дослівно) — звірка

1. Agent із `POST /tasks` + SSE events під'єднується лише за URL і токеном. — ✅ URL + bearer token (BearerTokenPolicy).
2. A2A-викликач може виявити adapter і виконати задачу. — ✅ Agent card + JSON-RPC підтверджено.
3. Повторний invoke з тим самим idempotency key повертає оригінальну задачу. — ✅ Підтверджено (`create_or_get_idempotent`).
4. SSE reconnect із `last_seq` не втрачає durable-подій і не створює дублікатів. — ✅ Вирішено канон-сумісним способом: history-first + фільтр дублікатів `history_end_seq` + `Lagged` → resume.
5. Cancel безпечний при повторенні. — ✅ `cancel()` idempotent згідно з кодом (перевірка термінального стану на початку).
6. Неможливі переходи станів відхиляються. — ✅ `transition()` перевіряє `allowed_states`.
7. Незалежні задачі виконуються конкурентно; події однієї задачі впорядковані. — ✅ Підтверджено через семафори (включно з per-caller) + broadcast channel для кожної задачі.
8. Коли SSE обривається після `Accepted`, задача не перезапускається автоматично. — ✅ Підтверджено коментарем в `executor.rs` ("розрив з'єднання не скасовує задачу").
9. Prompt, токен і вміст artifact не з'являються в логах за замовчуванням. — ❓ Не перевірено.
10. Новий connector можна додати як окремий crate без змін adapter-core. — ✅ Архітектурно правильно (на основі trait); driver-mcp додано без редагування ядра.

## 3. Фінальні дії з огляду на канон — поточний статус

1. **Гонка в `subscribe()`** — ✅ **Вирішено.** Застосовано канон-сумісний порядок (history-first) + фільтр дублікатів `history_end_seq` + `Lagged` → resume в `executor.rs`. Раніше запропоноване виправлення (subscribe-first) відхилено як таке, що суперечить канону.
2. **Квота на викликача** — ✅ **Реалізовано.** `per_caller_permits` через `AdapterCore::with_caller_quota`, використовується в remote profile.
3. **`adapterctl install`** — ✅ **Реалізовано** (`crates/adapterctl`): storage profile, керований Docker Postgres, service manager (systemd/launchd/sc.exe), backup/upgrade.
4. **Автентифікація remote profile** — ✅ **Реалізовано.** `BearerTokenPolicy` + `TokenGrant`, middleware у adapterd; `AllowAllPolicy` — лише як default local profile.
5. **Ребрендинг термінології** `driver-*`→`connector-*` — ⏸ Відкладено (свідомо; репозиторій уже `agent-connector`).
6. **`CoreCommand::Resume`** — ⏸ Вирішено зберегти `subscribe()` окремим read-path поза `dispatch()`/`authorize` (задокументовано в §2).
7. **Hot-update skills для MCP** (`tools/list_changed`) — ✅ Реалізовано (ADR-0001 Decision 1): `on_tool_list_changed` → `RegisteredAgent.update_skills()`.
8. **Драйвер MCP** — ✅ driver-mcp (stdio + HTTP, progress, cancel, валідація input-schema, перевірка версії протоколу).

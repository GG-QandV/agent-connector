# Roadmap інтеграцій протоколів — agent-connector

> **Мова:** українська · [English version](./protocol-integrations-roadmap.md) · [Русская версия](./protocol-integrations-roadmap-ru.md)

## Мета

Додати зовнішні протоколи через ізольовані Rust крейти, не змінюючи канонічний життєвий цикл у `adapter-core`:

```text
зовнішній протокол / SDK
        │
protocol-<name>-mapper  ── DTO / семантика
        │
driver-<name>-client    ── вихідний transport (за потреби)
        │
protocol-<name>-server  ── вхідний transport (за потреби)
        │
AdapterCore ── TaskId, Caller, CoreCommand, CoreEvent, TaskSubscription
        │
стійке сховище + надійний потік / seq / after_seq
```

**Правило:** протоколи не отримують власного життєвого циклу задач, сховища чи журналу подій. Усі adapter перекладають у `CoreCommand` та з `CoreEvent`; стрімінг/відновлення йде через спільний `ReliableTaskStream`.

## SDK: перевірені точки входу

| Протокол | Rust SDK / основа | Статус для інтеграції |
|---|---|---|
| ANP | [agent-network-protocol/anp — `rust/Cargo.toml`](https://github.com/agent-network-protocol/anp/tree/master/rust) | Rust workspace знайдено; перед вбудовуванням закріпіть коміт і перевірте публічний API / ліцензію / conformance |
| ANDA | [ldclabs/anda — `Cargo.toml`](https://github.com/ldclabs/anda/blob/main/Cargo.toml) | Rust-native фреймворк; використовуйте як опційну інтеграцію, а не як заміну Core |
| ANS | [godaddy/ans-sdk-rust — `Cargo.toml`](https://github.com/godaddy/ans-sdk-rust/blob/main/Cargo.toml) | Rust SDK знайдено; використовуйте лише як клієнт ідентичності/виявлення |
| ANIP | [anip-protocol/anip](https://github.com/anip-protocol/anip) | У перевіреному корені немає Rust workspace/`Cargo.toml`; не додавайте Rust-залежність, доки не з'явиться офіційний crate або стабільний API |

Перед об'єднанням кожного SDK: закріпіть точну Git-ревізію/тег, `cargo deny`/рев'ю ліцензій, сканування секретів, conformance/interop-тести проти незалежного сервера.

---

## P0 — ANP: Agent Network Protocol

### Огляд

ANP — мережевий протокол взаємодії agent-to-agent: виявлення, обмін повідомленнями/делегування задач, узгодження можливостей і прив'язки transport. Для `agent-connector` це зовнішній одноранговий протокол у стилі A2A, а не заміна внутрішньої моделі задач.

### Цільова інтеграція

```text
ANP peer/client
  │ запит, повідомлення, можливість, потік
  ▼
crates/protocol-anp-mapper
  │ ANP DTO ↔ CoreCommand/CoreEvent
  ▼
AdapterCore
  │
crates/driver-anp-client         (вихідний ANP agent)
crates/protocol-anp-server       (вхідний ANP endpoint; опційний перший release)
```

### TODO

- [x] Створити ADR: ANP v1 scope — вхідний, вихідний чи обидва напрямки. (ADR-ANP-001; P0 = лише вихідний напрям)
- [ ] Переглянути специфікацію/SDK API, підтримувані transport, автентифікацію, ID задач, скасування, стрімінг і узгодження версій.
- [ ] Закріпити версію upstream у workspace-залежності (`git` + `rev` або опублікована версія crate); не використовувати floating-гілку.
- [x] Створити `crates/protocol-anp-profile` (DTO/валідація/mapper для `agent-connector.anp-task.v1`) без залежності від HTTP/сховища.
- [x] Визначити: запит/повідомлення ANP → `CoreCommand::Invoke`, скасування → `CoreCommand::Cancel`, вхідні дані → `CoreCommand::ProvideInput` (у `crates/protocol-anp-profile/src/mapper.rs`).
- [ ] Визначити маппінг `CoreEvent` → подія ANP; передавати стабільні `TaskId` та `seq`.
- [x] Використовувати спільний `after_seq`/`ReliableTaskStream` для перепідключень; не створювати окремої історії подій ANP. (mapper-и A2A/ACP мігровані)
- [x] Реалізувати `crates/driver-anp-client` + `crates/anp-transport` (trait + fake) як основу; підключення до бінарника за feature flag `anp` — після активації драйвера.
- [ ] Додати capability adapter: віддалені можливості ANP → `AgentDescriptor`/маршрутизація Core.
- [ ] Узгодити ідентичність: ідентичність ANP peer → `CallerId`, scope → `Caller.scopes`.
- [ ] Додати timeout, повтор, ключ idempotency, поширення скасування та таксономію помилок.
- [ ] Реалізувати interop fixture з незалежним ANP peer, а не лише mock SDK.
- [ ] Тести: invoke, дубль idempotency, cancel, input-required, розрив/відновлення потоку, відновлення після lagged, термінальна подія.
- [ ] Оновити `docs/architecture/protocol-compatibility.md` і додати `docs/specs/anp-integration.md`.

### Визначення готовності

Зовнішній ANP peer може створювати/продовжувати/скасовувати задачу; події впорядковані за `seq`, перепідключення не втрачає подій, а версія SDK і матриця сумісності закріплені.

---

## P1 — ANDA: Autonomous Networked Decentralized Agent

### Огляд

ANDA — Rust-native децентралізований фреймворк/інфраструктура для agent. Він доречний для Web3, децентралізованих реєстрів та автономних сервісів; він не повинен ставати обов'язковою gateway-основою для звичайних HTTP/A2A/ACP сценаріїв.

### Цільова інтеграція

```text
ANDA runtime / Anda Cloud
       │
crates/driver-anda-client        (вихідне виконання)
crates/protocol-anda-mapper      (опційний semantic adapter)
       │
AdapterCore
       │
опційно: міст реєстру/ідентичності
```

### TODO

- [ ] Створити ADR: конкретний кейс використання ANDA (Anda Cloud, реєстр, віддалене виконання agent, Web3-ідентичність) і виключення поза обсягом.
- [ ] Переглянути публічний Rust API `ldclabs/anda`, ліцензію, release-політику, підтримувані runtime та сумісність із поточним Rust toolchain.
- [ ] Закріпити версію SDK/фреймворку й підключати інтеграцію лише за feature `anda`.
- [ ] Створити `driver-anda-client`; відобразити `AgentDriver::invoke/cancel/provide_input` на операції Anda.
- [ ] Зберігати `TaskId` agent-connector як кореляційний ID; не приймати ID chain/runtime як канонічний ID задачі.
- [ ] Нормалізувати вихідні дані ANDA в `DriverEvent`, а потім у `CoreEvent`.
- [ ] Визначити міст ідентичності: principal/wallet/agent ID Anda → `CallerId` / `AgentId`.
- [ ] Окремо визначити політику для підписування, зберігання ключів, секретів, комісій/gas та аудиту; ключі не повинні передаватися через контекст задачі.
- [ ] Переглянути семантику фінальності/повторів: не повторювати дії з економічним ефектом без idempotency/стану транзакції.
- [ ] Додати контрактні тести для timeout, віддаленої відмови, дублювання доставки, скасування та перезапуску/відновлення.
- [ ] Додати приклад розгортання з feature flag, окремим провайдером облікових даних та observability.
- [ ] Оновити стратегічний документ: ANDA = опційний profile децентралізованого розгортання.

### Визначення готовності

ANDA agent підключається як звичайний `AgentDriver`; життєвий цикл, аудит, повтори та стрімінг керуються `AdapterCore`, а Web3-облікові дані ізольовані від спільного transport-шару.

---

## P2 — ANS: Agent Name Service

### Огляд

ANS — шар ідентичності/виявлення/реєстру: він розв'язує логічне ім'я agent у endpoint, метадані, ключі/можливості та інформацію про довіру. Це control plane, а не transport і не протокол задач.

### Цільова інтеграція

```text
ANS Registry / Rust SDK
          │ розв'язання / реєстрація / перевірка
          ▼
crates/adapter-discovery-ans
          │
AgentDescriptor + endpoint + метадані ідентичності
          ▼
маршрутизація / політика AdapterCore
```

### TODO

- [ ] Переглянути API `godaddy/ans-sdk-rust`, модель безпеки, володіння простором імен, автентифікацію, строк дії/TTL, відкликання та ліцензію.
- [ ] Закріпити точну версію SDK; підключати за feature `ans`.
- [ ] Створити `crates/adapter-discovery-ans`; не змішувати його з protocol mapper-ами.
- [ ] Відобразити записи ANS → внутрішній `AgentDescriptor`: `AgentId`, endpoint, протокол, можливості, відкритий ключ/версія/TTL.
- [ ] Додати кеш резолвера з TTL, негативним кешуванням та примусовим оновленням при відмові transport.
- [ ] Додати політику: які простори імен/якорі довіри ANS дозволені для tenant.
- [ ] Реалізовувати реєстрацію при запуску лише як явний opt-in у конфігурації; ніколи не реєструвати продакшн-agent автоматично.
- [ ] Перевіряти ідентичність endpoint/протоколу після розв'язання; запис у реєстрі — не достатня авторизація.
- [ ] Тести: закінчення TTL, відкликаний запис, ротація endpoint, збій пошуку, захист від отруєння кешу.
- [ ] Додати конфігурацію до `config/adapter.example.yaml`: URL резолвера, дозволені простори імен, TTL кешу, політика довіри.

### Визначення готовності

Core може безпечно знайти agent за логічним ID через ANS і потім передати виклик наявному A2A/ANP/HTTP-драйверу без появи будь-якої ANS-специфічної семантики задач.

---

## P2 — ANIP: Agent-Native Internet/Interface Protocol

### Огляд

ANIP — шар інтерфейсу для agent до вебсайтів/сервісів: машиночитавні дії, схеми та виявлення можливостей. Використовуйте його як зовнішній API/interface adapter, а не як заміну A2A, MCP чи внутрішнього Core.

### Обмеження щодо Rust SDK

Станом на дату перевірки офіційний корінь `anip-protocol/anip` не містить Rust workspace чи `Cargo.toml`. Тому P2 починається з інтеграції за специфікацією/conformance; власний Rust-клієнт допустимий лише після рев'ю API або появи офіційного Rust-крейту.

### Цільова інтеграція

```text
ANIP Service / специфікація
          │ REST / stdio binding
          ▼
crates/driver-anip-client        (після стабілізації API)
crates/protocol-anip-mapper      (якщо вхідні семантики задач ANIP потрібні)
          │
AdapterCore
```

### TODO

- [ ] Переглянути `SPEC.md`, `proto`, схеми, conformance-тести та підтримувані офіційні binding у `anip-protocol/anip`.
- [ ] Закріпити ADR: чи потрібен ANIP як вихідний клієнт до agent-native сервісів, вхідний фасад чи обидва режими.
- [ ] Не писати Rust SDK, доки не визначено стабільну поверхню API та ціль conformance.
- [ ] Якщо MVP потрібен до офіційного Rust SDK: реалізувати тонкий HTTP/JSON-клієнт у `driver-anip-client`, без копіювання всього SDK/protocol runtime.
- [ ] Відобразити виявлені дії ANIP у внутрішню модель можливостей skill/agent, але не виконувати дію без авторизації політикою.
- [ ] Відобразити виклики ANIP в `InvokeRequest`; забезпечити ключ idempotency, дедлайн, скасування та відображення виходу/артефактів.
- [ ] Для stateful/streaming-дій використовувати спільні `TaskId`, `seq`, `after_seq` та `ReliableTaskStream`, лише якщо binding ANIP це гарантує.
- [ ] Додати гачки OAuth/делегування від імені користувача, згоди та підтвердження для дій на запис/платежів/високого ризику.
- [ ] Додати allowlist походження, захист від SSRF, валідацію схем, rate limiting та аудит.
- [ ] Створити conformance fixtures за прикладами/контрактними тестами ANIP.
- [ ] Задокументувати межі сумісності: ANIP = інтерфейс сервісу; A2A/ANP = делегування задач між agent; MCP = інструменти/контекст.

### Визначення готовності

Agent-connector безпечно викликає дозволені дії ANIP через тонкий драйвер з enforcement політики та conformance до офіційних схем/тестів; жодних непроверених vendor-specific Rust SDK-залежностей.

---

## Спільні задачі та порядок

### Обов'язкові спільні передумови

- [ ] Завершити `ReliableTaskStream`: стійка історія + `seq` + `after_seq` + відновлення після `Lagged`/прогалини.
- [ ] Єдина таблиця маппінгу: статус/помилка/можливість протоколу ↔ `CoreCommand`, `CoreEvent`, `PublicError`, `TaskState`.
- [ ] Feature flags: `anp`, `anda`, `ans`, `anip`; типову збірку тримати без опційних SDK.
- [ ] E2E-харнес тестування з mock і незалежним upstream fixture для кожного протоколу.
- [ ] Чек-лист supply-chain: версія, ліцензія, advisories, сумісність API, стан release, рев'ю мейнтейнерів/врядування проєкту.
- [ ] Метрики: протокол, peer, task_id, seq, кількість перепідключень, затримка, термінальний стан; без секретів/PII.

### Порядок реалізації

1. **P0 ANP** — найближча інтеграція для мережевої взаємодії між agent.
2. **P1 ANDA** — лише після формулювання децентралізованого/Web3 кейсу.
3. **P2 ANS** — інтеграція виявлення/control plane, може йти паралельно з ANIP після P0.
4. **P2 ANIP** — spec-first; Rust-драйвер лише після підтвердження стабільного інтерфейсу/binding.

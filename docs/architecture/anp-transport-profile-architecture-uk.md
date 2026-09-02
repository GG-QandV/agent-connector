# Архітектура ANP Transport + Negotiated Task Profile
> **Мова:** українська · [English version](./anp-transport-profile-architecture.md)
## Рішення

ANP інтегровано як тришаровий стек:

```text
ANP transport/security
  → capability/profile negotiation
  → обраний application profile
```

`agent-connector` вбудовує та володіє `agent-connector.anp-task.v1` — application task profile над ANP. Це не діалект A2A і не замінює `AdapterCore`.

## Процес встановлення з'єднання

```text
1. Визначити піра: static URL | WNS handle | DID.
2. Визначити та перевірити DID-документ піра.
3. Прив'язати endpoint сервісу DID та авторизований ключ автентифікації.
4. Встановити захищений канал HTTPS/WSS; використовувати HTTP Message Signatures.
5. Встановити Direct E2EE, якщо того вимагають і політика, і capability піра.
6. Викликати anp.get_capabilities.
7. Викликати anp.negotiate з локально підтримуваними profile.
8. Вибрати profile найвищого пріоритету з підтримуваних обома сторонами.
9. Інстанціювати відповідну capability adapter/driver.
```

```text
AnpTransport::connect(peer)
  → VerifiedAnpPeer
  → negotiate(["agent-connector.anp-task.v1", ...])
  → NegotiatedProfile (profile_id, capabilities, negotiation_id, valid_until)
     ├── agent-connector.anp-task.v1 → повний AgentDriver
     ├── відомий зовнішній profile    → окремий mapper/adapter
     └── немає спільного task profile → лише generic direct.send
```

Результат negotiation обмежений у часі (`valid_until`, за аналогією
з ANP `negotiationId`/`validUntil`). Операції з завданнями
відхиляються після спливання результату, і потрібна renegotiation.

## Політика вибору profile

| Обраний profile | Поведінка Adapter | Гарантії |
|---|---|---|
| `agent-connector.anp-task.v1` | Увімкнути invoke/cancel/input/event stream для `AgentDriver` | Життєвий цикл завдання, надійна історія подій, `seq`, `after_seq`, resume |
| Інший підтримуваний profile | Вибрати явний mapper, зареєстрований в adapter | Лише гарантії, задокументовані цим mapper |
| Немає task profile | Надати capability повідомлень `direct.send` | Лише delivery idempotency; жодних запевнень щодо task/status/cancel/resume |
| Помилка перевірки автентичності | Відхилити з'єднання | Без fallback на неавтентифіковане з'єднання |

Жоден downgrade profile не відбувається мовчки. Обраний profile, DID піра та узгоджені capabilities логуються як redacted структуровані метані.

## `agent-connector.anp-task.v1`

### Обов'язкові повідомлення

```text
task.invoke
task.accepted
task.get_status
task.cancel
task.input_required
task.provide_input
task.progress
task.artifact
task.events
task.completed
task.failed
task.cancelled
```

Усі повідомлення — application payload, що транспортуються через ANP `direct.send` / `direct.incoming`; envelope JSON-RPC залишається ANP Core Binding.

### Обов'язкові поля envelope

```json
{
  "profile": "agent-connector.anp-task.v1",
  "task_id": "canonical adapter UUID",
  "operation_id": "ANP idempotency key",
  "message_id": "per-message UUID",
  "causation_id": "message or command that caused this event",
  "seq": 42,
  "payload": {}
}
```

- `task_id` є канонічним у межах `AdapterCore`.
- `operation_id` відображається на delivery idempotency ANP `direct.send`.
- `seq` монотонно зростає в межах завдання та зберігається надійно.
- `task.events { after_seq }` повертає всі події з `seq > after_seq`, потім живі оновлення.
- `Completed`, `Failed` і `Cancelled` — надійні термінальні події.

## Межі відповідальності

```text
ANP transport
  DID/WNS, HTTP signatures, E2EE, direct.send, direct.incoming,
  anp.get_capabilities, anp.negotiate

ANP Task Profile
  task DTO, profile schema/версія, семантика віддалених завдань,
  status/cancel/input, контракт seq та resume

AdapterCore
  локальний канонічний TaskId, авторизація, машина станів завдання,
  надійна історія CoreEvent, ReliableTaskStream, підписки downstream
```

Upstream ANP SDK надає перший шар, але не другий: у ньому немає стандартного task ID, життєвого циклу завдання, cursor-based resume потоку чи термінальних подій завдання. Тому семантика завдань існує лише після profile negotiation. [file:56]

## План модулів Rust

```text
crates/anp-transport/
  did.rs              # розв'язання DID/WNS та прив'язка endpoint
  auth.rs              # HTTP Message Signatures, хуки облікових даних
  e2ee.rs              # необов'язкова сесія Direct E2EE
  rpc.rs               # envelope запитів/сповіщень ANP JSON-RPC
  negotiate.rs         # capabilities та обраний profile

crates/protocol-anp-profile/
  profile.rs           # ProfileId, політика вибору, валідація DTO
  task_v1.rs           # wire DTO для agent-connector.anp-task.v1
  mapper.rs            # Task DTO ↔ CoreCommand/CoreEvent

a crates/driver-anp-client/
  transport_adapter.rs # абстракція AnpTransport
  task_profile.rs      # повний AgentDriver лише для обраного task profile
  messaging.rs         # fallback capability generic direct.send
```

`anp-transport` придатний до повторного вживання без семантики завдань. `driver-anp-client` відмовляє в `invoke`, доки сумісний task profile не буде узгоджено.

## Дорожня карта постачання

1. Додати ADR: архітектура Transport → Negotiation → Selected Profile.
2. Додати закріплений upstream ANP SDK та абстракцію transport, за feature `anp`.
3. Реалізувати перевірку автентичності та negotiation capabilities з локальним fixture.
4. Реалізувати `protocol-anp-profile` з локальною схемою `agent-connector.anp-task.v1` та mapper.
5. Завершити `ReliableTaskStream` у `adapter-core`.
6. Реалізувати `driver-anp-client` з урахуванням profile.
7. Додати другий пір з ANP profile agent-connector для end-to-end тестів виклику та перепідключення.
8. Зберегти інтероперабельність generic ANP пірів через fallback лише з повідомленнями.

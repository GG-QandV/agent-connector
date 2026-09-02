# Посібник користувача ANP
> **Мова:** українська · [English version](./anp-user-guide.md) · [Русская версия](./anp-user-guide-ru.md)
**Аудиторія:** оператори, які налаштовують `agent-connector` (`adapterd`) для підключення до ANP-вузла.
**Статус:** Експериментально (P0). Злито в `main` у коміті `f6330704c56b34e86593eeec13362fabb411a745`.
**За замовчуванням вимкнено** — вимагає `--features anp` під час збирання.

Повну довідку по полях і таблицю діагностики див. у [`docs/specs/anp-integration.md`](../specs/anp-integration.md) у репозиторії. Цей посібник проходить той самий матеріал покроково.

---

## 1. Що дає підтримка ANP

`adapterd` може працювати як **вихідний** клієнт до одного явно налаштованого ANP-вузла (Agent-to-Agent Networking Protocol), використовуючи узгоджений профіль `agent-connector.anp-task.v1`. Після підключення та узгодження вузол поводиться як будь-який інший драйвер агента: `invoke`, `cancel`, `provide_input` і потокове передавання/опитування подій працюють через той самий інтерфейс `AgentDriver`, що й ваші stdio-, HTTP/SSE-, MCP-, A2A- та ACP-агенти.

### Чого це **не** дає

Прочитайте перед налаштуванням — ці обмеження enforced кодом, а не тільки задокументовані:

- **Немає вхідного ANP-сервера.** `adapterd` не може приймати ANP-підключення від інших агентів. Тільки вихідні підключення.
- **Немає наскрізного шифрування.** Транспорт захищено TLS, але не E2EE. Встановлення `require_e2ee: true` у конфігу відхиляється під час старту з явною помилкою.
- **Один вузол на запис агента.** Немає багатоадресної розсилки, немає виявлення ANP-мережі. Ви налаштовуєте одну пару DID/endpoint на запис у `agents:`.
- **Немає управління ключами для продакшену.** Приватні ключі беруться зі змінної оточення. Немає ротації, інтеграції з vault або HSM.

---

## 2. Вимоги

1. **Збирання з фічею `anp`:**
   ```bash
   cargo build --release --features anp
   ```
   Якщо запустити бінарник, зібраний без цієї фічі, і в конфігу вказано `driver: anp`, `adapterd` швидко завершиться під час старту з:
   `agent {id} uses driver: anp but adapterd was built without the anp feature`

2. **ANP-вузол**, що реалізує профіль `agent-connector.anp-task.v1` (пілотне розгортання або інший екземпляр `agent-connector`).

3. **Приватний ключ Ed25519** у PEM-кодуванні (PKCS#8 `-----BEGIN PRIVATE KEY-----` або raw Ed25519 `-----BEGIN ED25519 PRIVATE KEY-----`), що зберігається у змінній оточення — ніколи у файлі конфігу.

4. **DID вузла** (для політики довіри `pinned_did`) або його key IDs методу верифікації (для `pinned_key`).

---

## 3. Покроково: налаштування вашого першого ANP-агента

### Крок 1 — Згенеруйте або отримайте ключ ідентичності

Вам потрібна пара ключів Ed25519. Якщо у вас ще немає ключа з процесу онбордингу ANP-вузла, згенеруйте його і зареєструйте публічний ключ/DID на вузлі поза каналом — `adapterd` не виконує обмін ключами або реєстрацію DID за вас.

```bash
export ANP_AGENT_PRIVATE_KEY_PEM="$(cat my-agent-key.pem)"
```

Ніколи не вставляйте PEM-вміст прямо в `adapter.yaml`. Конфіг містить тільки **ім'я** змінної оточення.

### Крок 2 — Виберіть політику довіри

| Політика довіри | Коли використовувати | Обов'язкові поля |
|---|---|---|
| `pinned_did` (за замовчуванням) | Продакшен / будь-який реальний вузол, чий DID ви знаєте | `peer_did` має бути непорожнім |
| `pinned_key` | Ви довіряєте конкретному ключу підпису незалежно від розв'язання DID | `expected_key_ids` має бути непорожнім |
| `insecure_dev` | Тільки локальне тестування | `allow_insecure_dev: true` **і** `peer_did` або `expected_key_ids` непорожні |

`insecure_dev` все ще вимагає явної очікуваної ідентичності — воно послаблює обмеження HTTPS/localhost, а не правило «повинен знати, з ким говориш」. Конфіг з `insecure_dev` і без `peer_did` і без `expected_key_ids` відхиляється під час старту.

### Крок 3 — Додайте запис агента в `config/adapter.yaml`

```yaml
agents:
  - id: anp-worker
    skills: [code-review, search]
    limits:
      max_concurrent_tasks: 4
      max_queued_tasks: 32
      max_input_bytes: 1048576
      max_event_bytes: 262144
      default_timeout_seconds: 300
    driver: anp
    endpoint: https://peer.example/rpc
    peer_did: did:wba:peer.example:agents:worker
    trust_policy: pinned_did
    expected_key_ids: []
    require_e2ee: false
    private_key_env: ANP_AGENT_PRIVATE_KEY_PEM
    connect_timeout_ms: 5000
    request_timeout_ms: 30000
    stream_idle_timeout_ms: 60000
    reconnect_attempts: 8
    allow_insecure_dev: false
```

Закоментована версія цього блоку постачається в `config/adapter.example.yaml` — скопіюйте її як відправну точку.

### Крок 4 — Перевірте перед розгортанням

```bash
cargo build --release --features anp
./target/release/adapterd --config config/adapter.yaml
```

`adapterd` перевіряє весь конфіг, включаючи всі ANP-специфічні правила, перед запуском. Якщо перевірка не пройдена, ви отримаєте конкретну, виправну помилку (див. таблицю діагностики нижче) — він ніколи не запуститься у напівналаштованому стані.

---

## 4. Довідка по полях

| Поле | Обов'язково | За замовчуванням | Примітки |
|---|---|---|---|
| `endpoint` | так | — | Має бути `https://`, якщо тільки `allow_insecure_dev: true` |
| `peer_did` | умовно | — | Обов'язково (непорожнє) при `trust_policy: pinned_did` |
| `trust_policy` | ні | `pinned_did` | `pinned_did` \| `pinned_key` \| `insecure_dev` |
| `expected_key_ids` | умовно | `[]` | Обов'язково (непорожнє) при `trust_policy: pinned_key`; також використовується для закріплення відбитка ключа на рівні драйвера при `pinned_key`/`insecure_dev` |
| `require_e2ee` | ні | `false` | Має залишатися `false` — `true` відхиляється під час перевірки конфігу |
| `private_key_env` | так | — | **Ім'я** змінної оточення, не сам ключ. Значення, що починаються з `-----BEGIN`, відхиляються |
| `connect_timeout_ms` | ні | `5000` | |
| `request_timeout_ms` | ні | `30000` | |
| `stream_idle_timeout_ms` | ні | `60000` | |
| `reconnect_attempts` | ні | `8` | Кожна спроба заново виконує перевірку ідентичності та узгодження профілю |
| `allow_insecure_dev` | ні | `false` | Має бути `true` для використання `trust_policy: insecure_dev` |

---

## 5. Розуміння станів підключення

Коли `adapterd` підключається до вашого ANP-вузла, він проходить:

1. **Перевірка ідентичності** — представлена ідентичність вузла перевіряється проти вашої `trust_policy` і закріплених значень.
2. **Узгодження профілю** — драйвер пропонує `agent-connector.anp-task.v1`.
   - **Прийнято** → драйвер переходить у `TaskProfileReady`. Доступний повний життєвий цикл задач (invoke/cancel/provide_input/events).
   - **Не прийнято** → драйвер переходить у `MessagingOnly`. Агент зареєстрований, але команди задач повертають `UnsupportedCapability` — це не помилка, це означає, що вузол (поки) не підтримує профіль задач.
   - **Узгодження повністю не вдалося** → драйвер переходить у `Failed`, і агент не реєструється.
3. **Перепідключення** — до `reconnect_attempts` спроб, кожна заново виконує кроки 1–2. Якщо узгоджений профіль не рекламує `supports_resume: true`, перепідключення починає нову сесію — очікуваний стан задач на стороні вузла не відновлюється.

---

## 6. Діагностика

| Симптом | Причина | Виправлення |
|---|---|---|
| `uses driver: anp but adapterd was built without the anp feature` | Бінарник зібрано без `--features anp` | Перезібрати з фічею |
| `ANP endpoint must use https` | `http://` без `allow_insecure_dev: true` | Використовувати `https://` або встановити dev-прапорець для локального тестування |
| `trust_policy: insecure_dev requires allow_insecure_dev: true` | Відсутній dev-прапорець | Додати `allow_insecure_dev: true` |
| `trust_policy: insecure_dev requires peer_did or expected_key_ids` | Ідентичність не налаштована навіть у dev-режимі | Встановити хоча б одне з `peer_did` / `expected_key_ids` |
| `private_key_env must be an environment variable name, not a literal key` | PEM-вміст вставлено в конфіг | У конфізі тільки ім'я змінної оточення; ключ — в оточенні |
| `ANP private key parse failed` | Недійсний PEM або непідтримуваний тип ключа | Переконатися, що змінна оточення містить валідний Ed25519 PEM (PKCS#8 або raw) |
| `trust_policy: pinned_key requires non-empty expected_key_ids` | Відсутні key IDs | Додати key IDs методу верифікації вузла |
| `trust_policy: pinned_did requires a non-empty peer_did` | Відсутній DID вузла | Встановити `peer_did` |
| `require_e2ee: true is not yet supported` | Запитано E2EE | Встановити `require_e2ee: false` — ще не реалізовано |
| `peer is not connected` | Драйвер у `Disconnected`/`Failed` | Перевірити доступність endpoint і логи |
| `task command requires agent-connector.anp-task.v1 profile` | Вузол не узгодив профіль задач | Драйвер у `MessagingOnly`; підтвердити підтримку вузлом |
| `negotiated profile expired` | TTL минув | Автоматично переузгоджується при наступному підключенні |

---

## 7. Операційні нотатки

- **Секрети ніколи не з'являються в логах.** Матеріал приватного ключа і заголовки HTTP Message Signature виключені з трасування за дизайном — перевірено в рамках P0 security sign-off.
- **Поки немає метрик.** Існують структуровані поля трасування, але немає Prometheus/OTel-лічильників, специфічних для ANP, на цьому етапі.
- **Вважайте це пілотною інтеграцією.** Враховуючи обмеження «немає E2EE / немає управління ключами для продакшену / один вузол」, не направляйте продакшен-критичні або чутливі робочі навантаження через ANP-агента, доки пізніші фази не закриють ці прогалини.

Для глибших деталей по протоколу/безпеці див. `docs/specs/anp-security-trust-policy.md` і `docs/specs/anp-p0-integration-spec.md`.
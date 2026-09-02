# Руководство пользователя ANP

> **Язык:** русский · [English version](./anp-user-guide.md) · [Українська версія](./anp-user-guide-uk.md)
**Аудитория:** операторы, настраивающие `agent-connector` (`adapterd`) для подключения к ANP-узлу.
**Статус:** Экспериментально (P0). Слито в `main` в коммите `f6330704c56b34e86593eeec13362fabb411a745`.
**По умолчанию отключено** — требует `--features anp` при сборке.

Полную справку по полям и таблицу диагностики см. в [`docs/specs/anp-integration.md`](../specs/anp-integration.md) в репозитории. Это руководство проходит тот же материал по шагам.

---

## 1. Что даёт поддержка ANP

`adapterd` может работать как **исходящий** клиент к одному явно настроенному ANP-узлу (Agent-to-Agent Networking Protocol), используя согласованный профиль `agent-connector.anp-task.v1`. После подключения и согласования узел ведёт себя как любой другой драйвер агента: `invoke`, `cancel`, `provide_input` и потоковая передача/опрос событий работают через тот же интерфейс `AgentDriver`, что и ваши stdio-, HTTP/SSE-, MCP-, A2A- и ACP-агенты.

### Чего это **не** даёт

Прочтите перед настройкой — эти ограничения enforced кодом, а не только задокументированы:

- **Нет входящего ANP-сервера.** `adapterd` не может принимать ANP-подключения от других агентов. Только исходящие подключения.
- **Нет сквозного шифрования.** Транспорт защищён TLS, но не E2EE. Установка `require_e2ee: true` в конфиге отклоняется при старте с явной ошибкой.
- **Один узел на запись агента.** Нет многоадресной рассылки, нет обнаружения ANP-сети. Вы настраиваете одну пару DID/endpoint на запись в `agents:`.
- **Нет управления ключами для продакшена.** Приватные ключи берутся из переменной окружения. Нет ротации, интеграции с vault или HSM.

---

## 2. Требования

1. **Сборка с фичей `anp`:**
   ```bash
   cargo build --release --features anp
   ```
   Если запустить бинарник, собранный без этой фичи, и в конфиге указано `driver: anp`, `adapterd` быстро завершится при старте с:
   `agent {id} uses driver: anp but adapterd was built without the anp feature`

2. **ANP-узел**, реализующий профиль `agent-connector.anp-task.v1` (пилотное развёртывание или другой экземпляр `agent-connector`).

3. **Приватный ключ Ed25519** в PEM-кодировке (PKCS#8 `-----BEGIN PRIVATE KEY-----` или raw Ed25519 `-----BEGIN ED25519 PRIVATE KEY-----`), хранящийся в переменной окружения — никогда в файле конфига.

4. **DID узла** (для политики доверия `pinned_did`) или его key IDs метода верификации (для `pinned_key`).

---

## 3. Пошагово: настройка вашего первого ANP-агента

### Шаг 1 — Сгенерируйте или получите ключ идентичности

Вам нужна пара ключей Ed25519. Если у вас ещё нет ключа из процесса онбординга ANP-узла, сгенерируйте его и зарегистрируйте публичный ключ/DID на узле вне канала — `adapterd` не выполняет обмен ключами или регистрацию DID за вас.

```bash
export ANP_AGENT_PRIVATE_KEY_PEM="$(cat my-agent-key.pem)"
```

Никогда не вставляйте PEM-содержимое прямо в `adapter.yaml`. Конфиг содержит только **имя** переменной окружения.

### Шаг 2 — Выберите политику доверия

| Политика доверия | Когда использовать | Обязательные поля |
|---|---|---|
| `pinned_did` (по умолчанию) | Продакшен / любой реальный узел, чей DID вы знаете | `peer_did` должно быть непустым |
| `pinned_key` | Вы доверяете конкретному ключу подписи независимо от разрешения DID | `expected_key_ids` должно быть непустым |
| `insecure_dev` | Только локальное тестирование | `allow_insecure_dev: true` **и** `peer_did` или `expected_key_ids` непустые |

`insecure_dev` всё ещё требует явной ожидаемой идентичности — оно ослабляет ограничение HTTPS/localhost, а не правило «должен знать, с кем говоришь」. Конфиг с `insecure_dev` и без `peer_did` и без `expected_key_ids` отклоняется при старте.

### Шаг 3 — Добавьте запись агента в `config/adapter.yaml`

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

Закомментированная версия этого блока поставляется в `config/adapter.example.yaml` — скопируйте её как отправную точку.

### Шаг 4 — Проверьте перед развёртыванием

```bash
cargo build --release --features anp
./target/release/adapterd --config config/adapter.yaml
```

`adapterd` проверяет весь конфиг, включая все ANP-специфичные правила, перед запуском. Если проверка не пройдена, вы получите конкретную, исправимую ошибку (см. таблицу диагностики ниже) — он никогда не запустится в полунастроенном состоянии.

---

## 4. Справка по полям

| Поле | Обязательно | По умолчанию | Примечания |
|---|---|---|---|
| `endpoint` | да | — | Должно быть `https://`, если только `allow_insecure_dev: true` |
| `peer_did` | условно | — | Обязательно (непустое) при `trust_policy: pinned_did` |
| `trust_policy` | нет | `pinned_did` | `pinned_did` \| `pinned_key` \| `insecure_dev` |
| `expected_key_ids` | условно | `[]` | Обязательно (непустое) при `trust_policy: pinned_key`; также используется для закрепления отпечатка ключа на уровне драйвера при `pinned_key`/`insecure_dev` |
| `require_e2ee` | нет | `false` | Должно оставаться `false` — `true` отклоняется при проверке конфига |
| `private_key_env` | да | — | **Имя** переменной окружения, не сам ключ. Значения, начинающиеся с `-----BEGIN`, отклоняются |
| `connect_timeout_ms` | нет | `5000` | |
| `request_timeout_ms` | нет | `30000` | |
| `stream_idle_timeout_ms` | нет | `60000` | |
| `reconnect_attempts` | нет | `8` | Каждая попытка заново выполняет проверку идентичности и согласование профиля |
| `allow_insecure_dev` | нет | `false` | Должно быть `true` для использования `trust_policy: insecure_dev` |

---

## 5. Понимание состояний подключения

Когда `adapterd` подключается к вашему ANP-узлу, он проходит:

1. **Проверка идентичности** — представленная идентичность узла проверяется против вашей `trust_policy` и закреплённых значений.
2. **Согласование профиля** — драйвер предлагает `agent-connector.anp-task.v1`.
   - **Принято** → драйвер переходит в `TaskProfileReady`. Доступен полный жизненный цикл задач (invoke/cancel/provide_input/events).
   - **Не принято** → драйвер переходит в `MessagingOnly`. Агент зарегистрирован, но команды задач возвращают `UnsupportedCapability` — это не ошибка, это означает, что узел (пока) не поддерживает профиль задач.
   - **Согласование полностью не удалось** → драйвер переходит в `Failed`, и агент не регистрируется.
3. **Переподключение** — до `reconnect_attempts` попыток, каждая заново выполняет шаги 1–2. Если согласованный профиль не рекламирует `supports_resume: true`, переподключение начинает новую сессию — ожидающее состояние задач на стороне узла не восстанавливается.

---

## 6. Диагностика

| Симптом | Причина | Исправление |
|---|---|---|
| `uses driver: anp but adapterd was built without the anp feature` | Бинарник собран без `--features anp` | Пересобрать с фичей |
| `ANP endpoint must use https` | `http://` без `allow_insecure_dev: true` | Использовать `https://` или установить dev-флаг для локального тестирования |
| `trust_policy: insecure_dev requires allow_insecure_dev: true` | Отсутствует dev-флаг | Добавить `allow_insecure_dev: true` |
| `trust_policy: insecure_dev requires peer_did or expected_key_ids` | Идентичность не настроена даже в dev-режиме | Установить хотя бы одно из `peer_did` / `expected_key_ids` |
| `private_key_env must be an environment variable name, not a literal key` | PEM-содержимое вставлено в конфиг | В конфиге только имя переменной окружения; ключ — в окружении |
| `ANP private key parse failed` | Недопустимый PEM или неподдерживаемый тип ключа | Убедиться, что переменная окружения содержит валидный Ed25519 PEM (PKCS#8 или raw) |
| `trust_policy: pinned_key requires non-empty expected_key_ids` | Отсутствуют key IDs | Добавить key IDs метода верификации узла |
| `trust_policy: pinned_did requires a non-empty peer_did` | Отсутствует DID узла | Установить `peer_did` |
| `require_e2ee: true is not yet supported` | Запрошено E2EE | Установить `require_e2ee: false` — ещё не реализовано |
| `peer is not connected` | Драйвер в `Disconnected`/`Failed` | Проверить доступность endpoint и логи |
| `task command requires agent-connector.anp-task.v1 profile` | Узел не согласовал профиль задач | Драйвер в `MessagingOnly`; подтвердить поддержку узлом |
| `negotiated profile expired` | TTL истёк | Автоматически пересогласуется при следующем подключении |

---

## 7. Операционные заметки

- **Секреты никогда не появляются в логах.** Материал приватного ключа и заголовки HTTP Message Signature исключены из трассировки по дизайну — проверено в рамках P0 security sign-off.
- **Пока нет метрик.** Существуют структурированные поля трассировки, но нет Prometheus/OTel-счётчиков, специфичных для ANP, на этом этапе.
- **Считайте это пилотной интеграцией.** Учитывая ограничения «нет E2EE / нет управления ключами для продакшена / один узел」, не направляйте продакшен-критичные или чувствительные рабочие нагрузки через ANP-агента, пока более поздние фазы не закроют эти пробелы.

Для более глубоких деталей по протоколу/безопасности см. `docs/specs/anp-security-trust-policy.md` и `docs/specs/anp-p0-integration-spec.md`.

# Посібник розробника ANP
> **Мова:** українська · [English version](./anp-dev-guide.md)
**Аудиторія:** інженери, які розширюють, відлагоджують або рецензують інтеграцію ANP у `agent-connector`.
**Статус:** P0 завершено, злито в `main` на коміті `f6330704c56b34e86593eeec13362fabb411a745`.

Цей посібник охоплює структуру crates, ключові типи, точки розширення та те, як запускати/розширювати тестовий набір. Для огляду конфігурації для оператора див. `docs/specs/anp-integration.md` / `anp-user-guide.md`.

---

## 1. Структура crates

```
crates/
  anp-transport/         абстракція транспорту + реальна HTTP-реалізація
    src/transport.rs     trait AnpTransport, PeerRef, VerifiedAnpPeer
    src/peer.rs          PeerIdentity, логіка зіставлення довіри
    src/capabilities.rs  розбір capabilities, детерміноване узгодження profile
    src/fake.rs          FakeAnpTransport — insecure-dev fixture для юніт-тестів
    src/real.rs          RealAnpTransport — реальний HTTP + підпис Ed25519 (feature = "anp")
    src/error.rs         AnpError / AnpResult
  protocol-anp-profile/  DTO agent-connector.anp-task.v1 + mapper CoreCommand/CoreEvent
  driver-anp-client/     реалізація AgentDriver, машина станів з'єднання
  anp-test-peer/         in-process HTTP peer fixture, який використовує real_e2e.rs
  adapterd/               підключення конфігурації (AgentTransportConfig::Anp) + побудова драйвера
```

Усе, що стосується виключно ANP поза config enum у `adapterd`, увімкнене за feature `anp` у Cargo, який **вимкнено типово** на кожному рівні (workspace `Cargo.toml`, `anp-transport`, `adapterd`).

---

## 2. Ключові абстракції

### trait `AnpTransport` (`anp-transport/src/transport.rs`)

Основний шов між логікою протоколу та wire-реалізацією. Існують дві реалізації:

- `FakeAnpTransport` — in-memory, використовують юніт/інтеграційні тести, яким не потрібен реальний сокет. Перевірки ідентичності при цьому все одно примусові (див. §4).
- `RealAnpTransport` — реальний HTTP-клієнт на основі `anp-sdk` (зафіксований коміт `aaca169c3e5b051e48875b023b60364a1dd93022`, features `jwt-pem` + `network`, свідомо **не** `mls`).

Обидві використовуються одним і тим самим кодом драйвера — `driver-anp-client` не знає, з якою саме він говорить.

### `PemKeyProvider` (`anp-transport/src/real.rs`)

```rust
pub struct PemKeyProvider { private_key: anp_sdk::PrivateKeyMaterial }

impl PemKeyProvider {
    pub fn from_pem(pem: &str) -> Result<Self, Box<dyn Error + Send + Sync>>;
}
```

Розбирає ключі Ed25519 з PEM, підтримуючи і формат PKCS#8 (34-байтовий DER зі стандартним OID-префіксом Ed25519), і сирий 32-байтовий seed. Помилки ніколи не містять самого матеріалу ключа — лише діагностику формату/довжини. Якщо додаєте підтримку іншого типу чи формату ключа, збережіть цю властивість: **жодних байтів ключа у рядках помилок, ніколи.**

### `PeerIdentity` та зіставлення довіри (`anp-transport/src/peer.rs`)

```rust
pub struct PeerIdentity { pub did: String, pub key_fingerprint: String }
```

`PeerIdentity::matches_expected` працює **строго за налаштованим полем**: порожня `expected` ідентичність не зіставляється ні з чим. Це був свідомий фікс (`465967ea`, до злиття P0) — `insecure_dev` не повинен мовчки перетворюватися на «довіряти всім». Коли чіпаєте цю логіку, зберігайте цей інваріант і додавайте регресійний тест саме для випадку порожньої ідентичності.

### `AnpTrustPolicy` (`adapterd/src/config.rs`)

```rust
pub enum AnpTrustPolicy { PinnedDid, PinnedKey, InsecureDev }
```

Відображається 1:1 на `anp_transport::TrustPolicy` під час побудови драйвера в `adapterd/src/main.rs::build_driver`. Якщо додаєте новий варіант політики, мусите оновити **три** місця синхронно:
1. enum `AnpTrustPolicy` + його правило в `Config::validate()`
2. `match` у `build_driver`, що конструює `TrustPolicy`
3. `anp_expected_key_fingerprint()` — допоміжну функцію, яка вирішує, чи `expected_key_ids` propagate як fingerprint рівня драйвера

Пропуск кроку 3 — рівно той баг, який знайшли й виправили в коміті `511f5e1`: `expected_key_fingerprint` був захардкоджений як `None`, мовчки вимикаючи key pinning для `pinned_key`. Компілятор тут не дає помилки — це ловлять лише тести. Завжди додавайте тест propagation fingerprint, коли чіпаєте цей шлях.

### Машина станів з'єднання (`driver-anp-client`)

```
Disconnected → Connecting → { TaskProfileReady | MessagingOnly | Failed }
```

- `MessagingOnly` — **окремий, валідний** майже-термінальний стан, а не помилка. Означає, що узгодження вдалося, але peer не прийняв `agent-connector.anp-task.v1`. Виклики життєвого циклу задач (`invoke`, `cancel`, `provide_input`) повертають `UnsupportedCapability`, а не загальну помилку.
- Можливості `AgentDriver`, оголошувані для з'єднання `MessagingOnly`, **не** повинні заявляти підтримку задач — це було свідоме рішення архітектора проти хибної advertisement можливостей.
- Перепідключення заново виконують перевірку ідентичності та узгодження з `Connecting`; плевка «довіряти старому handshake» не існує.

---

## 3. Правила валідації конфігурації (`adapterd/src/config.rs::Config::validate`)

Уся ANP-валідація відбувається під час завантаження конфігурації, а не під час підключення, тож некоректна конфігурація падає швидко, ще до будь-якого мережевого I/O:

```rust
// endpoint має бути https, хіба що insecure_dev + явний allow-прапорець
// insecure_dev потребує allow_insecure_dev: true
// insecure_dev потребує непорожній peer_did АБО expected_key_ids   (додано в 511f5e1)
// private_key_env відхиляє літеральний вміст "-----BEGIN"
// pinned_key потребує непорожні expected_key_ids
// pinned_did потребує непорожній peer_did
// require_e2ee: true завжди відхиляється (не реалізовано)
```

Додаючи нове правило валідації, слідуйте наявному взірцю: повертайте `ConfigError::Validation(format!("agent {} ...", agent.id))` з повідомленням, достатньо конкретним, щоб оператор міг діяти без читання вихідного коду. Додавайте і позитивний, і негативний тест у блоці `#[cfg(test)] mod tests` у тому самому файлі — як шаблон див. `insecure_dev_without_peer_did_or_key_ids_rejected`.

---

## 4. Інваріанти безпеки (не допустити їхньої регресії)

Наразі їх забезпечують тести. Якщо рефакторите сусідній код, перезапускайте конкретні тести, названі нижче, а не лише зведенку повного набору:

| Інваріант | Де забезпечується | Тест для перевірки |
|---|---|---|
| Немає літерального PEM у `private_key_env` | `config.rs::validate` | тести валідації конфігурації, `starts_with("-----BEGIN")` |
| `require_e2ee: true` завжди відхиляється | `config.rs::validate` | той самий файл |
| `insecure_dev` потребує явної ідентичності | `config.rs::validate` + `PeerIdentity::matches_expected` | тести `insecure_dev_*` у `config.rs` і `peer.rs` |
| Очікуваний key fingerprint дійсно доходить до драйвера | `main.rs::anp_expected_key_fingerprint` | `anp_driver_config_tests` у `main.rs` |
| Немає секретів/заголовків підпису в логах | `real.rs`, `main.rs` | ручний `grep -iE "BEGIN (PRIVATE|ED25519)|Signature:|Signature-Input:"` по логах тестів/запусків — наразі не автоматизовано, варто додати тест зі скрапування логів |
| Немає хибного оголошення task capability у `MessagingOnly` | машина станів `driver-anp-client` | тести машини станів драйвера |

Останній рядок (відсутність автоматичної перевірки скрапування логів) — відома прогалина; якщо берете подальшу роботу, це добре перше завдання: перетворити ручний крок sign-off із `grep` на тест, що примусово виконується в CI.

---

## 5. Тестування

```bash
# Юніт + інтеграційні тести, feature вимкнено (код config/driver, якому не потрібен anp-sdk)
cargo test --workspace

# Повний feature-gated набір
cargo test --workspace --features anp

# Реальний E2E — піднімає anp-test-peer як справжній in-process HTTP-сервер,
# перевіряє RealAnpTransport через реальний HTTP + підпис Ed25519
cargo test -p driver-anp-client --features anp --test real_e2e -- --ignored --nocapture

# Лінт (запустіть обидва варіанти — feature flag змінює trait bounds у кількох місцях)
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features anp -- -D warnings
```

### Матриця тестів `real_e2e.rs` (`crates/driver-anp-client/tests/real_e2e.rs`)

1. `real_e2e_happy_path_invoke_complete` — повний цикл invoke → accepted → progress → completed через реальний HTTP.
2. `real_e2e_identity_mismatch_rejects` — peer демонструє ідентичність, що не збігається із закріпленою expectation; з'єднання має бути відхилене, а не мовчки понижене.
3. `real_e2e_invoke_progress_then_complete` — багатокрокова задача з round trip `provide_input`.

Вони типово `#[ignore]`d (поднімають реальний сервер і працюють довше) — завжди запускайте їх явно з `--ignored` перед sign-off будь-якої зміни в `real.rs`, `peer.rs` або машині станів драйвера. Зеленого `cargo test --workspace --features anp` самого по собі **недостатньо**, щоб стверджувати коректність ANP transport — він пропускає ці тести типово.

### `anp-test-peer`

Мінімальний in-process HTTP-сервер, що реалізує рівно стільки `agent-connector.anp-task.v1`, скільки потрібно для реальних E2E-тестів. Якщо треба перевірити новий wire-level сценарій (некоректний підпис, повільна відповідь, обрив посеред потоку), розширюйте цей crate, а не мок-йте на рівні trait `AnpTransport` — так реальний шлях коду транспорту залишається під тестом.

---

## 6. Розширення інтеграції

Ймовірна робота наступних фаз, виходячи із задокументованих обмежень:

- **Вхідний ANP-сервер** — наразі повністю поза scope; знадобиться новий crate `protocol-anp-server` за зразком `protocol-a2a-server`.
- **E2EE** — `require_e2ee` уже протягнуто крізь конфігурацію і явно відхиляється; реалізація означає прибрати це відхилення й побудувати справжній шар шифрування, найімовірніше в `anp-transport`.
- **Багато peer-ів / discovery** — потребуватиме змінити `AgentTransportConfig::Anp` з одно-peer структури на щось спискове, плюс переглянути, як `adapterd` реєструє кілька ANP-агентів в одному записі конфігурації.
- **Керування ключами** — інтеграція з vault/HSM замінить `private_key_env` на змінюване джерело `KeyProvider`; trait `KeyProvider` уже існує в `real.rs` спеціально для такої заміни без чіпляння драйвера.
- **Метрики** — ANP-специфічних Prometheus/OTel counters поки немає; tracing spans існують як фундамент для побудови.

Беручися за будь-яке з цих завдань, оновіть `docs/specs/anp-integration.md` §2 («What this is not») і §7 («Known limitations») у тому самому PR — цей документ розглядається як контракт з операторами, і відставання його від реальності було свідомо позначене як ризик під час sign-off P0.

---

## 7. Довідкові документи

- `docs/specs/anp-p0-integration-spec.md` — загальна roadmap і розбивка по фазах
- `docs/specs/anp-batch2-profile-driver-spec.md` — spec profile-driver як зразок
- `docs/specs/anp-real-transport-spec.md` — spec реалізації реального транспорту
- `docs/specs/anp-phase5-release-readiness-spec.md` — DoD Phase 5 і чеклист безпеки (джерело пунктів sign-off, перевірені під час ревью PR #4 у цьому репозиторії)
- `docs/specs/anp-security-trust-policy.md` — обов'язкова семантика trust policy
- `docs/architecture/protocol-compatibility.md` — крос-протокольна матриця сумісності, деталі SDK pin

# Сумісність протоколів
> **Мова:** українська · [English version](./protocol-compatibility.md)
Agent-connector — двосторонній конвертер між **ACP** (редактор/CLI ↔ coding
agent, stdio JSON-RPC) та **A2A** (HTTP JSON-RPC + SSE) з єдиним внутрішнім
життєвим циклом задач (UAIC).

## Потоки

| Клієнт | Напрямок | Transport |
|---|---|---|
| ACP | ACP agent ↔ runtime | stdio JSON-RPC |
| A2A | runtime ↔ віддалений agent | HTTP JSON-RPC + SSE |
| UAIC | runtime ↔ agent (будь-який) | NDJSON (stdio) / HTTP+SSE |
| ANP | runtime ↔ ANP peer | HTTPS + HTTP Message Signatures |

## Семантичне відображення

- `protocol-a2a-mapper` перетворює A2A Task/Message/Artifact → `CoreCommand`,
  а `CoreEvent` → події A2A Task/Stream.
- `protocol-acp-mapper` перетворює ACP session prompt/update → `CoreCommand`,
  а `CoreEvent` → оновлення сесій ACP.
- Драйвери (`driver-stdio`, `driver-http-sse`) розмовляють UAIC/1 і повертають
  лише нормалізовані `DriverEvent`.

## UAIC/1

Єдиний контракт runtime ↔ agent: один JSON-об'єкт на рядок (stdio) або
кадри `POST`/SSE (HTTP). SDK pin і деталі —
в `design/universal-agent-adapter-module-specifications.md` (§2 UAIC).

## ANP transport

Справжній ANP transport закритий feature gate `anp` у `crates/anp-transport`.

### SDK pin

```toml
anp-sdk = { package = "anp", git = "https://github.com/agent-network-protocol/AgentConnect", rev = "aaca169c3e5b051e48875b023b60364a1dd93022", default-features = false, features = ["jwt-pem", "network"] }
```

- **Ревізія:** `aaca169c3e5b051e48875b023b60364a1dd93022` (точний 40-символьний SHA)
- **Увімкнені features:** `jwt-pem`, `network`
- **Виключені features:** `mls` (групове E2EE поза scope згідно з §4 політики безпеки)
- **Типова збірка:** feature `anp` НЕ ввімкнено — нуль нових залежностей

### Дерево залежностей (глибина 2)

```text
anp-transport v0.7.2
├── anp v0.9.4 (rev aaca169c)
│   ├── base64 v0.22.1
│   ├── bs58 v0.5.1
│   ├── chrono v0.4.45
│   ├── ed25519-dalek v2.1.1
│   ├── jsonwebtoken v9.3.1
│   ├── k256 v0.13.4
│   ├── num-bigint v0.4.8
│   ├── p256 v0.13.2
│   ├── pkcs8 v0.10.2
│   ├── rand v0.8.7
│   ├── regex v1.13.1
│   ├── reqwest v0.12.28
│   ├── ring v0.17.14
│   ├── serde v1.0.229
│   ├── serde_json v1.0.151
│   ├── serde_json_canonicalizer v0.3.2
│   ├── sha2 v0.10.9
│   ├── spki v0.7.3
│   ├── thiserror v1.0.69
│   ├── tiny_http v0.12.0
│   ├── tokio v1.53.1
│   ├── url v2.5.8
│   ├── x25519-dalek v2.0.1
│   └── zeroize v1.9.0
├── reqwest v0.12.28 (optional, feature-gated)
├── url v2.5.8 (optional, feature-gated)
└── [existing deps: async-trait, chrono, serde, serde_json, thiserror, tracing, uuid]
```

## Статус

Маппери реалізовані (семантичне DTO ↔ Core). Wire-шари реалізовані частково:

- **Сервер A2A HTTP JSON-RPC/SSE** — реалізовано (`protocol-a2a-server`:
  `build_router`, executor, card, health/auth, task_store) і підключено в
  `adapterd` (`main.rs`, `build_router`), включно з `/healthz`/`/readyz`.
- **Цикл ACP stdio JSON-RPC** — реалізовано як бібліотеку (`protocol-acp-runtime`:
  `AcpRuntime`, `codec`), але запуск окремим процесом/профілем **відкладено**
  (див. `operations.md`). ACP — легасі-ніша без розробки (стратегія §9.3),
  тому інтеграцію циклу в `adapterd` не пріоритезують.
- **ANP transport** — `RealAnpTransport` реалізовано в `crates/anp-transport/src/real.rs`
  (feature gate `anp`). Перевірку ідентичності, узгодження можливостей і підписані
  запити підключено. Підпис HTTP Message Signature — заглушка (TODO: інтегрувати
  `anp_sdk::authentication::http_signatures`).

Маппери спроєктовано так, щоб оновлення SDK змінювали лише тонкий межовий
шар, а не Core/stores/drivers.

## Стратегія dialect A2A (2026)

Протокольну стратегію для обох продуктів (gateway + adapter) задокументовано в
`docs/strategy/A2A-protocol-strategy-2026.md` (версії EN/UK/RU; `.summary.md` —
короткі викладки; єдина специфікація — `docs/specs/SPEC-a2a-dialects-gateway-adapter.md`):

1. **Основа — A2A SDK (v1.0, ProtoJSON):** `SendMessage`/`GetTask`/`CancelTask`.
2. **Fallback — A2A Spec (pre-1.0):** `message/send`/`tasks/get` — сумісність
   зі старішими клієнтами (Python `a2a-sdk` тощо).
3. **Глибокий fallback — ACP:** лише легасі-встановлення, без розробки.
4. **ANP (W3C DID)** — окрема ніша, поза scope.

Вплив на wire-шари adapter: `driver-a2a-client` отримує `wire_format: auto`
(probe dialect + кеш endpoint, пріоритет SDK); `protocol-a2a-server` — приймає
Spec на вході. Деталі та DoD у §9.2 документа стратегії.

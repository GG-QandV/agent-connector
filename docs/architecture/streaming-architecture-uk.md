# Архітектура streaming — agent-connector / ACP-A2A Gateway

> **Мова:** українська · [English version](./streaming-architecture.md) · [Русская версия](./streaming-architecture-ru.md)

## 1. Призначення

Єдина, протокол-незалежна модель доставки подій завдання (`CoreEvent`) від драйвера агента до клієнта (A2A SSE, ACP JSON-RPC, майбутні transports), що гарантує:

- відсутність втрат подій за lag, перепідключення, race та переповнення каналу;
- ідемпотентне відновлення через `seq` / `after_seq`;
- єдине джерело істини для історії завдань (надійне сховище) і живої доставки (`broadcast`).

На основі аналізу `crates/adapter-core`, `crates/protocol-a2a-mapper`, `crates/protocol-acp-mapper`, `crates/protocol-acp-runtime`, `crates/driver-http-sse` репозиторію `GG-QandV/agent-connector`. [file:51][file:53][file:54][github_mcp_direct:1][github_mcp_direct:2]

## 2. Поточна схема (as-is)

```text
Драйвер / Агент
      │
      │ CoreEvent { seq, task_id, kind }
      ▼
AdapterCore
      ├── надійна історія завдань   (SQLite / Postgres task-store)
      └── broadcast::Sender<CoreEvent>   (ємність = 256)
                    │
                    ▼
       TaskSubscription { history: Vec<CoreEvent>, receiver }
                    │
          ┌─────────┴─────────┐
          ▼                   ▼
   protocol-a2a-mapper   protocol-acp-mapper
          │                   │
          ▼                   ▼
     A2A SSE (HTTP)     ACP stdio JSON-RPC
                               │
                               ▼
                     session/update (pull, опитування)
```

Компоненти:

- **`AdapterCore`** — джерело істини для життєвого циклу завдання; зберігає надійну історію та публікує живі події через `tokio::sync::broadcast::channel(256)`.
- **`TaskSubscription`** — пара `(history, broadcast::Receiver<CoreEvent>)`, що повертається викликом `core.subscribe(task_id, after_seq)`.
- **`protocol-a2a-mapper`** — обслуговує `history` + `receiver.recv()` як єдиний `A2aTaskEventStream`, транслюючи `CoreEventKind` у `A2aStreamEvent` (`TaskStatusUpdate` / `TaskArtifactUpdate`).
- **`protocol-acp-mapper` / `protocol-acp-runtime`** — наразі реалізує лише модель **pull**: `session/update` повертає знімок історії, живий push відсутній, попри оголошені `capabilities.streaming = true`.
- **`driver-http-sse`** — вихідний (agent→adapter) transport: SSE-клієнт з `after_seq`, `Last-Event-ID`, backoff перепідключення, таймаутами, `max_event_bytes`.

## 3. Інваріанти (обов'язкові)

1. **Durable-first**: жодна термінальна чи структурна подія (`Accepted`, `InputRequired`, `Artifact`, `Completed`, `Failed`, `Cancelled`) не може бути втрачена — лише `broadcast` може «відставати», надійне сховище — ніколи.
2. **Монотонність `seq`**: клієнт ніколи не отримує подію з `seq <= after_seq`, яку він уже підтвердив.
3. **Явний Lagged, а не мовчазна втрата**: `broadcast::error::RecvError::Lagged(n)` має оброблятися через надійне підтягування, а не поширюватися вгору без відновлення. Підтверджено тестом `broadcast_overflow.rs`. [file:9]
4. **Без race між history↔receiver**: receiver має бути відкритий **до** читання історії (або до фіксації watermark), інакше можливе вікно втрати подій між двома операціями.
5. **Один записувач на transport**: для stdio (ACP) у всьому процесі є одне завдання запису — писати в stdout конкурентно з кількох паралельних задач не можна.
6. **Термінальна подія = кінець потоку**: після `Completed` / `Failed` / `Cancelled` transport-шар не перепідключається.

## 4. Цільова схема (to-be) — `ReliableTaskStream`

В `adapter-core` вводиться єдиний шар, що інкапсулює логіку відновлення одного разу, замість дублювання в кожному mapper.

```text
                     AdapterCore::subscribe(task_id, after_seq)
                                   │
                 ┌─────────────────┴─────────────────┐
                 │   1. відкрити broadcast::Receiver   │
                 │   2. читати над. історію > after_seq │
                 │   3. відсіяти події, що вже в live   │
                 │      буфер (dedupe за seq)            │
                 └─────────────────┬─────────────────┘
                                   ▼
                     ReliableTaskStream {
                         task_id,
                         after_seq,
                         pending: VecDeque<CoreEvent>,
                         receiver: broadcast::Receiver<CoreEvent>,
                     }
                                   │
                     .next() -> Option<CoreEvent>
                                   │
        ┌───────────────┬─────────┴─────────┬───────────────┐
        ▼               ▼                   ▼               ▼
   A2A SSE writer   ACP push writer   HTTP/SSE driver   (надалі: WS)
```

### 4.1 Алгоритм `ReliableTaskStream::next()`

```text
1. Якщо pending непорожній → pop_front() і повернути.
2. recv() з broadcast.
3. Ok(event):
     якщо event.seq <= after_seq → пропустити, повторити.
     якщо event.seq == after_seq + 1 → after_seq = seq; повернути подію.
     якщо event.seq > after_seq + 1 (gap) → надійне підтягування(after_seq..event.seq),
         додати подію в кінець pending, повернути першу подію підтягування.
4. Err(Lagged(_)):
     надійне підтягування(after_seq..), заповнити pending, повернути першу.
5. Err(Closed):
     повернути None (потік завершено).
6. Після доставки термінальної події (Completed/Failed/Cancelled) —
   позначити потік завершеним, подальші next() -> None.
```

### 4.2 Контракт `after_seq`

`after_seq` — єдина точка синхронізації між клієнтом і сервером: останній seq, **підтверджений клієнтом**. Усі інші transport-ідентифікатори (`Last-Event-ID`, `revision`) перетворюються на `after_seq` на transport-межі, не просочуючись у внутрішні структури.

## 5. A2A (HTTP/SSE) — контракт transport

```text
GET /v1/a2a/tasks/{task_id}/events?after_seq=N
Accept: text/event-stream

id: 42
event: task.status
data: {"taskId":"...","seq":42,"state":"working"}

id: 43
event: task.artifact
data: {"taskId":"...","seq":43,"artifact":{...}}

: keepalive

id: 47
event: task.status
data: {"taskId":"...","seq":47,"state":"completed","final":true}
```

Вимоги:

- кожен SSE-фрейм несе `id: <seq>`;
- heartbeat/коментар кожні 15–30 с проти proxy-таймаутів;
- потік закривається лише після термінального `final:true`;
- при втраті з'єднання клієнт перепідключається з `Last-Event-ID` = останній оброблений `seq`.

## 6. HTTP/SSE driver (agent → adapter, вихідний клієнт) — виправлення контракту

- `manifest` має бути `Arc<RwLock<Option<UaicManifest>>>`, а не перестворюватися в `clone_for_task()` — інакше кеш втрачається між clone у межах завдання та запущеною stream-задачею. [file:51]
- `max_event_bytes` має лічитися **на фрейм**, а не на всьому накопиченому buffer — інакше кілька малих подій в одному TCP chunk хибно спрацюють ліміт.
- backoff має скидатися після першої успішно обробленої події в новій сесії, а не монотонно рости через непов'язані збої.
- розрізняти `ConsumerClosed` (локальний receiver закрито — не перепідключатися), `TransportFailure` (мережева помилка — перепідключення з backoff) та `Terminal` (кінець завдання — зупинка назавжди).
- SSE-парсер — замінити саморобні `find_sse_boundary`/`parse_sse_frame` повним декодером з підтримкою `event:`, `retry:`, багаторядкового `data:` та рядків коментарів (`:`).

## 7. ACP — вибір моделі

Поточний стан: `capabilities.streaming = true`, але `session/update` — чистий pull/poll без push. [file:52] Модель має бути обрана явно.

### Варіант A — Pull (MVP, мінімальний ризик)

```text
session/prompt  → { sessionId, taskId }
session/update(taskId, afterSeq) → { events: [...after afterSeq...] }
```

- `capabilities.streaming = false` (чесно відображає реальність);
- `session/update` має приймати `afterSeq`, дедуплікуючи через підтягування `ReliableTaskStream` усередині runtime (Lagged прихований від клієнта);
- клієнт сам регулює частоту опитування.

### Варіант B — Push (повний streaming)

```text
session/prompt → { sessionId, taskId }
                       │
             фонова задача підписки
                       │  ReliableTaskStream::next()
                       ▼
        mpsc::Sender<JsonRpcNotification>  (одна на процес)
                       │
                       ▼
              єдине завдання запису в stdout
                       │
                       ▼
   → notification "session/update" { taskId, seq, update }
```

Обов'язкова умова: усі паралельні потоки завдань мультиплексуються через **один** канал `mpsc` до **єдиного** завдання запису, щоб уникнути перемішування рядків JSON-RPC у stdout.

## 8. Backpressure — політика за шарами

| Шар | Механізм | Поведінка при перевантаженні |
|---|---|---|
| Надійне сховище | SQLite/Postgres append-only | Ніколи не втрачає події |
| `broadcast::channel(256)` | Кільцевий buffer у пам'яті | Допускає `Lagged`, потребує надійного підтягування |
| `A2aTaskEventStream` / ACP mapper | `ReliableTaskStream` (новий шар) | Приховує `Lagged` від клієнта через відновлення |
| SSE writer (сервер → HTTP-клієнт) | Асинхронний запис у TCP | Не блокує producer нескінченно; таймаут повільного клієнта |
| `mpsc::channel(128)` (HTTP driver) | Обмежений канал | Consumer closed → зупинка, без перепідключення |
| ACP stdout writer | Обмежений `mpsc` + єдиний записувач | Backpressure на рівні черги сповіщень |

Лише `Progress` може **об'єднуватися** (проміжні відсотки можна згортати, коли клієнт помітно відстає). Об'єднання заборонене для `Accepted`, `InputRequired`, `Artifact`, `Completed`, `Failed`, `Cancelled` — ці події мають доставлятися поодиноко та повністю.

## 9. Відомі семантичні дефекти, що впливають на streaming

- `protocol-acp-mapper::map_event` підставляє `session_id = "unknown"` — це ламає кореляцію update↔session при перепідключенні. [file:53]
- `InputRequired` генерує новий `request_id = Uuid::new_v4()` при кожному маппінгу події — при повторній доставці (після Lagged/reconnect) ID буде іншим. `request_id` має бути частиною `CoreEvent`/`InputRequest`, а не генеруватися на mapper-межі. [file:53]
- `A2aMapper::send_task` / `get_task` завжди повертають `artifacts: Vec::new()` — невідповідність між відповіддю-знімком та потоком artifact-подій. [file:54]

## 10. Фінальна діаграма цільового стану

```text
                         ┌───────────────────────┐
                         │      AdapterCore        │
                         │  надійна історія + seq  │
                         │  broadcast::channel(256) │
                         └───────────┬─────────────┘
                                     │ subscribe(task_id, after_seq)
                                     ▼
                         ┌───────────────────────┐
                         │   ReliableTaskStream    │
                         │ (обробка gap/lag/dup)   │
                         └───────────┬─────────────┘
              ┌──────────────────────┼──────────────────────┐
              ▼                      ▼                      ▼
     A2A SSE endpoint        ACP push/pull runtime     driver-http-sse
     (id:, heartbeat,        (один записувач,          (Arc manifest,
      завершення за terminal)  контракт afterSeq)       ліміт за фреймом,
                                                       скидання backoff)
```

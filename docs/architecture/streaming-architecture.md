# Streaming Architecture — agent-connector / ACP-A2A Gateway

> **Language:** English · [Русская версия](./streaming-architecture-ru.md) · [Українська версія](./streaming-architecture-uk.md)

## 1. Purpose

A single, protocol-independent model for delivering task events (`CoreEvent`) from the agent driver to the client (A2A SSE, ACP JSON-RPC, future transports), guaranteeing:

- no event loss under lag, reconnect, race, and channel overflow;
- idempotent recovery via `seq` / `after_seq`;
- a single point of truth for the task history (durable store) and live delivery (`broadcast`).

Based on the analysis of `crates/adapter-core`, `crates/protocol-a2a-mapper`, `crates/protocol-acp-mapper`, `crates/protocol-acp-runtime`, `crates/driver-http-sse` of the `GG-QandV/agent-connector` repository. [file:51][file:53][file:54][github_mcp_direct:1][github_mcp_direct:2]

## 2. Current scheme (as-is)

```text
Driver / Agent
      │
      │ CoreEvent { seq, task_id, kind }
      ▼
AdapterCore
      ├── durable task history   (SQLite / Postgres task-store)
      └── broadcast::Sender<CoreEvent>   (capacity = 256)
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
                     session/update (pull, polling)
```

Components:

- **`AdapterCore`** — the source of truth for the task lifecycle; it keeps durable history and publishes live events via `tokio::sync::broadcast::channel(256)`.
- **`TaskSubscription`** — a `(history, broadcast::Receiver<CoreEvent>)` pair, returned by `core.subscribe(task_id, after_seq)`.
- **`protocol-a2a-mapper`** — serves `history` + `receiver.recv()` as a single `A2aTaskEventStream`, translating `CoreEventKind` into `A2aStreamEvent` (`TaskStatusUpdate` / `TaskArtifactUpdate`).
- **`protocol-acp-mapper` / `protocol-acp-runtime`** — currently implements only the **pull** model: `session/update` returns a history snapshot, live push is absent even though `capabilities.streaming = true` is advertised.
- **`driver-http-sse`** — the outbound (agent→adapter) transport: an SSE client with `after_seq`, `Last-Event-ID`, reconnect backoff, timeouts, `max_event_bytes`.

## 3. Invariants (must-hold)

1. **Durable-first**: no terminal or structural event (`Accepted`, `InputRequired`, `Artifact`, `Completed`, `Failed`, `Cancelled`) may be lost — only `broadcast` may "lag", the durable store never.
2. **`seq` monotonicity**: a client never receives an event with `seq <= after_seq` that it has already acknowledged.
3. **Explicit Lagged, not a silent drop**: `broadcast::error::RecvError::Lagged(n)` must be handled via durable catch-up rather than propagated upward without recovery. Confirmed by the `broadcast_overflow.rs` test. [file:9]
4. **No history↔receiver race**: the receiver must be opened **before** reading the history (or before fixing the watermark), otherwise an event-loss window between the two operations is possible.
5. **One writer per transport**: for stdio (ACP) there is one writer task for the entire process — you cannot write to stdout concurrently from several parallel tasks.
6. **Terminal event = end of stream**: after `Completed` / `Failed` / `Cancelled`, the transport layer does not reconnect.

## 4. Target scheme (to-be) — `ReliableTaskStream`

A single layer is introduced in `adapter-core` that encapsulates the recovery logic once, instead of duplicating it in every mapper.

```text
                     AdapterCore::subscribe(task_id, after_seq)
                                   │
                 ┌─────────────────┴─────────────────┐
                 │   1. open broadcast::Receiver       │
                 │   2. read durable history > after_seq│
                 │   3. filter events already in live   │
                 │      buffer (dedupe by seq)           │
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
   A2A SSE writer   ACP push writer   HTTP/SSE driver   (future: WS)
```

### 4.1 The `ReliableTaskStream::next()` algorithm

```text
1. If pending is non-empty → pop_front() and return.
2. recv() from the broadcast.
3. Ok(event):
     if event.seq <= after_seq → skip, repeat.
     if event.seq == after_seq + 1 → after_seq = seq; return the event.
     if event.seq > after_seq + 1 (gap) → durable catch-up(after_seq..event.seq),
         push event onto the back of pending, return the first catch-up event.
4. Err(Lagged(_)):
     durable catch-up(after_seq..), fill pending, return the first.
5. Err(Closed):
     return None (stream finished).
6. After delivering a terminal event (Completed/Failed/Cancelled) —
   mark the stream as finished, further next() -> None.
```

### 4.2 The `after_seq` contract

`after_seq` is the single synchronization point between client and server: the last seq **acknowledged by the client**. All other transport identifiers (`Last-Event-ID`, `revision`) are converted into `after_seq` at the transport boundary, without leaking into internal structures.

## 5. A2A (HTTP/SSE) — transport contract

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

Requirements:

- every SSE frame carries `id: <seq>`;
- heartbeat/comment every 15–30s against proxy timeouts;
- the stream closes only after the terminal `final:true`;
- on connection loss the client reconnects with `Last-Event-ID` = the last processed `seq`.

## 6. HTTP/SSE driver (agent → adapter, outbound client) — contract fixes

- `manifest` must be an `Arc<RwLock<Option<UaicManifest>>>`, not recreated in `clone_for_task()` — otherwise the cache is lost between the task-scoped clone and the spawned stream task. [file:51]
- `max_event_bytes` must be counted **per frame**, not over the whole accumulated buffer — otherwise several small events in a single TCP chunk falsely trigger the limit.
- backoff must be reset after the first successfully processed event in a new session, rather than growing monotonically across unrelated failures.
- distinguish `ConsumerClosed` (local receiver closed — do not reconnect) from `TransportFailure` (network error — reconnect with backoff) and `Terminal` (task end — stop permanently).
- SSE parser — replace the hand-rolled `find_sse_boundary`/`parse_sse_frame` with a full decoder supporting `event:`, `retry:`, multi-line `data:`, and comment lines (`:`).

## 7. ACP — model choice

Current state: `capabilities.streaming = true`, but `session/update` is a pure pull/poll without push. [file:52] One model must be chosen explicitly.

### Option A — Pull (MVP, minimal risk)

```text
session/prompt  → { sessionId, taskId }
session/update(taskId, afterSeq) → { events: [...after afterSeq...] }
```

- `capabilities.streaming = false` (honestly reflects reality);
- `session/update` must accept `afterSeq`, de-duplicating via the `ReliableTaskStream` catch-up inside the runtime (Lagged is hidden from the client);
- the client manages polling frequency on its own.

### Option B — Push (full streaming)

```text
session/prompt → { sessionId, taskId }
                       │
             background subscription task
                       │  ReliableTaskStream::next()
                       ▼
        mpsc::Sender<JsonRpcNotification>  (per-process, single)
                       │
                       ▼
              single stdout writer task
                       │
                       ▼
   → notification "session/update" { taskId, seq, update }
```

Mandatory condition: all parallel task-streams are multiplexed through **one** `mpsc` channel into a **single** writer task, in order to avoid interleaving JSON-RPC lines in stdout.

## 8. Backpressure — policy by layer

| Layer | Mechanism | Behavior under overload |
|---|---|---|
| Durable store | SQLite/Postgres append-only | Never loses events |
| `broadcast::channel(256)` | In-memory ring-buffer | Allows `Lagged`, requires durable catch-up |
| `A2aTaskEventStream` / ACP mapper | `ReliableTaskStream` (new layer) | Hides `Lagged` from the client via recovery |
| SSE writer (server → HTTP client) | Async write to TCP | Does not block the producer indefinitely; slow-client timeout |
| `mpsc::channel(128)` (HTTP driver) | Bounded channel | Consumer closed → stop, no reconnect |
| ACP stdout writer | Bounded `mpsc` + single writer | Backpressure at the notification-queue level |

Only `Progress` may be **coalesced** (intermediate percentages can be collapsed when the client is clearly lagging). Coalescing is forbidden for `Accepted`, `InputRequired`, `Artifact`, `Completed`, `Failed`, `Cancelled` — these events must be delivered one by one and in full.

## 9. Known semantic defects affecting streaming

- `protocol-acp-mapper::map_event` substitutes `session_id = "unknown"` — this breaks update↔session correlation on reconnect. [file:53]
- `InputRequired` generates a new `request_id = Uuid::new_v4()` on every event mapping — on redelivery (after Lagged/reconnect) the ID will be different. `request_id` must be part of `CoreEvent`/`InputRequest`, not generated at the mapper boundary. [file:53]
- `A2aMapper::send_task` / `get_task` always return `artifacts: Vec::new()` — an inconsistency between the snapshot response and the artifact-event stream. [file:54]

## 10. Final diagram of the target state

```text
                         ┌───────────────────────┐
                         │      AdapterCore        │
                         │  durable history + seq  │
                         │  broadcast::channel(256) │
                         └───────────┬─────────────┘
                                     │ subscribe(task_id, after_seq)
                                     ▼
                         ┌───────────────────────┐
                         │   ReliableTaskStream    │
                         │ (gap/lag/dup handling)  │
                         └───────────┬─────────────┘
              ┌──────────────────────┼──────────────────────┐
              ▼                      ▼                      ▼
     A2A SSE endpoint        ACP push/pull runtime     driver-http-sse
     (id:, heartbeat,        (single writer,           (Arc manifest,
      terminal close)         afterSeq contract)         frame-based limit,
                                                          reset backoff)
```

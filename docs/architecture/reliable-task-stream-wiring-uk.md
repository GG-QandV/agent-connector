# Підключення (wiring) `ReliableTaskStream` до `adapter-core`
> **Мова:** українська · [English version](./reliable-task-stream-wiring.md)
`crates/adapter-core/src/reliable_stream.rs` є самодостатнім: він використовує лише вже
`pub` елементи з `crates/adapter-core/src/lib.rs` (`AdapterCore::subscribe`,
`AdapterCore::history`, те, що `AdapterCore` є `Clone`, і `pub struct TaskSubscription`).
Це не потребує редагування наявного `impl`-блоку `AdapterCore`.

## Застосований wiring (виконано)

`crates/adapter-core/src/lib.rs` відкриває модуль:

```rust
mod reliable_stream;
pub use reliable_stream::{EventHistorySource, ReliableTaskStream};
```

Оба протокольні мапера мігровано на споживання `ReliableTaskStream` замість сирих
`TaskSubscription`/`broadcast::Receiver`:

- `protocol-a2a-mapper::A2aTaskEventStream` — обгортає `ReliableTaskStream`;
  `next()` повертає `Result<Option<A2aStreamEvent>, A2aMapperError>`; відкриває
  `last_seq()` для checkpoint перепідключення.
- `protocol-acp-mapper::AcpUpdateStream` — обгортає `ReliableTaskStream`;
  `next()` повертає `Result<Option<Vec<AcpSessionUpdate>>, AcpMapperError>`;
  відкриває `last_seq()`.

Trait `A2aCoreService`/`AcpCoreService` кожного мапера набув методу `history`, і локальний
adapter `HistorySource<C>` реалізує `EventHistorySource` для generic-обгортки ядра.
Відновлення після lag/gap тепер централізоване в `ReliableTaskStream`; попередня ad hoc
обробка `Err(error) => Err(error) // wire layer must re-read durable history after lag`
в обох маперах вилучена.

## Патерн міграції для викликачів

```rust
// До (пряме споживання TaskSubscription/broadcast):
let subscription = core.subscribe(task_id, after_seq).await?;
match subscription.receiver.recv().await { /* Lagged оброблявся ad hoc */ }

// Після:
let mut stream = ReliableTaskStream::subscribe(&core, task_id, after_seq).await?;
while let Some(event) = stream.next().await? {
    // event.seq строго зростає, без дублікатів, без прогалин;
    // Lagged вирішується внутрішньо через надійне наздогнання.
}
// stream.is_terminal() істинне, щойно next() повернув Ok(None).
```

Примітка: `ReliableTaskStream::subscribe` потребує конкретний `&AdapterCore`.
Generic-мапера, які абстрагують ядро за service trait, мають постачати adapter
`EventHistorySource` (див. патерн `HistorySource<C>` вище) та bound `C: 'static`.

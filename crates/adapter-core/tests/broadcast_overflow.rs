//! §3 from docs/design/concurrency_race_tests.rs: broadcast::channel(256)
//! overflow with a slow subscriber.
//!
//! Capacity 256 matches `ActiveTask.tx` in adapter-core (`broadcast::channel(256)`).
//! Invariant: overflow always yields an explicit `Lagged` with a nonzero count
//! of skipped events — silent event loss is unacceptable, since the consumer
//! (executor) must map Lagged to an explicit subscription error.

use tokio::sync::broadcast;

const CHANNEL_CAPACITY: usize = 256; // = ActiveTask.tx in adapter-core

#[tokio::test(flavor = "multi_thread")]
async fn slow_subscriber_gets_explicit_lagged_error_not_silent_drop() {
    let (tx, mut rx) = broadcast::channel::<u64>(CHANNEL_CAPACITY);

    // Producer sends events faster than rx reads them — deliberately
    // exceed capacity by 2x, without reading in parallel.
    let producer = {
        let tx = tx.clone();
        tokio::spawn(async move {
            for seq in 0..(CHANNEL_CAPACITY as u64 * 2) {
                let _ = tx.send(seq);
            }
        })
    };
    producer.await.unwrap();

    let mut got_lagged = false;
    loop {
        match rx.try_recv() {
            Ok(_) => {}
            Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                got_lagged = true;
                assert!(skipped > 0, "Lagged error must report a nonzero skip count");
                // After Lagged you can keep reading fresh events.
            }
            Err(broadcast::error::TryRecvError::Empty) => break,
            Err(broadcast::error::TryRecvError::Closed) => break,
        }
    }

    assert!(
        got_lagged,
        "producer sent 2x capacity without reader keeping up — \
         must surface Lagged, not silently truncate"
    );
}

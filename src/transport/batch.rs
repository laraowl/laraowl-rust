use super::{BATCH_BYTES, Transport};
use crate::client::Counters;
use crate::client::Message;

use super::{MAX_RECORDS, PREFIX};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::task::JoinSet;
use uuid::Uuid;
impl Transport {
    pub async fn run<F: Future<Output = Option<reqwest::Response>> + Send + 'static>(
        self,
        mut rx: mpsc::Receiver<Message>,
        counts: Arc<Counters>,
        send: impl Fn(reqwest::Request) -> F + Send + Sync + 'static,
    ) {
        let this = Arc::new(self);
        let send = Arc::new(send);
        let mut flights = JoinSet::new();
        let mut replay = tokio::time::interval(Duration::from_secs(60));
        replay.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut data = Vec::new();
        let mut count = 0u64;
        let mut deadline = tokio::time::Instant::now();
        let dispatch = |flights: &mut JoinSet<()>, mut body: Vec<u8>, n: u64| {
            body.extend_from_slice(b"]}");
            let (this, send, counts) = (this.clone(), send.clone(), counts.clone());
            flights.spawn(async move {
                let id = Uuid::new_v4().to_string();
                let result = this.deliver(&this.endpoint, &body, &id, true, &*send).await;
                if result == Some(true) {
                    counts.sent.fetch_add(n, Relaxed);
                } else {
                    if result.is_none()
                        && let Some(store) = this.pending.clone()
                        && tokio::task::spawn_blocking(move || store.save_batch(&id, &body))
                            .await
                            .unwrap_or(false)
                    {
                        return;
                    }
                    counts.dropped.fetch_add(n, Relaxed);
                }
            });
        };
        loop {
            if flights.len() >= 2 {
                flights.join_next().await;
            }
            let msg = tokio::select! {
                biased;
                _ = tokio::time::sleep_until(deadline), if count > 0 => {
                    dispatch(&mut flights, std::mem::take(&mut data), count);
                    count = 0;
                    continue;
                }
                _ = replay.tick(), if this.spool.is_some() || this.pending.is_some() => {
                    while flights.join_next().await.is_some() {}
                    this.replay(&counts,&*send).await;
                    continue;
                }
                msg = rx.recv() => msg,
            };
            match msg {
                Some(Message::Event(raw)) => {
                    counts.buffered.fetch_sub(raw.len() as u64, Relaxed);
                    if count > 0 && data.len() + raw.len() + 3 > BATCH_BYTES {
                        dispatch(&mut flights, std::mem::take(&mut data), count);
                        if flights.len() >= 2 {
                            flights.join_next().await;
                        }
                        count = 0;
                    }
                    if count == 0 {
                        deadline = tokio::time::Instant::now() + Duration::from_secs(1);
                        data.extend_from_slice(PREFIX);
                    } else {
                        data.push(b',');
                    }
                    data.extend_from_slice(&raw);
                    count += 1;
                    if count == MAX_RECORDS as u64 {
                        dispatch(&mut flights, std::mem::take(&mut data), count);
                        count = 0;
                    }
                }
                Some(Message::Flow(route, data, tx)) => {
                    let stored = if let Some(spool) = &this.spool
                        && route == "events"
                    {
                        let spool = spool.clone();
                        let value = data.clone();
                        match tokio::task::spawn_blocking(move || spool.store(&value)).await {
                            Ok(Ok(p)) => Some(p),
                            _ => {
                                let _ = tx.send(false);
                                continue;
                            }
                        }
                    } else {
                        None
                    };
                    let ok = this.flow(route, data, &*send).await;
                    if ok && let Some(path) = stored {
                        super::replay::remove(path).await;
                    }
                    let _ = tx.send(ok);
                }
                barrier => {
                    if count > 0 {
                        dispatch(&mut flights, std::mem::take(&mut data), count);
                        count = 0;
                    }
                    while flights.join_next().await.is_some() {}
                    if let Some(Message::Flush(tx)) = barrier {
                        let _ = tx.send(());
                    } else {
                        break;
                    }
                }
            }
        }
    }
}

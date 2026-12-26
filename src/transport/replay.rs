// Disk scans, JSON decoding and file operations must not block the Tokio executor.
use super::{MAX_RECORDS, Transport};
use crate::client::Counters;
use std::{path::PathBuf, sync::atomic::Ordering::Relaxed};
use tokio::task::spawn_blocking;

pub(super) async fn remove(path: PathBuf) {
    let _ = spawn_blocking(move || std::fs::remove_file(path)).await;
}
impl Transport {
    pub(super) async fn replay<F: Future<Output = Option<reqwest::Response>>>(
        &self,
        counts: &Counters,
        send: &impl Fn(reqwest::Request) -> F,
    ) {
        if let Some(store) = self.pending.clone() {
            let batches = spawn_blocking(move || store.batches())
                .await
                .unwrap_or_default();
            for (path, id) in batches {
                let Ok(Some((path, raw, n))) = spawn_blocking(move || {
                    let raw = std::fs::read(&path).ok()?;
                    let data = serde_json::from_slice::<serde_json::Value>(&raw).ok()?;
                    let n = data["records"].as_array()?.len();
                    (1..=MAX_RECORDS).contains(&n).then_some((path, raw, n))
                })
                .await
                else {
                    continue;
                };
                let Some(ok) = self.deliver(&self.endpoint, &raw, &id, true, send).await else {
                    break;
                };
                let counter = if ok { &counts.sent } else { &counts.dropped };
                counter.fetch_add(n as u64, Relaxed);
                remove(path).await;
            }
        }
        if let Some(store) = self.spool.clone() {
            let pending = spawn_blocking(move || store.pending())
                .await
                .unwrap_or_default();
            for (path, data) in pending {
                if !self.flow("events", data, send).await {
                    break;
                }
                remove(path).await;
            }
        }
    }
}

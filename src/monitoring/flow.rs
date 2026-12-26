use crate::Client;
use crate::client::Message;

use serde_json::Value;
use serde_json::json;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use tokio::sync::oneshot;

/// Store the original transition in an application outbox until acknowledged.
pub struct FlowEvent<'a> {
    pub run_id: &'a str,
    pub event_id: &'a str,
    pub step: &'a str,
    pub trace_id: Option<&'a str>,
    pub occurred_ms: u64,
    pub attempt: u32,
}

pub(crate) fn valid(value: &str, max: usize, service: bool) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || b"._-".contains(&b)
                || (!service && (b.is_ascii_uppercase() || b == b':'))
        })
}

impl Client {
    pub async fn flow(&self, event: FlowEvent<'_>) -> Result<(), &'static str> {
        if !valid(event.run_id, 96, false)
            || !valid(event.event_id, 96, false)
            || event.occurred_ms == 0
            || !(1..=100000).contains(&event.attempt)
            || !matches!(
                event.step,
                "started" | "paid" | "queued" | "prepared" | "delivered" | "failed"
            )
            || event.trace_id.is_some_and(|s| {
                s.len() != 32
                    || s.trim_matches('0').is_empty()
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
        {
            return Err("Invalid flow event");
        }
        let mut data = json!({"definition":"fulfilment","version":1,"run_id":event.run_id,"event_id":event.event_id,"step":event.step,"occurred_ms":event.occurred_ms,"attempt":event.attempt});
        if let Some(trace) = event.trace_id {
            data["trace_id"] = json!(trace);
        }
        if let Some(deploy) = self.0.release["deploy"]
            .as_str()
            .filter(|v| valid(v, 128, false))
        {
            data["release"] = json!(deploy);
        }
        self.send_flow("events", data).await
    }
    pub async fn flow_health(&self, healthy: bool) -> Result<(), &'static str> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.send_flow("health", json!({"healthy":healthy,"occurred_ms":now}))
            .await
    }
    async fn send_flow(&self, route: &'static str, mut data: Value) -> Result<(), &'static str> {
        if !valid(&self.0.service, 80, true) || !valid(&self.0.environment, 64, true) {
            return Err("Invalid flow service or environment");
        }
        data["environment"] = json!(self.0.environment);
        data["service"] = json!(self.0.service);
        let (tx, rx) = oneshot::channel();
        self.0
            .queue
            .try_send(Message::Flow(route, data, tx))
            .map_err(|_| "Flow queue unavailable")?;
        if rx.await.unwrap_or(false) {
            Ok(())
        } else {
            Err("Flow not acknowledged")
        }
    }
}

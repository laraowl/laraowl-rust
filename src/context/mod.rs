use crate::Client;
use serde_json::Value;
use serde_json::json;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use uuid::Uuid;
pub(crate) mod release;
pub(crate) mod system;
#[derive(Clone)]
pub(crate) struct Scope {
    pub(crate) client: Client,
    pub(crate) trace: String,
    pub(crate) span: String,
    pub(crate) upstream: Option<String>,
}
impl Scope {
    pub(crate) fn event(&self, kind: &str, at: SystemTime) -> Value {
        let cfg = &self.client.0;
        let time = at.duration_since(UNIX_EPOCH).unwrap_or_default();
        let mut event = json!({
            "t": kind, "v": 1, "event_id": Uuid::new_v4().to_string(),
            "event_ns": time.as_nanos() as u64, "timestamp": time.as_secs_f64(),
            "service_name": cfg.service, "sdk": "laraowl-rust",
            "runtime":"rust","runtime_version":env!("OWL_RUSTC_VERSION"),"laravel_version":laravel::VERSION,
            "trace_id": self.trace, "span": self.span
        });
        if let Some(name) = &cfg.server {
            event["server"] = json!(name);
        }
        if !cfg.environment.is_empty() {
            event["environment"] = json!(cfg.environment)
        }
        if let Some(fields) = cfg.release.as_object() {
            for (k, v) in fields {
                event[k] = v.clone();
            }
        }
        if let Some(id) = &self.upstream {
            event["parent_span"] = json!(id)
        }
        event
    }
}

pub(crate) fn extend(base: &mut Value, fields: Value) {
    if let (Value::Object(map), Value::Object(extra)) = (base, fields) {
        map.extend(extra)
    }
}

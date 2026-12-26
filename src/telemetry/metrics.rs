use crate::context::Scope;
use crate::diagnostics;
use serde_json::Value;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::env;
use std::time::Instant;
use std::{collections::HashMap, sync::Mutex, time::Duration};

pub(crate) fn users_enabled() -> bool {
    diagnostics::enabled("LARAOWL_CAPTURE_USER") && diagnostics::enabled("LARAOWL_CAPTURE_USER_ID")
}
fn ignored(kind: &str) -> bool {
    let key = match kind {
        "query" => "QUERIES",
        "cache-event" => "CACHE",
        "mail" => "MAIL",
        "notification" => "NOTIFICATIONS",
        "outgoing-request" => "OUTGOING",
        "user" => return !users_enabled(),
        _ => return false,
    };
    diagnostics::enabled(&format!("LARAOWL_IGNORE_{key}"))
}
pub(crate) fn sample(e: &Value) -> bool {
    let kind = e["t"].as_str().unwrap_or_default();
    if ignored(kind) {
        return false;
    }
    let key = match kind {
        "request" => {
            if diagnostics::enabled("LARAOWL_KEEP_HTTP_ERRORS")
                && e["status_code"].as_u64().unwrap_or_default() >= 400
            {
                return true;
            }
            if let Some(ms) = env::var("LARAOWL_KEEP_SLOW_MS")
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                && ms > 0
                && e["duration"].as_u64().unwrap_or_default() >= ms.saturating_mul(1000)
            {
                return true;
            }
            "REQUESTS"
        }
        "exception" => "EXCEPTIONS",
        "command" => "COMMANDS",
        "scheduled-task" => "TASKS",
        _ => return true,
    };
    let Some(rate) = env::var(format!("LARAOWL_SAMPLE_{key}"))
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|n| (0.0..1.0).contains(n))
    else {
        return true;
    };
    let digest = Sha256::digest(e["trace_id"].as_str().unwrap_or_default().as_bytes());
    f64::from(u32::from_be_bytes(digest[..4].try_into().unwrap())) < rate * 4294967296.0
}
pub(crate) type Counts = HashMap<&'static str, u64>;
pub(crate) fn count(counts: &mut Counts, kind: &str) {
    if ignored(kind) {
        return;
    }
    let key = match kind {
        "query" => "queries",
        "queued-job" => "jobs_queued",
        "notification" => "notifications",
        "mail" => "mail",
        "cache-event" => "cache_events",
        "outgoing-request" => "outgoing_requests",
        "log" => "logs",
        "exception" => "exceptions",
        "custom-event" => "custom_events",
        _ => return,
    };
    *counts.entry(key).or_default() += 1;
}
#[derive(Default)]
pub(crate) struct Metrics(Mutex<HashMap<String, (Instant, Counts)>>);
impl Metrics {
    pub(crate) fn merge(&self, scope: &Scope, event: &mut Value, mut counts: Counts) {
        let mut pending = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let ttl = Duration::from_secs(300);
        if let Some((at, values)) = pending.remove(&format!("{}{}", scope.trace, scope.span))
            && at.elapsed() < ttl
        {
            for (k, n) in values {
                *counts.entry(k).or_default() += n;
            }
        }
        let kind = event["t"].as_str().unwrap_or_default();
        if matches!(
            kind,
            "request" | "command" | "job-attempt" | "scheduled-task"
        ) {
            for (k, n) in counts {
                event[k] = json!(n)
            }
            return;
        }
        count(&mut counts, kind);
        let Some(parent) = scope.upstream.as_ref() else {
            return;
        };
        if counts.is_empty() {
            return;
        }
        if pending.len() >= 4096 {
            pending.retain(|_, (at, _)| at.elapsed() < ttl);
            if pending.len() >= 4096 {
                return;
            }
        }
        let (_, values) = pending
            .entry(format!("{}{parent}", scope.trace))
            .or_insert_with(|| (Instant::now(), Counts::new()));
        for (k, n) in counts {
            *values.entry(k).or_default() += n;
        }
    }
}
pub(crate) fn sql(text: &str) -> bool {
    diagnostics::enabled("LARAOWL_CAPTURE_SQL")
        && text.len() <= 512
        && !diagnostics::sensitive(text)
        && !text.contains("--")
        && !text.contains("/*")
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.,()*? =:<>!+/-".contains(&b))
        && !text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        && matches!(
            text.split_once(' ')
                .map(|(v, _)| v.to_ascii_lowercase())
                .as_deref(),
            Some("select" | "insert" | "delete" | "update" | "with" | "replace")
        )
}

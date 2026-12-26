use crate::diagnostics;
use crate::monitoring::flow;
use serde_json::Value;
use serde_json::json;
use std::env;
use std::time::Duration;

pub(crate) fn enabled() -> bool {
    !env::var("LARAOWL_ENABLED")
        .is_ok_and(|s| s.trim() == "0" || s.trim().eq_ignore_ascii_case("false"))
}

pub(crate) fn limits() -> (usize, Duration) {
    let capacity = env::var("LARAOWL_INGEST_BUFFER")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|n| (1..=65536).contains(n))
        .unwrap_or(5000);
    let seconds = env::var("LARAOWL_INGEST_TIMEOUT")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|n| (0.01..=60.0).contains(n))
        .unwrap_or(5.0);
    (capacity, Duration::from_secs_f64(seconds))
}

pub(crate) fn listed(key: &str, name: &str) -> bool {
    env::var(key).is_ok_and(|s| s.split(',').any(|v| v.trim().eq_ignore_ascii_case(name)))
}
pub(crate) fn allowed(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && flow::valid(name, 40, false)
        && !diagnostics::sensitive(name)
        && !listed("LARAOWL_REDACT_FIELDS", name)
        && env::var("LARAOWL_PAYLOAD_FIELDS").is_ok_and(|s| s.split(',').any(|k| k.trim() == name))
}

pub(crate) fn scalar(text: &str) -> Option<Value> {
    match text {
        "true" | "false" => Some(json!(text == "true")),
        _ => text
            .parse::<i64>()
            .ok()
            .filter(|n| n.unsigned_abs() < 1_000_000_000)
            .map(Value::from),
    }
}

pub(crate) fn query(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > 4096 || !diagnostics::enabled("LARAOWL_CAPTURE_QUERY_STRING") {
        return None;
    }
    let mut params = std::collections::BTreeMap::new();
    for pair in raw.split('&') {
        let Some((key, v)) = pair.split_once('=') else {
            continue;
        };
        if allowed(key) {
            let entry = params.entry(key);
            if matches!(entry, std::collections::btree_map::Entry::Occupied(_)) {
                return None;
            }
            entry.or_insert(scalar(v));
        }
    }
    let pairs = params
        .into_iter()
        .filter_map(|(k, v)| Some(format!("{k}={}", v?)))
        .take(16)
        .collect::<Vec<_>>()
        .join("&");
    (!pairs.is_empty() && pairs.len() <= 512).then_some(pairs)
}

pub(crate) fn apply_query(event: &mut Value, raw: &str) {
    if let Some(q) = query(raw)
        && let Some(route) = event["route_path"].as_str()
    {
        event["url"] = json!(format!("{route}?{q}"));
    }
}

#[test]
#[ignore = "run with explicit environment"]
fn privacy_settings() {
    assert!(!enabled());
    assert_eq!(limits(), (37, Duration::from_millis(750)));
    assert_eq!(
        query("page=4&pin=7&token=12&quantity=secret&debug=1").as_deref(),
        Some("page=4")
    );
    assert!(listed("LARAOWL_REDACT_HEADERS", "accept"));
    let mut data = json!({"t":"request","payload":{"quantity":8,"pin":7,"token":2}});
    diagnostics::prepare(&mut data);
    assert_eq!(data["payload"], json!({"quantity":8}));
    let client = crate::Client::new(crate::Config::from_env()).unwrap();
    client.enqueue(data);
    assert_eq!(client.stats().dropped, 0);
    client.flush_blocking(Duration::from_secs(1)).unwrap();
}

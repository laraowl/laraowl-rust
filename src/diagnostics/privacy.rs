use crate::settings;
use serde_json::Value;
use serde_json::json;
use std::env;
pub(crate) fn enabled(key: &str) -> bool {
    match env::var(key) {
        Ok(value) => value.trim() == "1" || value.trim().eq_ignore_ascii_case("true"),
        Err(env::VarError::NotUnicode(_)) => false,
        Err(env::VarError::NotPresent) => matches!(
            key,
            "LARAOWL_CAPTURE_STACK"
                | "LARAOWL_CAPTURE_EXCEPTION_MESSAGES"
                | "LARAOWL_CAPTURE_LOG_MESSAGES"
                | "LARAOWL_CAPTURE_USER"
                | "LARAOWL_CAPTURE_USER_ID"
                | "LARAOWL_CAPTURE_USER_NAME"
                | "LARAOWL_CAPTURE_USER_EMAIL"
                | "LARAOWL_CAPTURE_IP"
                | "LARAOWL_CAPTURE_CONTEXT"
                | "LARAOWL_CAPTURE_QUERY_STRING"
                | "LARAOWL_CAPTURE_HEADERS"
                | "LARAOWL_CAPTURE_PAYLOAD"
                | "LARAOWL_CAPTURE_SQL"
        ),
    }
}

pub(crate) fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase().replace(['-', '_', ' '], "");
    [
        "password",
        "passwd",
        "secret",
        "authorization",
        "token",
        "cookie",
        "apikey",
        "privatekey",
        "bearer",
        "session",
        "creditcard",
        "email",
        "phone",
        "credential",
        "signature",
        "@",
        "owling",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

pub(crate) fn prepare(event: &mut Value) {
    let Some(map) = event.as_object_mut() else {
        return;
    };
    if !headers_enabled() {
        map.remove("headers");
        map.remove("response_headers");
    }
    if !matches!(
        map.get("t").and_then(Value::as_str),
        Some("exception" | "request" | "log")
    ) {
        return;
    }
    map.insert("diagnostics_version".into(), json!(1));
    if map["t"] == "log" && !enabled("LARAOWL_CAPTURE_LOG_MESSAGES")
        || map
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(sensitive)
    {
        map.insert("message".into(), json!("[redacted]"));
    }
    if let Some(fields) = map.get_mut("payload").and_then(Value::as_object_mut) {
        fields.retain(|key, value| {
            enabled("LARAOWL_CAPTURE_PAYLOAD")
                && settings::allowed(key)
                && (value.is_boolean()
                    || value
                        .as_i64()
                        .is_some_and(|n| n.unsigned_abs() < 1_000_000_000))
        });
    }
}

pub(crate) fn headers_enabled() -> bool {
    enabled("LARAOWL_CAPTURE_HEADERS")
}

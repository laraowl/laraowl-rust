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
                | "LARAOWL_CAPTURE_SECURITY_EVENTS"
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
                | "LARAOWL_CAPTURE_SERVER"
                | "LARAOWL_CAPTURE_EXECUTION_IDS"
                | "LARAOWL_CAPTURE_CACHE_KEYS"
        ),
    }
}

pub(crate) fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| {
            matches!(
                word,
                "pin" | "pan" | "otp" | "cvv" | "cvc" | "cvv2" | "cvc2"
            )
        })
    {
        return true;
    }
    let lower = lower.replace(['-', '_', ' '], "");
    if ["cvv", "cvc", "cvv2", "cvc2", "otp"]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
    {
        return true;
    }
    [
        "otpcode",
        "otpvalue",
        "verificationcode",
        "onetimecode",
        "securitycode",
        "recoverycode",
        "pincode",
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
        "cardnumber",
        "cardpan",
        "passphrase",
        "passcode",
        "mfacode",
        "twofactorcode",
        "email",
        "phone",
        "credential",
        "signature",
        "@",
        "owling",
    ]
    .iter()
    .any(|k| lower.contains(k))
        || lower
            .split(|c: char| !c.is_ascii_digit())
            .any(|digits| (13..=19).contains(&digits.len()))
}

pub(crate) fn prepare(event: &mut Value) {
    let Some(map) = event.as_object_mut() else {
        return;
    };
    if !enabled("LARAOWL_CAPTURE_SERVER") {
        map.remove("server");
    }
    if !enabled("LARAOWL_CAPTURE_EXECUTION_IDS") {
        map.remove("worker_id");
        map.remove("execution_id");
    }
    if matches!(
        map.get("t").and_then(Value::as_str),
        Some("cache-event" | "cache")
    ) {
        let key = map.get("key").and_then(Value::as_str).unwrap_or_default();
        if !enabled("LARAOWL_CAPTURE_CACHE_KEYS")
            || settings::listed("LARAOWL_REDACT_FIELDS", "cache.key")
            || key.is_empty()
            || sensitive(key)
            || key.split([':', '.']).any(|part| part.len() >= 40)
        {
            map.insert("key".into(), json!("[redacted]"));
        }
    }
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

#[test]
fn payment_and_auth_privacy() {
    for s in [
        "cvv=123",
        "otp: 123456",
        "card_number=4111111111111111",
        "payment 4111 1111 1111 1111",
        "passphrase=private",
        "pin: 1234",
        "cvc=123",
        "Authorization: Bearer private",
        "Cookie: private",
        "password=private",
        "mfa_code",
    ] {
        let mut e = json!({"t":"log","message":s});
        prepare(&mut e);
        assert_eq!(e["message"], "[redacted]", "{s}");
    }
    for s in [
        "shopping cart",
        "cardinality",
        "pinned",
        "/robots.txt",
        "orders:42",
        "application/json",
    ] {
        assert!(!sensitive(s));
    }
}

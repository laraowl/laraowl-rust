#[cfg(test)]
use serde_json::json;
#[cfg(test)]
use std::panic::Location;
mod privacy;
mod source;
mod stacktrace;
pub(crate) mod user;
pub(crate) use privacy::{enabled, headers_enabled, prepare, sensitive};
pub(crate) use stacktrace::capture;
#[test]
#[ignore = "run with explicit SDK privacy environment"]
fn privacy_before_export() {
    let mut data = json!({"t":"exception","message":"password=private","payload":{"quantity":4,"internal":2,"password":9,"otp":123456,"cvv":765,"cvc":765,"pin":1234,"mfa_code":123456,"card_number":42},"headers":{"accept":["application/json"]},"response_headers":{"content-length":["12"]}});
    prepare(&mut data);
    assert_eq!(data["message"], "[redacted]");
    assert_eq!(data["payload"], json!({"quantity":4}));
    assert_eq!(
        crate::settings::query("quantity=4&password=9&cvv=123&cvc=123&pin=1234&otp=456789&mfa_code=123456&card_number=42").as_deref(),
        Some("quantity=4")
    );
    assert!(data.get("headers").is_none() && data.get("response_headers").is_none());
}

#[test]
fn default_capture_excludes_source() {
    for name in [
        "STACK",
        "EXCEPTION_MESSAGES",
        "LOG_MESSAGES",
        "USER",
        "IP",
        "CONTEXT",
        "QUERY_STRING",
        "HEADERS",
        "PAYLOAD",
        "SQL",
    ] {
        assert!(enabled(&format!("LARAOWL_CAPTURE_{name}")), "{name}");
    }
    assert!(!enabled("LARAOWL_CAPTURE_SOURCE_CODE"));
    assert!(!enabled("LARAOWL_IGNORE_QUERIES"));
    let mut event = json!({});
    capture(&mut event, Some(Location::caller()), None);
    assert!(event["stack"][0]["line"].is_number());
    assert!(event["stack"][0].get("code").is_none());
}

#[test]
fn cache_keys_are_filtered_before_export() {
    for (key, result) in [
        ("orders:42", "orders:42"),
        ("session:private", "[redacted]"),
        ("secret", "[redacted]"),
    ] {
        let mut event = json!({"t":"cache-event","key":key});
        prepare(&mut event);
        assert_eq!(event["key"], result);
    }
}

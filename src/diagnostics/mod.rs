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
    let mut data = json!({"t":"exception","message":"password=private","payload":{"quantity":4,"internal":2,"password":9},"headers":{"accept":["application/json"]},"response_headers":{"content-length":["12"]}});
    prepare(&mut data);
    assert_eq!(data["message"], "[redacted]");
    assert_eq!(data["payload"], json!({"quantity":4}));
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

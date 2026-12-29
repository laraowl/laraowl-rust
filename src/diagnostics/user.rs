use super::enabled;
use crate::settings;
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::env;
use tracing_opentelemetry::OpenTelemetrySpanExt;

/// Associate the current request with an authenticated application user.
/// Use this when the framework session only exposes an ID.
pub fn identify(id: &str, name: &str, email: &str) {
    let mut profile = json!({"t":"user","id":id,"name":name,"email":email});
    if !filter(&mut profile) {
        return;
    }
    let span = tracing::Span::current();
    span.set_attribute("user.id", id.to_owned());
    for (field, attr) in [("name", "user.name"), ("email", "user.email")] {
        if let Some(v) = profile[field].as_str() {
            span.set_attribute(attr, v.to_owned());
        }
    }
}

pub(crate) fn can_identify() -> bool {
    crate::telemetry::metrics::users_enabled()
        && (!enabled("LARAOWL_HASH_USER_ID")
            || env::var("LARAOWL_USER_HASH_KEY").is_ok_and(|v| !v.trim().is_empty()))
}

pub(crate) fn filter(e: &mut Value) -> bool {
    let profile = e["t"] == "user";
    let field = if profile { "id" } else { "user" };
    if !profile && e.get(field).is_none() {
        return true;
    }
    let id = e[field].as_str().unwrap_or_default();
    if id.is_empty() || !can_identify() {
        if let Some(map) = e.as_object_mut() {
            map.remove(field);
        }
        return !profile;
    }
    let hash = enabled("LARAOWL_HASH_USER_ID");
    if hash {
        let key = env::var("LARAOWL_USER_HASH_KEY").unwrap_or_default();
        let mut mac =
            Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts keys of any size");
        mac.update(id.as_bytes());
        use std::fmt::Write;
        let mut digest = String::with_capacity(64);
        for byte in mac.finalize().into_bytes() {
            write!(digest, "{byte:02x}").unwrap();
        }
        e[field] = json!(format!("h_{}", &digest[..62]));
    }
    if profile && let Some(map) = e.as_object_mut() {
        for (k, flag) in [
            ("name", "LARAOWL_CAPTURE_USER_NAME"),
            ("email", "LARAOWL_CAPTURE_USER_EMAIL"),
        ] {
            let v = map.get(k).and_then(Value::as_str).unwrap_or_default();
            if hash
                || !enabled(flag)
                || settings::listed("LARAOWL_REDACT_FIELDS", k)
                || v.is_empty()
                || v.len() > 255
                || v.contains(['\r', '\n', '\0'])
                || v.contains("owl_ing_")
                || v.to_ascii_lowercase().starts_with("bearer ")
            {
                map.remove(k);
            }
        }
        map.remove("username");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_defaults() {
        let mut p = json!({"t":"user","id":"42","name":"Ada","email":"ada@example.test"});
        let original = p.clone();
        assert!(filter(&mut p));
        assert_eq!(p, original);
    }
    #[test]
    #[ignore = "requires explicit user privacy environment"]
    fn restricted_profile() {
        let mut p = json!({"t":"user","id":"42","name":"Ada","email":"ada@example.test"});
        let mut r = json!({"t":"request","user":"42"});
        let keep = filter(&mut p);
        assert!(filter(&mut r));
        if !keep {
            assert!(r.get("user").is_none());
            return;
        }
        assert_eq!(r["user"], p["id"]);
        assert!(p.get("email").is_none());
        if enabled("LARAOWL_HASH_USER_ID") {
            assert_ne!(p["id"], "42");
            assert!(p.get("name").is_none());
        } else {
            assert_eq!(p["name"], "Ada");
        }
    }
}

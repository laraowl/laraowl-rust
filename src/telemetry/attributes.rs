use crate::settings;
use opentelemetry::KeyValue;
use serde_json::Value;
use serde_json::json;
pub(crate) struct Attrs<'a>(pub(crate) &'a [KeyValue]);
impl Attrs<'_> {
    pub(crate) fn value(&self, key: &str) -> Option<String> {
        self.0
            .iter()
            .rev()
            .find(|a| a.key.as_str() == key)
            .map(|a| a.value.to_string())
            .filter(|v| v.len() <= 512)
    }
    pub(crate) fn get(&self, key: &str, fallback: &str) -> String {
        label(self.value(key).as_deref().unwrap_or_default(), fallback)
    }
    pub(crate) fn properties(&self) -> Value {
        let mut props = json!({});
        for kv in self.0.iter().take(64) {
            let Some(key) = kv.key.as_str().strip_prefix("property.") else {
                continue;
            };
            if key.len() > 64
                || label(key, "").is_empty()
                || crate::diagnostics::sensitive(key)
                || settings::listed("LARAOWL_REDACT_FIELDS", key)
            {
                continue;
            }
            let value = label(&kv.value.to_string(), "");
            if !value.is_empty() && !crate::diagnostics::sensitive(&value) {
                props[key] = json!(value);
            }
        }
        props
    }
    pub(crate) fn number(&self, key: &str, fallback: i32) -> i32 {
        self.value(key)
            .and_then(|s| s.parse().ok())
            .unwrap_or(fallback)
    }
}
pub(crate) fn label(value: &str, fallback: &str) -> String {
    if !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        value.into()
    } else {
        fallback.into()
    }
}

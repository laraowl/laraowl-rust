use crate::diagnostics;
use crate::laravel::install;
use crate::settings;
use ::laravel::http::Middleware;
use ::laravel::http::Next;
use ::laravel::http::Request;
use ::laravel::http::Response;
use http_body::Body as _;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;
use std::time::Instant;
use tracing_opentelemetry::OpenTelemetrySpanExt;
// Share the allowlist with the span exporter and build keys at compile time.
macro_rules! header {
    ($name:literal) => {
        (
            $name,
            concat!("laraowl.headers.", $name),
            concat!("laraowl.response_headers.", $name),
        )
    };
}
pub(crate) const HEADERS: [(&str, &str, &str); 5] = [
    header!("accept"),
    header!("content-type"),
    header!("content-length"),
    header!("accept-encoding"),
    header!("content-encoding"),
];
fn headers(map: &laravel::http::HeaderMap) -> Value {
    let mut h = json!({});
    if !diagnostics::headers_enabled() {
        return h;
    }
    for (name, _, _) in HEADERS {
        if let Some(v) = map
            .get(name)
            .and_then(|s| s.to_str().ok())
            .filter(|s| s.len() <= 256 && !settings::listed("LARAOWL_REDACT_HEADERS", name))
        {
            let value = if name == "content-type" {
                v.split(';').next().unwrap_or("").trim()
            } else {
                v
            };
            if !value.is_empty() {
                h[name] = json!([value]);
            }
        }
    }
    h
}

pub(crate) fn incoming(req: &Request) -> Value {
    let mut data = json!({"headers":headers(req.headers())});
    if diagnostics::enabled("LARAOWL_CAPTURE_IP") && !req.ip().is_unspecified() {
        data["ip"] = json!(req.ip().to_string())
    }
    if diagnostics::enabled("LARAOWL_CAPTURE_PAYLOAD")
        && req.header("content-type").is_some_and(|s| {
            s.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
        && let Some(bytes) = req.content().filter(|b| b.len() <= 16384)
        && let Ok(Value::Object(fields)) = serde_json::from_slice(bytes)
    {
        for (key, v) in fields
            .into_iter()
            .filter(|(k, _)| settings::allowed(k))
            .take(16)
        {
            if v.is_boolean() || v.as_i64().is_some_and(|n| n.unsigned_abs() < 1000000000) {
                data["payload"][key] = v;
            }
        }
    }
    if let Some(n) = req
        .content()
        .map(|b| b.len() as u64)
        .or_else(|| req.header("content-length")?.parse().ok())
    {
        data["request_size"] = json!(n);
    }
    data
}

pub(crate) fn outgoing(data: &mut Value, res: &Response, head: bool) {
    data["response_headers"] = headers(res.headers());
    let size = if head || matches!(res.status().as_u16(), 204 | 304) {
        Some(0)
    } else {
        res.body().size_hint().exact().or_else(|| {
            res.headers()
                .get("content-length")?
                .to_str()
                .ok()?
                .parse()
                .ok()
        })
    };
    if let Some(n) = size {
        data["response_size"] = json!(n);
    }
}

/// Enrich the Laravel server span without emitting a duplicate request.
pub struct RequestDetails;
impl Middleware for RequestDetails {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        let span = tracing::Span::current();
        let head = request.method().as_str() == "HEAD";
        let mut data = incoming(&request);
        if let Some(ip) = data["ip"].as_str() {
            span.set_attribute("laraowl.ip", ip.to_owned());
        }
        if let Some(q) = request.uri().query().and_then(settings::query) {
            span.set_attribute("laraowl.query", q);
        }
        if let Some(fields) = data["payload"].as_object() {
            for (k, v) in fields {
                span.set_attribute(format!("laraowl.payload.{k}"), v.to_string());
            }
        }
        let clock = install::Timing(Instant::now(), Arc::new(std::sync::OnceLock::new()));
        request.extensions_mut().insert(clock.clone());
        let response = next.run(request).await;
        if let Some(end) = clock.1.get() {
            span.set_attribute("laraowl.after_middleware", end.elapsed().as_micros() as i64);
        }
        outgoing(&mut data, &response, head);
        for (key, attr) in [
            ("request_size", "http.request.body.size"),
            ("response_size", "http.response.body.size"),
        ] {
            if let Some(n) = data[key].as_u64().and_then(|n| i64::try_from(n).ok()) {
                span.set_attribute(attr, n);
            }
        }
        for (name, incoming, outgoing) in HEADERS {
            for (key, attr) in [("headers", incoming), ("response_headers", outgoing)] {
                if let Some(value) = data[key][name][0].as_str() {
                    span.set_attribute(attr, value.to_owned());
                }
            }
        }
        Ok(response)
    }
}

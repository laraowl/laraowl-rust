use crate::Client;
use crate::context::Scope;
use crate::diagnostics;
use crate::laravel::request as details;
use crate::settings;
use ::laravel::http::Middleware;
use ::laravel::http::Next;
use ::laravel::http::Request;
use ::laravel::http::Response;
use serde_json::Value;
use serde_json::json;
use std::time::Instant;
use std::time::SystemTime;
use uuid::Uuid;
pub(crate) fn parent(value: &str) -> Option<(&str, &str)> {
    let mut fields = value.split('-');
    let (version, trace, span, flags) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    let valid = |s: &str, len| {
        s.len() == len
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    (version == "00"
        && fields.next().is_none()
        && valid(trace, 32)
        && valid(span, 16)
        && valid(flags, 2)
        && !trace.trim_matches('0').is_empty()
        && !span.trim_matches('0').is_empty())
    .then_some((trace, span))
}

/// Pass this header only to a trusted downstream service.
pub fn traceparent(request: &Request) -> Option<String> {
    request
        .extension::<Scope>()
        .map(|scope| format!("00-{}-{}-01", scope.trace, scope.span))
}

/// Report a developer-defined exception class without collecting raw error text.
#[track_caller]
pub fn exception(request: &Request, class: &str) {
    report_exception(request, class, None, None)
}

/// Optional explicitly selected context. Never pass the whole request body.
#[track_caller]
pub fn report_exception(
    request: &Request,
    class: &str,
    message: Option<&str>,
    fields: Option<&Value>,
) {
    if let Some(scope) = request.extension::<Scope>() {
        let class = if class.len() <= 128
            && class.starts_with(|c: char| c.is_ascii_alphabetic())
            && class
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:".contains(&b))
        {
            class
        } else {
            "ApplicationError"
        };
        let mut event = scope.event("exception", SystemTime::now());
        event["class"] = json!(class);
        event["message"] = if diagnostics::enabled("LARAOWL_CAPTURE_EXCEPTION_MESSAGES") {
            json!(
                message
                    .unwrap_or(class)
                    .chars()
                    .take(4096)
                    .collect::<String>()
            )
        } else {
            json!(class)
        };
        if diagnostics::enabled("LARAOWL_CAPTURE_PAYLOAD")
            && let Some(data) = fields.and_then(Value::as_object)
        {
            let mut values = json!({});
            for (k, v) in data.iter().take(16) {
                if k.len() <= 40 && (v.is_number() || v.is_boolean()) {
                    values[k] = v.clone();
                }
            }
            event["payload"] = values;
        }
        event["handled"] = json!(true);
        diagnostics::capture(&mut event, Some(std::panic::Location::caller()), None);
        scope.client.enqueue(event);
    }
}

impl Middleware for Client {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        let start = Instant::now();
        let at = SystemTime::now();
        let inbound = request
            .header("traceparent")
            .filter(|_| self.0.trust_traceparent)
            .and_then(parent);
        let scope = Scope {
            client: self.clone(),
            trace: inbound
                .map(|p| p.0.to_owned())
                .unwrap_or_else(|| Uuid::new_v4().simple().to_string()),
            span: Uuid::new_v4().simple().to_string()[..16].to_owned(),
            upstream: inbound.map(|p| p.1.to_owned()),
        };
        let route = request
            .current_route()
            .map(|r| r.uri())
            .filter(|s| !s.is_empty() && s.len() <= 512)
            .unwrap_or("/[unknown]")
            .to_owned();
        let method = request.method().as_str();
        let method = if method.len() <= 16 && method.bytes().all(|b| b.is_ascii_uppercase()) {
            method
        } else {
            "OTHER"
        }
        .to_owned();
        let mut info = details::incoming(&request);
        let query = request.uri().query().and_then(settings::query);
        request.extensions_mut().insert(scope.clone());
        let response = next.run(request).await;
        let elapsed = start.elapsed();
        let mut event = scope.event("request", at);
        details::outgoing(&mut info, &response, method == "HEAD");
        crate::context::extend(&mut event, info);
        crate::context::system::peak(&mut event);
        event["method"] = json!(method);
        event["route_path"] = json!(route);
        event["url"] = json!(route);
        if let Some(q) = query {
            settings::apply_query(&mut event, &q);
        }
        event["duration"] = json!(elapsed.as_micros() as u64);
        event["status_code"] = json!(response.status().as_u16());
        self.enqueue(event);
        Ok(response)
    }
}

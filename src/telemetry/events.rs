use super::attributes::{Attrs, label};
use crate::Client;
use crate::context::Scope;
use crate::diagnostics;
use crate::laravel::request as details;
use crate::settings;
use crate::telemetry::metrics;
use opentelemetry::trace::{SpanId, SpanKind, Status};
use opentelemetry_sdk::trace::SpanData;
use serde_json::Value;
use serde_json::json;
use std::time::SystemTime;
use uuid::Uuid;
pub(crate) fn capture(client: &Client, s: SpanData) {
    if !s.span_context.is_valid() {
        return;
    }
    let scope = Scope {
        client: client.clone(),
        trace: s.span_context.trace_id().to_string(),
        span: s.span_context.span_id().to_string(),
        upstream: (s.parent_span_id != SpanId::INVALID).then(|| s.parent_span_id.to_string()),
    };
    let a = Attrs(&s.attributes);
    let name = s.name.as_ref();
    let mut e = scope.event("", s.start_time);
    e["execution_id"] = json!(scope.span);
    e["duration"] = json!(
        s.end_time
            .duration_since(s.start_time)
            .unwrap_or_default()
            .as_micros() as u64
    );
    let fields = span_fields(&s, &a, &scope, &mut e);
    let mut counts = metrics::Counts::new();
    crate::context::extend(&mut e, fields);
    if e["t"] == "request" {
        if diagnostics::enabled("LARAOWL_CAPTURE_IP")
            && let Some(ip) = a
                .value("laraowl.ip")
                .and_then(|s| s.parse::<std::net::IpAddr>().ok())
        {
            e["ip"] = json!(ip.to_string());
        }
        if let Some(q) = a.value("laraowl.query") {
            settings::apply_query(&mut e, &q);
        }
        for (key, prefix, setting) in [
            ("context", "laraowl.context.", "LARAOWL_CAPTURE_CONTEXT"),
            ("payload", "laraowl.payload.", "LARAOWL_CAPTURE_PAYLOAD"),
        ] {
            if diagnostics::enabled(setting) {
                for field in
                    a.0.iter()
                        .filter(|kv| kv.key.as_str().starts_with(prefix))
                        .take(16)
                {
                    let k = &field.key.as_str()[prefix.len()..];
                    if settings::allowed(k)
                        && let Some(v) = settings::scalar(&field.value.to_string())
                    {
                        e[key][k] = v
                    }
                }
            }
        }
    }
    for (key, attr) in [
        ("bootstrap", "laraowl.bootstrap"),
        ("before_middleware", "laraowl.before_middleware"),
        ("action", "laraowl.action"),
        ("render", "laraowl.render"),
        ("after_middleware", "laraowl.after_middleware"),
        ("sending", "laraowl.sending"),
        ("terminating", "laraowl.terminating"),
    ] {
        if let Some(value) = a.value(attr).and_then(|s| s.parse::<u64>().ok()) {
            counts.insert(key, value);
        }
    }
    match name {
        "storage.read" | "storage.get" | "filesystem.read" => {
            counts.insert("files_read", 1);
        }
        "storage.write" | "storage.put" | "filesystem.write" => {
            counts.insert("files_written", 1);
        }
        "model.hydrated" | "eloquent.retrieved" => {
            counts.insert("hydrated_models", 1);
        }
        "model.lazy_load" | "eloquent.lazy_load" => {
            counts.insert("lazy_loads", 1);
        }
        "view.render" => {
            counts.insert("render", e["duration"].as_u64().unwrap_or_default());
        }
        _ => {}
    }
    if e["t"] == "request" && metrics::users_enabled() {
        let id = a.get("user.id", &a.get("enduser.id", ""));
        if !id.is_empty() && !diagnostics::sensitive(&id) {
            let mut user = scope.event("user", s.start_time);
            user["id"] = json!(id);
            user["name"] = json!(a.value("user.name"));
            user["email"] = json!(a.value("user.email"));
            e["user"] = json!(id);
            client.enqueue(user);
        }
    }
    capture_events(client, &s, &scope, &mut counts);
    client.0.metrics.merge(&scope, &mut e, counts);
    if e["t"] != "" {
        client.enqueue(e)
    }
}
fn span_fields(s: &SpanData, a: &Attrs<'_>, scope: &Scope, e: &mut Value) -> Value {
    let name = s.name.as_ref();
    let failed = matches!(s.status, Status::Error { .. });
    let outcome = if failed { "failed" } else { "processed" };
    if s.span_kind == SpanKind::Server && a.value("http.request.method").is_some() {
        crate::context::system::peak(e);
        for (key, attr) in [
            ("request_size", "http.request.body.size"),
            ("response_size", "http.response.body.size"),
        ] {
            if let Some(n) = a.value(attr).and_then(|v| v.parse::<u64>().ok()) {
                e[key] = json!(n);
            }
        }
        for (name, incoming, outgoing) in details::HEADERS {
            for (key, attr) in [("headers", incoming), ("response_headers", outgoing)] {
                if let Some(value) = a.value(attr)
                    && value.len() <= 256
                    && !value.contains(['\r', '\n'])
                    && !settings::listed("LARAOWL_REDACT_HEADERS", name)
                {
                    e[key][name] = json!([value]);
                }
            }
        }
        let route = a
            .value("http.route")
            .filter(|r| {
                !r.is_empty()
                    && (!r.contains('?') || !r.replace("?}", "}").contains('?'))
                    && !r.contains("://")
                    && !r.contains(['#', '\r', '\n'])
            })
            .unwrap_or_else(|| "/[unknown]".into());
        json!({"t":"request","method":a.get("http.request.method","OTHER"),"route_path":route,"url":route,"status_code":a.number("http.response.status_code",0)})
    } else if s.span_kind == SpanKind::Client && a.value("http.request.method").is_some() {
        let host = a.get("server.address", "unknown");
        json!({"t":"outgoing-request","method":a.get("http.request.method","OTHER"),"url":host,"host":host,"status_code":a.number("http.response.status_code",0)})
    } else if let Some(op) = name.strip_prefix("cache.") {
        let action = match (failed, a.value("cache.hit").as_deref(), op) {
            (true, _, "forget") => "delete-failure",
            (true, _, "put" | "set") => "write-failure",
            (true, _, _) => "failed",
            (_, Some("true"), _) => "hit",
            (_, Some("false"), _) => "miss",
            (_, _, "put" | "set") => "write",
            (_, _, "forget") => "delete",
            _ => op,
        };
        json!({"t":"cache-event","store":a.get("cache.store","default"),"key":a.get("cache.key","[redacted]"),"type":label(action,"operation")})
    } else if a.value("db.system.name").is_some() {
        let sql = format!(
            "{} {}",
            a.get("db.operation.name", "QUERY"),
            a.get("db.collection.name", "")
        );
        let sql = a
            .value("db.query.text")
            .filter(|s| metrics::sql(s))
            .unwrap_or(sql);
        let db = a.get("db.system.name", "default");
        json!({"t":"query","sql":sql.trim(),"connection":db,"connection_type":db})
    } else if name == "mail.send" {
        json!({"t":"mail","mailer":a.get("mail.mailer","default"),"class":"Mail","to":a.number("mail.recipients",0),"failed":failed})
    } else if matches!(name, "sms.send" | "notification.send") {
        json!({"t":"notification","channel":a.get("channel",name.trim_end_matches(".send")),"class":a.get("name","Notification"),"failed":failed})
    } else if s.span_kind == SpanKind::Consumer
        || matches!(
            a.value("messaging.operation.type").as_deref(),
            Some("process" | "publish")
        )
    {
        let mut job = json!({"t":"queued-job","name":label(name,"Job"),"job_id":a.get("messaging.message.id",&scope.span),"connection":a.get("messaging.system","default"),"queue":a.get("messaging.destination.name","default")});
        if s.span_kind == SpanKind::Consumer || a.get("messaging.operation.type", "") == "process" {
            crate::context::extend(
                &mut job,
                json!({"t":"job-attempt","attempt":a.number("attempt",1),"attempt_id":scope.span,"status":outcome}),
            );
        }
        job
    } else if a.value("process.exit.code").is_some() || a.value("command").is_some() {
        json!({"t":"command","name":label(name,"Command"),"command":label(name,"Command"),"exit_code":a.number("process.exit.code",i32::from(failed))})
    } else if a.value("task").is_some() || a.value("target").as_deref() == Some("laravel::schedule")
    {
        json!({"t":"scheduled-task","name":label(name,"Task"),"status":outcome})
    } else {
        Value::Null
    }
}
fn capture_events(client: &Client, s: &SpanData, scope: &Scope, counts: &mut metrics::Counts) {
    for event in s.events.iter() {
        let a = Attrs(&event.attributes);
        let mut extra = scope.event("", event.timestamp);
        extra["execution_id"] = json!(scope.span);
        let fields = match event.name.as_ref() {
            "exception" => {
                let class = a.get("exception.type", "ApplicationError");
                json!({"t":"exception","class":class,"message":class,"handled":true})
            }
            "laraowl.user" if !a.get("id", "").is_empty() => {
                json!({"t":"user","id":a.get("id",""),"name":a.value("name"),"email":a.value("email")})
            }
            "laraowl.custom" => {
                json!({"t":"custom-event","name":a.get("name","Event"),"properties":a.properties()})
            }
            "laraowl.notification" => {
                json!({"t":"notification","channel":a.get("channel","default"),"class":a.get("name","Notification"),"failed":false})
            }
            "laraowl.queued" => {
                json!({"t":"queued-job","name":a.get("name","Job"),"job_id":a.get("id",&scope.span),"queue":a.get("queue","default")})
            }
            "laraowl.heartbeat" => {
                json!({"t":"heartbeat","payload":{"slug":a.get("slug","default"),"interval":a.number("interval",15).max(1)}})
            }
            "laraowl.depth" => {
                let n = a.number("count", 0).max(0);
                json!({"t":"queue-depth","payload":{"connection":"default","queues":[{"queue":a.get("queue","default"),"pending":n,"total":n}]}})
            }
            "laraowl.log" => {
                json!({"t":"log","level":a.get("level","info"),"message":a.get("name","Log")})
            }
            _ if a.value("level").is_some() || a.value("log.severity").is_some() => {
                json!({"t":"log","level":a.get("level",&a.get("log.severity","info")).to_lowercase(),"message":"[redacted]"})
            }
            _ => continue,
        };
        crate::context::extend(&mut extra, fields);
        if extra["t"] == "log"
            && diagnostics::enabled("LARAOWL_CAPTURE_LOG_MESSAGES")
            && event.name != "laraowl.log"
        {
            let msg = a
                .value("message")
                .unwrap_or_else(|| event.name.chars().take(512).collect());
            if !diagnostics::sensitive(&msg) {
                extra["message"] = json!(msg)
            }
        }
        metrics::count(counts, extra["t"].as_str().unwrap_or_default());
        client.enqueue(extra);
    }
}
impl Client {
    /// Register with errors.report_all. Preserve sampling and omit error text.
    pub fn report(&self, error: &laravel::Error) {
        use opentelemetry::trace::TraceContextExt;
        let context = opentelemetry::Context::current();
        let span = context.span();
        let sc = span.span_context();
        if sc.is_valid() && !sc.is_sampled() {
            return;
        }
        let scope = Scope {
            client: self.clone(),
            trace: if sc.is_valid() {
                sc.trace_id().to_string()
            } else {
                Uuid::new_v4().simple().to_string()
            },
            span: if sc.is_valid() {
                sc.span_id().to_string()
            } else {
                Uuid::new_v4().simple().to_string()[..16].to_owned()
            },
            upstream: None,
        };
        let mut event = scope.event("exception", SystemTime::now());
        let class = label(error.type_name(), "ApplicationError");
        event["class"] = json!(class);
        event["message"] = if diagnostics::enabled("LARAOWL_CAPTURE_EXCEPTION_MESSAGES") {
            json!(error.to_string().chars().take(4096).collect::<String>())
        } else {
            json!(class)
        };
        diagnostics::capture(&mut event, error.location(), error.backtrace());
        self.enqueue(event);
    }
}

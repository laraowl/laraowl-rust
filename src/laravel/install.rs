use crate::Client;
use crate::RequestDetails;
use crate::context::Scope;
use crate::diagnostics;
use crate::monitoring::flow;
use crate::security::{self, SecurityClient, SecurityEvent};
use crate::settings;
use ::laravel::http::Middleware;
use ::laravel::http::Next;
use ::laravel::http::Request;
use ::laravel::http::Response;
use laravel::foundation::ApplicationBuilder;
use serde_json::json;
use std::env;
use std::sync::Arc;
use std::time::Instant;
use std::time::SystemTime;
use tracing_opentelemetry::OpenTelemetrySpanExt;
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct Timing(pub Instant, pub Arc<std::sync::OnceLock<Instant>>);
struct Action(Client);
impl Middleware for Action {
    async fn handle(&self, mut req: Request, next: Next) -> laravel::Result<Response> {
        let span = tracing::Span::current();
        let timing = req.extension::<Timing>().cloned();
        if let Some(clock) = &timing {
            span.set_attribute(
                "laraowl.before_middleware",
                clock.0.elapsed().as_micros() as i64,
            )
        }
        let capture = security::capturing();
        let ip = req.ip();
        if capture {
            req.extensions_mut().insert(SecurityClient(self.0.clone()));
        }
        let session = req.session().ok().cloned();
        let before = session.as_ref().and_then(security::session_user);
        if let Some(id) = &before
            && !id.is_empty()
            && id.len() <= 128
            && !diagnostics::sensitive(id)
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
        {
            span.set_attribute("user.id", id.clone());
        }
        let start = Instant::now();
        let response = next.run(req).await;
        span.set_attribute("laraowl.action", start.elapsed().as_micros() as i64);
        if let Some(clock) = timing {
            let _ = clock.1.set(Instant::now());
        }
        if capture
            && let Some(key) = &self.0.0.exposure_key
            && security::exposed(response.headers(), key)
        {
            self.0
                .security(SecurityEvent::SensitiveResponse, None, Some(ip));
        }
        // Errors rendering TooManyAttempts are observed by the error hook.
        // Here we only see successful handler returns, never that error path.
        if capture
            && response.status().as_u16() == 429
            && response.headers().get("retry-after").is_some_and(|v| {
                v.to_str().ok().is_some_and(|s| {
                    s.parse::<u32>().is_ok() || httpdate::parse_http_date(s).is_ok()
                })
            })
        {
            self.0
                .security(SecurityEvent::ApiRateLimited, None, Some(ip));
        }
        if capture && let Some(session) = session {
            let after = security::session_user(&session);
            match (before.as_deref(), after.as_deref()) {
                (None, Some(id)) => {
                    self.0
                        .security(SecurityEvent::LoginSuccess, Some(id), Some(ip))
                }
                (Some(id), None) => {
                    self.0
                        .security(SecurityEvent::SessionInvalidated, Some(id), Some(ip))
                }
                _ => {}
            }
        }
        Ok(response)
    }
}

impl Client {
    /// Configure one provider, error hook, middleware and optional schedule.
    pub fn install(&self, app: ApplicationBuilder) -> ApplicationBuilder {
        if !settings::enabled() {
            return app;
        }
        let provider = self.provider();
        let errors = self.clone();
        let security = self.clone();
        let actions = self.clone();
        let monitor = self.clone();
        app.with_logging(move |logs, _| {
            logs.tracer_provider(provider);
        })
        .with_errors(move |hooks, _| {
            hooks.report_all(move |error| errors.report(error));
            hooks.respond(move |response, error, request| {
                if security::capturing()
                    && let Some(kind) = security::error_outcome(error)
                {
                    security.security(kind, None, Some(request.ip()));
                }
                response
            });
        })
        .with_middleware(move |m, _| {
            m.prepend(RequestDetails);
            m.api(|group| {
                group.append(Action(actions.clone()));
            });
            m.web(|group| {
                group.append(Action(actions.clone()));
            });
        })
        .with_schedule(move |schedule, cfg| {
            if let Ok(names) = env::var("LARAOWL_MONITOR_QUEUES")
                && !names.trim().is_empty()
            {
                let client = monitor.clone();
                schedule
                    .call(move || {
                        let client = client.clone();
                        let names = names.clone();
                        async move { client.report_queues(&names).await }
                    })
                    .name("laraowl:queue-depth")
                    .every_minute();
            }
            let inventory = monitor.clone();
            schedule
                .call(move || {
                    let client = inventory.clone();
                    async move {
                        client.report_dependencies();
                        Ok(())
                    }
                })
                .name("laraowl:dependencies")
                .hourly();
            if let Ok(root) = env::var("LARAOWL_AUDIT_ROOT")
                && !root.is_empty()
            {
                let debug = cfg.app.debug;
                let secure = cfg.session.secure.unwrap_or(false);
                schedule
                    .call(move || {
                        let root = root.clone();
                        let client = monitor.clone();
                        async move {
                            client
                                .audit_project(std::path::Path::new(&root), debug, secure)
                                .map_err(laravel::Error::msg)
                        }
                    })
                    .name("laraowl:security-audit")
                    .hourly();
            }
        })
    }

    async fn report_queues(&self, names: &str) -> laravel::Result<()> {
        let manager = laravel::queue::manager();
        let connection = manager.default_connection();
        for name in names.split(',').map(str::trim).filter(|v| !v.is_empty()) {
            if !flow::valid(name, 128, false) || !flow::valid(connection, 128, false) {
                continue;
            }
            if let Some(sizes) = manager.sizes(connection, name).await? {
                let scope = Scope {
                    client: self.clone(),
                    trace: Uuid::new_v4().simple().to_string(),
                    span: Uuid::new_v4().simple().to_string()[..16].to_owned(),
                    upstream: None,
                };
                let mut e = scope.event("queue-depth", SystemTime::now());
                e["payload"] = json!({
                    "connection": connection,
                    "queues": [{
                        "queue": name, "pending": sizes.pending,
                        "reserved": sizes.reserved, "delayed": sizes.delayed,
                        "total": sizes.pending.saturating_add(sizes.reserved).saturating_add(sizes.delayed)
                    }]
                });
                self.enqueue(e);
            }
        }
        Ok(())
    }
}

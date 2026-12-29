use crate::context::Scope;
use crate::diagnostics::enabled;
use crate::{Client, settings};
use hmac::{Hmac, Mac};
use laravel::http::Request;
use laravel::session::Session;
use opentelemetry::trace::TraceContextExt;
use serde_json::{Value, json};
use sha2::Sha256;
use std::fmt::Write;
use std::net::IpAddr;
use std::time::SystemTime;
use tracing_opentelemetry::OpenTelemetrySpanExt;
use uuid::Uuid;

/// An application-confirmed outcome. The server evaluates risk separately.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SecurityEvent {
    LoginSuccess,
    LoginFailed,
    Lockout,
    PasswordReset,
    MfaFailed,
    AuthorizationDenied,
    SessionInvalidated,
    PermissionChanged,
    ApiRateLimited,
    SuspiciousUpload,
    SensitiveResponse,
}

impl SecurityEvent {
    fn name(self) -> &'static str {
        match self {
            Self::LoginSuccess => "auth.login_success",
            Self::LoginFailed => "auth.login_failed",
            Self::Lockout => "auth.lockout",
            Self::PasswordReset => "auth.password_reset",
            Self::MfaFailed => "auth.mfa_failed",
            Self::AuthorizationDenied => "authorization.denied",
            Self::SessionInvalidated => "session.invalidated",
            Self::PermissionChanged => "user.permission_changed",
            Self::ApiRateLimited => "api.rate_limited",
            Self::SuspiciousUpload => "upload.suspicious",
            Self::SensitiveResponse => "response.sensitive_data",
        }
    }
}

pub(crate) fn capturing() -> bool {
    settings::enabled() && enabled("LARAOWL_CAPTURE_SECURITY_EVENTS")
}

#[derive(Clone)]
pub(crate) struct SecurityClient(pub Client);

/// Report an application outcome from a web or API handler. Supply only a known
/// account ID, never a submitted login, credentials, or a session identifier.
pub fn security_event(request: &Request, kind: SecurityEvent, subject_id: Option<&str>) {
    if let Some(scope) = request.extension::<Scope>() {
        scope
            .client
            .record_outcome(kind, subject_id, Some(request.ip()), Some(scope));
    } else if let Some(bound) = request.extension::<SecurityClient>() {
        bound.0.security(kind, subject_id, Some(request.ip()));
    }
}

impl Client {
    /// Report a confirmed outcome. Omit unknown account IDs and untrusted IPs.
    pub fn security(&self, kind: SecurityEvent, subject_id: Option<&str>, ip: Option<IpAddr>) {
        self.record_outcome(kind, subject_id, ip, None)
    }

    fn record_outcome(
        &self,
        kind: SecurityEvent,
        subject_id: Option<&str>,
        ip: Option<IpAddr>,
        parent: Option<&Scope>,
    ) {
        if !capturing() {
            return;
        }
        let (trace, upstream) = if let Some(scope) = parent {
            (scope.trace.clone(), Some(scope.span.clone()))
        } else {
            let context = tracing::Span::current().context();
            let context = if context.span().span_context().is_valid() {
                context
            } else {
                opentelemetry::Context::current()
            };
            let span = context.span();
            let sc = span.span_context();
            if sc.is_valid() && !sc.is_sampled() {
                return;
            }
            if sc.is_valid() {
                (sc.trace_id().to_string(), Some(sc.span_id().to_string()))
            } else {
                (Uuid::new_v4().simple().to_string(), None)
            }
        };
        let scope = Scope {
            client: self.clone(),
            trace,
            upstream,
            span: Uuid::new_v4().simple().to_string()[..16].to_owned(),
        };
        let mut event = scope.event("security-event", SystemTime::now());
        event["security_event"] = json!(kind.name());
        if enabled("LARAOWL_CAPTURE_IP")
            && let Some(ip) = ip.filter(|v| !v.is_unspecified())
        {
            event["ip"] = json!(ip.to_string());
        }
        if let Some(id) = subject_id.filter(|id| !id.trim().is_empty())
            && crate::diagnostics::user::can_identify()
            && let Some(mut mac) = self.0.security_mac.clone()
        {
            mac.update(b"laraowl:security:subject:");
            mac.update(id.as_bytes());
            let mut key = String::with_capacity(64);
            for byte in mac.finalize().into_bytes() {
                write!(key, "{byte:02x}").unwrap();
            }
            event["subject_key"] = json!(key);
        }
        self.enqueue(event);
    }
}

// Laravel Rust 0.3 stores the authenticated account in _auth.web. Compare
// state around the handler so merely reading a session never signals login.
pub(crate) fn session_user(session: &Session) -> Option<String> {
    if !crate::diagnostics::user::can_identify() {
        return session.has("_auth.web.id").then(String::new);
    }
    match session.get::<Value>("_auth.web.id")? {
        Value::String(s) if !s.is_empty() => Some(s),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn error_outcome(error: &laravel::Error) -> Option<SecurityEvent> {
    if error.is::<laravel::rate_limit::TooManyAttempts>() {
        return Some(SecurityEvent::ApiRateLimited);
    }
    // Access::authorize uses the framework HTTP abort type. Keep generic 403s
    // and application-defined errors out of the security event stream.
    if error.status().as_u16() == 403
        && error.type_name() == laravel::abort(403).type_name()
        && error.to_string() == "This action is unauthorized."
    {
        return Some(SecurityEvent::AuthorizationDenied);
    }
    // Auth::attempt returns InvalidInput in Laravel Rust 0.3. Match only its
    // exact single credential error. Never export validation text or input.
    let errors = error
        .downcast_ref::<laravel::validation::InvalidInput>()?
        .errors();
    let (field, messages) = errors.first()?;
    (errors.len() == 1
        && matches!(field.as_str(), "email" | "username" | "login")
        && messages.as_slice() == ["These credentials do not match our records."])
    .then_some(SecurityEvent::LoginFailed)
}

pub(crate) type SecurityMac = Hmac<Sha256>;

// Redact the ASCII key before queueing or persisting any record, without
// parsing JSON again or allocating a second copy of the serialized payload.
pub(crate) fn mask_ingest_keys(raw: &mut [u8]) {
    static PREFIX: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
        std::sync::LazyLock::new(|| memchr::memmem::Finder::new(b"owl_ing_"));
    let mut rest = raw;
    while rest.len() >= 56 {
        let Some(i) = PREFIX.find(rest) else { break };
        let Some(key) = rest[i..].get_mut(..56) else {
            break;
        };
        if key[8..].iter().all(u8::is_ascii_alphanumeric) {
            key.fill(b'*');
            rest = &mut rest[i + 56..];
        } else {
            // A valid key may follow a malformed prefix.
            rest = &mut rest[i + 8..];
        }
    }
}

pub(crate) fn exposed(headers: &laravel::http::HeaderMap, key: &str) -> bool {
    let mut remaining = 16384usize;
    for (name, value) in headers {
        if name.as_str() == "set-cookie" {
            continue;
        }
        let Some(left) = remaining.checked_sub(value.as_bytes().len()) else {
            return false;
        };
        remaining = left;
        if value.to_str().is_ok_and(|s| s.contains(key)) {
            return true;
        }
    }
    false
}

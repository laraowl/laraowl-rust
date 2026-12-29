use super::*;
use crate::{SecurityEvent, security_event};
use laravel::crypt::{Cipher, Encrypter};
use laravel::validation::InvalidInput;
use std::net::IpAddr;

type Records = Arc<Mutex<Vec<Value>>>;

fn recorder() -> (Client, Records) {
    let events = Records::default();
    let output = events.clone();
    let mut cfg = config();
    cfg.token = "test".into();
    let client = Client::with_sender(cfg, move |req| {
        let body = req.body().unwrap().as_bytes().unwrap();
        let event_batch: Value = if req.headers().contains_key("content-encoding") {
            serde_json::from_reader(flate2::read::GzDecoder::new(body)).unwrap()
        } else {
            serde_json::from_slice(body).unwrap()
        };
        output
            .lock()
            .unwrap()
            .extend(event_batch["records"].as_array().unwrap().iter().cloned());
        std::future::ready(reply(200))
    })
    .unwrap();
    (client, events)
}

#[tokio::test]
async fn wire_contract() {
    let (client, events) = recorder();
    let ip: IpAddr = "192.0.2.9".parse().unwrap();
    client.security(SecurityEvent::MfaFailed, Some("42"), Some(ip));
    client.security(SecurityEvent::SuspiciousUpload, None, None);
    client.security(
        SecurityEvent::SensitiveResponse,
        Some(""),
        Some("::".parse().unwrap()),
    );
    client.flush().await.unwrap();
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["t"], "security-event");
    assert_eq!(events[0]["security_event"], "auth.mfa_failed");
    assert_eq!(events[0]["ip"], "192.0.2.9");
    assert_eq!(
        events[0]["subject_key"],
        "7643f12b0de207eddf0be65100ca8da0ca8e2ea917d4e3ba090c5d3955fffd90"
    );
    assert_eq!(events[1]["security_event"], "upload.suspicious");
    assert_eq!(events[2]["security_event"], "response.sensitive_data");
    for event in &events[1..] {
        assert!(event.get("subject_key").is_none() && event.get("ip").is_none());
    }
    assert!(!serde_json::to_string(&*events).unwrap().contains("\"42\""));
}

#[tokio::test]
#[ignore = "run with isolated capture settings"]
async fn privacy() {
    let (client, events) = recorder();
    client.security(
        SecurityEvent::PermissionChanged,
        Some("42"),
        Some("192.0.2.9".parse().unwrap()),
    );
    client.flush().await.unwrap();
    let events = events.lock().unwrap();
    if env::var("LARAOWL_CAPTURE_SECURITY_EVENTS").as_deref() == Ok("false") {
        assert!(events.is_empty());
    } else {
        assert_eq!(events.len(), 1);
        assert!(events[0].get("subject_key").is_none() && events[0].get("ip").is_none());
    }
}

#[tokio::test]
#[ignore = "process-global logging, run via tests/isolated.sh"]
async fn automatic_security() {
    let (client, events) = recorder();
    let app = client
        .install(
            Application::configure()
                .replace_env(Env::from_iter([
                    ("LOG_LEVEL", "warn"),
                    ("SESSION_DRIVER", "memory"),
                ]))
                .with_config(|cfg, _| {
                    cfg.app.key = Some(Encrypter::generate_key(Cipher::Aes256Cbc))
                })
                .with_routing(|routing, _| {
                    routing.web(|route| {
                        route.get("/read", || async { "ok" });
                        route.get("/start", |req: Request| async move {
                            req.session()?.put(
                                "_auth.web",
                                json!({"id":42,"fingerprint":"secret-fingerprint"}),
                            );
                            Ok::<_, laravel::Error>("ok")
                        });
                        route.get("/end", |req: Request| async move {
                            req.session()?.forget("_auth.web");
                            Ok::<_, laravel::Error>("ok")
                        });
                    });
                    routing.api(|route| {
                        route.get("/normal", || async {
                            Response::new("try again").with_status(429)
                        });
                        route.get("/denied", || async {
                            laravel::auth::Access::from(false).authorize()
                        });
                        route.get("/custom", || async {
                            Err::<(), laravel::Error>(laravel::abort_with(403, "private-message"))
                        });
                        route.get("/limited", || async {
                            let mut res = Response::new("wait").with_status(429);
                            res.headers_mut()
                                .insert("retry-after", "15".parse().unwrap());
                            res
                        });
                        route.get("/validation", || async {
                            Err::<(), laravel::Error>(
                                InvalidInput::new().with("email", "Required").into(),
                            )
                        });
                        route.get("/failed", || async {
                            Err::<(), laravel::Error>(
                                InvalidInput::new()
                                    .with("email", "These credentials do not match our records.")
                                    .into(),
                            )
                        });
                        route.get("/permission", |req: Request| async move {
                            security_event(&req, SecurityEvent::PermissionChanged, Some("42"));
                            "ok"
                        });
                    });
                }),
        )
        .create();
    let logs = app.init_logging().unwrap();
    app.get("/read")
        .with_session(json!({"_auth.web.id":42}))
        .await
        .assert_status(200);
    app.get("/start").await.assert_status(200);
    app.get("/end")
        .with_session(json!({"_auth.web.id":42}))
        .await
        .assert_status(200);
    app.get("/api/denied").await.assert_status(403);
    app.get("/api/custom").await.assert_status(403);
    app.get("/api/limited").await.assert_status(429);
    app.get("/api/normal").await.assert_status(429);
    app.get("/api/validation")
        .header("Accept", "application/json")
        .await
        .assert_status(422);
    app.get("/api/failed")
        .header("Accept", "application/json")
        .await
        .assert_status(422);
    app.get("/api/permission").await.assert_status(200);
    drop(logs);
    client.flush().await.unwrap();
    let events = events.lock().unwrap();
    let outcomes: Vec<_> = events
        .iter()
        .filter(|e| e["t"] == "security-event")
        .collect();
    assert_eq!(
        outcomes
            .iter()
            .map(|e| e["security_event"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "auth.login_success",
            "session.invalidated",
            "authorization.denied",
            "api.rate_limited",
            "auth.login_failed",
            "user.permission_changed"
        ]
    );
    for outcome in &outcomes {
        assert!(
            events
                .iter()
                .any(|e| e["t"] == "request" && e["trace_id"] == outcome["trace_id"]),
            "{outcome}"
        );
        assert!(outcome.get("user").is_none());
    }
    assert!(
        !serde_json::to_string(&outcomes)
            .unwrap()
            .contains("secret-fingerprint")
    );
}

#[test]
fn token_mask_preserves_json_and_near_matches() {
    let token = format!("owl_ing_{}", "a".repeat(48));
    let mut raw=serde_json::to_vec(&json!({"nested":[format!("á_{}_prod",token),format!("owl_ing_?{}",token),"owl_ing_short"]})).unwrap();
    crate::security::mask_ingest_keys(&mut raw);
    let data: Value = serde_json::from_slice(&raw).unwrap();
    assert!(!data.to_string().contains(&token));
    assert_eq!(data["nested"][2], "owl_ing_short");
}

#[test]
fn exposure_only_matches_the_configured_key() {
    let key = format!("owl_ing_{}", "Z".repeat(48));
    let mut h = laravel::http::HeaderMap::new();
    h.insert("set-cookie", key.parse().unwrap());
    h.insert("x-debug", "owl_ing_dummy".parse().unwrap());
    assert!(!crate::security::exposed(&h, &key));
    h.insert("x-debug", format!("debug {key}").parse().unwrap());
    assert!(crate::security::exposed(&h, &key));
}

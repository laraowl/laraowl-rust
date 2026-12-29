mod delivery;
mod errors;
mod flows;
mod monitoring;
mod security;
mod telemetry;
use crate::{
    Client, Config, FlowEvent, Stats, exception, laravel::middleware::parent, traceparent,
};
use laravel::http::{Request, Response};
use laravel::{Application, config::Env, testing::MakesHttpRequests};
use serde_json::{Value, json};
use std::{
    env,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use std::{path::PathBuf, sync::Mutex};
use uuid::Uuid;
const TRACE: &str = "00-0123456789abcdef0123456789abcdef-2222222222222222-01";

fn config() -> Config {
    Config {
        server_url: "https://example.invalid/".into(),
        token: "test-token".into(),
        service: "orders-rust".into(),
        environment: "testing".into(),
        deploy: "r1".into(),
        trust_traceparent: true,
    }
}

fn app(client: Client) -> Application {
    Application::configure()
        .replace_env(Env::default())
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/orders/{id}", |request: Request| async move {
                    assert!(parent(&traceparent(&request).unwrap()).is_some());
                    exception(&request, "OrderUnavailable");
                    Response::new("Temporary failure").with_status(503)
                });
            });
        })
        .with_middleware(move |middleware, _| {
            middleware.api(|group| {
                group.append(client.clone());
            });
        })
        .create()
}

fn reply(code: u16) -> Option<reqwest::Response> {
    Some(
        http::Response::builder()
            .status(code)
            .header("Retry-After", "0")
            .body(reqwest::Body::from(""))
            .unwrap()
            .into(),
    )
}

#[tokio::test]
#[ignore = "run in isolation via cargo test --locked --lib -- --ignored --exact tests::framework_trace"]
async fn framework_trace() {
    let dir = env::var_os("OWL_FRAMEWORK_RUN").map(PathBuf::from);
    let upstream = dir
        .as_ref()
        .map(|d| std::fs::read_to_string(d.join("go.txt")).unwrap())
        .unwrap_or_else(|| TRACE.into());
    let live = dir.is_some() && env::var("OWL_RUN_STAGING").as_deref() == Ok("yes");
    let mut cfg = config();
    cfg.service = "inventory-rust".into();
    cfg.deploy.clear();
    cfg.environment = "staging".into();
    let events = Arc::new(Mutex::new(Vec::new()));
    let output = events.clone();
    let client = if live {
        cfg.server_url = env::var("OWL_TEST_ORIGIN").unwrap();
        cfg.token = env::var("OWL_TEST_KEY").unwrap();
        Client::new(cfg)
    } else {
        Client::with_sender(cfg, move |req| {
            let data: Value =
                serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
            output
                .lock()
                .unwrap()
                .extend(data["records"].as_array().unwrap().iter().cloned());
            std::future::ready(reply(200))
        })
    }
    .unwrap();
    let app = client
        .install(
            Application::configure()
                .replace_env(Env::from_iter([("LOG_LEVEL", "warn")]))
                .with_routing(|routing, _| {
                    routing.routes(|route| {
                        route.post("/sdk/inventory/{id}", || async {
                            if env::var_os("OWL_FRAMEWORK_RUN").is_none() {
                                crate::identify("42", "Ada Example", "ada@example.test");
                            }
                            // Keep the public cache label distinct from the secret path and body markers.
                            laravel::cache::put(
                                "inventory:stock",
                                "SECRET",
                                std::time::Duration::from_secs(60),
                            )
                            .await?;
                            Ok::<_, laravel::Error>("ok")
                        });
                    });
                }),
        )
        .create();
    let logs = app.init_logging().unwrap();
    app.post("/sdk/inventory/PRIVATE?token=SECRET")
        .body("test")
        .header("content-length", "4")
        .header("traceparent", upstream.clone())
        .header("accept", "application/json")
        .header("authorization", "Bearer SECRET")
        .header("cookie", "SECRET")
        .await
        .assert_ok();
    drop(logs);
    client.flush().await.unwrap();
    let stats = client.stats();
    println!("Rust accepted {} dropped {}", stats.sent, stats.dropped);
    assert!(stats.sent >= 2 && stats.dropped == 0);
    if !live {
        let events = events.lock().unwrap();
        let request = events.iter().find(|e| e["t"] == "request").unwrap();
        if dir.is_none() {
            let profile = events.iter().find(|e| e["t"] == "user").unwrap();
            assert_eq!(profile["id"], "42");
            assert_eq!(request["user"], profile["id"]);
            assert_eq!(profile["name"], "Ada Example");
            assert_eq!(profile["email"], "ada@example.test");
        }
        assert_eq!(request["request_size"], 4);
        assert_eq!(request["cache_events"], 1);
        assert_eq!(request["response_size"], 2);
        assert_eq!(request["headers"]["accept"][0], "application/json");
        assert!(request["response_headers"]["content-type"][0].is_string());
        assert_eq!(request["laravel_version"], laravel::VERSION);
        assert_eq!(request["runtime"], "rust");
        assert_eq!(request["runtime_version"], env!("OWL_RUSTC_VERSION"));
        assert!(request["server"].is_string());
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert!(request["peak_memory_usage"].as_u64().unwrap() > 0);
        assert_eq!(request["route_path"], "/sdk/inventory/{id}");
        assert_eq!(request["trace_id"], &upstream[3..35]);
        assert_eq!(request["parent_span"], &upstream[36..52]);
        let cache = events.iter().find(|e| e["t"] == "cache-event").unwrap();
        assert_eq!(cache["parent_span"], request["span"]);
        let expected = if env::var("LARAOWL_CAPTURE_CACHE_KEYS").as_deref() == Ok("false")
            || env::var("LARAOWL_REDACT_FIELDS").as_deref() == Ok("cache.key")
        {
            "[redacted]"
        } else {
            "inventory:stock"
        };
        assert_eq!(cache["key"], expected);
        let data = serde_json::to_string(&*events).unwrap();
        assert!(!data.contains("PRIVATE") && !data.contains("SECRET"));
        if let Some(dir) = dir {
            std::fs::write(dir.join("rust.json"), data).unwrap();
        }
    }
}

use super::*;
use crate::telemetry::metrics;
use std::sync::atomic::Ordering::Relaxed;
#[tokio::test]
#[ignore = "run with explicit sampling and retry configuration"]
async fn parity_settings() {
    use std::sync::atomic::AtomicUsize;
    let count = Arc::new(AtomicUsize::new(0));
    let sent = count.clone();
    let client = Client::with_sender(config(), move |req| {
        let raw: Value = serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(raw["records"].as_array().unwrap().len(), 1);
        assert_eq!(raw["records"][0]["status_code"], 500);
        let n = sent.fetch_add(1, Relaxed);
        std::future::ready(Some(
            http::Response::builder()
                .status(if n == 19 { 200 } else { 503 })
                .header("retry-after", "0")
                .body("")
                .unwrap()
                .into(),
        ))
    })
    .unwrap();
    client.enqueue(json!({"t":"request","status_code":200}));
    client.enqueue(json!({"t":"user","id":"100"}));
    client.enqueue(json!({"t":"query"}));
    client.enqueue(json!({"t":"request","status_code":500}));
    client.flush().await.unwrap();
    assert_eq!(count.load(Relaxed), 20);
    assert_eq!(client.stats().sent, 1);
    assert!(metrics::sql("SELECT * FROM posts WHERE id = ?"));
    assert!(!metrics::sql("SELECT 'private'"));
    assert!(!metrics::sql("SELECT 12345"));
}

#[tokio::test]
#[ignore = "run as a separate application with sync queue"]
async fn automatic_monitoring() {
    use laravel::testing::MakesConsoleRequests;
    let data = Arc::new(Mutex::new(Vec::new()));
    let out = data.clone();
    let client = Client::with_sender(config(), move |req| {
        let batch: Value = serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
        out.lock()
            .unwrap()
            .extend(batch["records"].as_array().unwrap().iter().cloned());
        std::future::ready(reply(200))
    })
    .unwrap();
    let app = client
        .install(
            Application::configure()
                .replace_env(Env::from_iter([
                    ("LOG_LEVEL", "warn"),
                    ("QUEUE_CONNECTION", "sync"),
                ]))
                .with_routing(|routing, _| {
                    routing.api(|route| {
                        route.get("/parity", || async { "ok" });
                    });
                }),
        )
        .create();
    let logs = app.init_logging().unwrap();
    app.get("/api/parity").await.assert_status(200);
    app.command("schedule:run").await.assert_successful();
    client
        .audit_project(std::path::Path::new("."), false, true)
        .unwrap();
    drop(logs);
    client.flush().await.unwrap();
    let events = data.lock().unwrap();
    assert!(events.iter().any(|e|e["t"]=="security-audit"&&e["payload"]["hashes"]["Cargo.toml"].is_string()));
    assert!(
        events
            .iter()
            .any(|e| e["t"] == "queue-depth" && e["payload"]["queues"][0]["queue"] == "orders")
    );
    let r = events.iter().find(|e| e["t"] == "request").unwrap();
    for k in ["before_middleware", "action", "after_middleware"] {
        assert!(r[k].is_u64(), "missing {k}");
    }
}

#[tokio::test]
async fn dependency_delivery() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let out = events.clone();
    let client = Client::with_sender(config(), move |req| {
        let batch: Value = serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
        out.lock()
            .unwrap()
            .extend(batch["records"].as_array().unwrap().iter().cloned());
        std::future::ready(reply(200))
    })
    .unwrap();
    client.report_dependencies();
    client.report_dependencies();
    client.flush().await.unwrap();
    let data = events.lock().unwrap();
    assert_eq!(data.len(), 2);
    let initial = &data[0]["payload"]["inventory_v1"];
    assert_eq!(initial["instance"].as_str().unwrap().len(), 64);
    assert!(!initial["items"].as_array().unwrap().is_empty());
    let heartbeat = &data[1]["payload"]["inventory_v1"];
    assert_eq!(initial["digest"], heartbeat["digest"]);
    assert!(heartbeat.get("items").is_none());
}

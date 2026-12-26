use super::*;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
#[tokio::test]
async fn real_laravel_route_and_retry() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    let client = Client::with_sender(config(), move |req| {
        let mut log = log.lock().unwrap();
        let code = if log.is_empty() { 503 } else { 200 };
        log.push(req);
        std::future::ready(reply(code))
    })
    .unwrap();
    let app = app(client.clone());
    let upstream = env::var_os("OWL_TEST_CAPTURE")
        .map(|dir| std::fs::read_to_string(PathBuf::from(dir).join("parent.txt")).unwrap())
        .unwrap_or_else(|| TRACE.to_owned());
    app.get("/api/orders/PRIVATE?token=SECRET")
        .header("traceparent", &upstream)
        .header("Authorization", "Bearer PRIVATE")
        .await
        .assert_status(503);
    client.flush().await.unwrap();
    assert_eq!(
        client.stats(),
        Stats {
            sent: 2,
            dropped: 0
        }
    );
    let requests = requests.lock().unwrap();
    let body = |r: &reqwest::Request| r.body().unwrap().as_bytes().unwrap().to_vec();
    assert_eq!(body(&requests[0]), body(&requests[1]));
    assert_eq!(requests[0].headers(), requests[1].headers());
    let mut records = Vec::new();
    for req in requests.iter().skip(1) {
        assert_eq!(req.method(), "POST");
        assert_eq!(req.url().as_str(), "https://example.invalid/api/records");
        assert_eq!(req.headers()["authorization"], "Bearer test-token");
        assert_eq!(req.headers()["content-type"], "application/json");
        let id = req.headers()["x-laraowl-batch-id"].to_str().unwrap();
        Uuid::parse_str(id).unwrap();
        let data = String::from_utf8(body(req)).unwrap();
        assert!(
            !data.contains("SECRET") && !data.contains("PRIVATE") && !data.contains("test-token")
        );
        let payload: Value = serde_json::from_str(&data).unwrap();
        records.extend(payload["records"].as_array().unwrap().iter().cloned());
        if let Some(dir) = env::var_os("OWL_TEST_CAPTURE") {
            std::fs::write(PathBuf::from(dir).join(format!("rust-{id}.json")), data).unwrap();
        }
    }
    assert_eq!(records[0]["t"], "exception");
    assert_eq!(records[1]["t"], "request");
    assert_eq!(records[1]["route_path"], "/api/orders/{id}");
    assert_eq!(records[1]["status_code"], 503);
    assert_eq!(records[1]["trace_id"], &TRACE[3..35]);
    assert_eq!(records[1]["parent_span"], &upstream[36..52]);
    assert_eq!(records[0]["span"], records[1]["span"]);
    assert_ne!(records[0]["event_id"], records[1]["event_id"]);
}

#[tokio::test]
async fn reject_permanent_errors_and_ignore_untrusted_parent() {
    let mut cfg = config();
    cfg.trust_traceparent = false;
    let client = Client::with_sender(cfg, |req| {
        let data = std::str::from_utf8(req.body().unwrap().as_bytes().unwrap()).unwrap();
        assert!(!data.contains("parent_span") && !data.contains(&TRACE[3..35]));
        std::future::ready(reply(401))
    })
    .unwrap();
    app(client.clone())
        .get("/api/orders/7")
        .header("traceparent", TRACE)
        .await
        .assert_status(503);
    client.flush().await.unwrap();
    assert_eq!(
        client.stats(),
        Stats {
            sent: 0,
            dropped: 2
        }
    );
}

#[tokio::test]
async fn bounded_queue() {
    let client = Client::with_sender(config(), |_| std::future::ready(reply(200))).unwrap();
    for i in 0..5044 {
        client.enqueue(json!({"n":i}));
    }
    client.flush().await.unwrap();
    assert_eq!(
        client.stats(),
        Stats {
            sent: 5000,
            dropped: 44
        }
    );
    let empty = Client::new(config()).unwrap();
    empty.flush().await.unwrap();
    assert!(parent("00-00000000000000000000000000000000-1111111111111111-01").is_none());
}

// Laravel installs a process-global subscriber. Run this in its own test process.
#[test]
fn synchronous_laravel_startup_and_shutdown() {
    let client = Client::with_sender(config(), |_| std::future::ready(reply(200))).unwrap();
    client.enqueue(json!({"t":"log"}));
    client
        .flush_blocking(std::time::Duration::from_secs(3))
        .unwrap();
    assert_eq!(
        client.stats(),
        Stats {
            sent: 1,
            dropped: 0
        }
    );
}

#[tokio::test]
async fn batch_size_compression_and_drain() {
    use std::io::Read;
    let calls = Arc::new(AtomicU64::new(0));
    let seen = calls.clone();
    let client = Client::with_sender(config(), move |req| {
        let n = seen.fetch_add(1, Relaxed);
        let bytes = req.body().unwrap().as_bytes().unwrap();
        let mut json = Vec::new();
        if req.headers().contains_key("content-encoding") {
            flate2::read::GzDecoder::new(bytes)
                .read_to_end(&mut json)
                .unwrap();
        }
        let records: Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(records["records"].as_array().unwrap().len(), 500);
        let pending = seen.clone();
        async move {
            if n == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                assert_eq!(pending.load(Relaxed), 2);
            }
            reply(200)
        }
    })
    .unwrap();
    for _ in 0..1000 {
        client.enqueue(json!({"t":"log","message":"test synthetic batch record"}));
    }
    client.flush().await.unwrap();
    assert_eq!(calls.load(Relaxed), 2);
    assert_eq!(client.stats().sent, 1000);
}
#[tokio::test]
async fn deadline_then_plain_retry_with_same_id() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let client = Client::with_sender(config(), move |req| {
        let mut guard = seen.lock().unwrap();
        guard.push((
            req.headers()["x-laraowl-batch-id"].clone(),
            req.headers().contains_key("content-encoding"),
        ));
        std::future::ready(reply(if guard.len() == 1 { 415 } else { 200 }))
    })
    .unwrap();
    for _ in 0..400 {
        client.enqueue(json!({"t":"log","message":"test synthetic batch record"}));
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(calls.lock().unwrap().is_empty());
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while client.stats().sent < 400 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, calls[1].0);
    assert!(calls[0].1 && !calls[1].1);
}

#[tokio::test]
async fn batch_limit_includes_json_envelope() {
    let client = Client::with_sender(config(), |_| std::future::ready(reply(200))).unwrap();
    let mut event = json!({"t":"custom-event","data":""});
    let available = crate::transport::MAX_RECORD_BYTES - serde_json::to_vec(&event).unwrap().len();
    event["data"] = json!("x".repeat(available));
    client.enqueue(event.clone());
    event["data"] = json!("x".repeat(available + 1));
    client.enqueue(event);
    client.flush().await.unwrap();
    assert_eq!(
        client.stats(),
        Stats {
            sent: 1,
            dropped: 1
        }
    );
}

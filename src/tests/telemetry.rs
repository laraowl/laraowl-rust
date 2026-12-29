use super::*;
use crate::SecurityAudit;
#[tokio::test]
async fn export_contract() {
    use opentelemetry::{
        KeyValue,
        trace::{Span as _, SpanKind, Tracer as _, TracerProvider as _},
    };
    let spans: Value =
        serde_json::from_str(include_str!("../../tests/fixtures/spans.json")).unwrap();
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
    let provider = client.provider();
    let tracer = provider.tracer("test");
    let attrs = |s: &Value| {
        s["attrs"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| KeyValue::new(k.clone(), v.as_str().unwrap().to_owned()))
            .collect::<Vec<_>>()
    };
    for s in spans.as_array().unwrap() {
        let kind = match s["kind"].as_str().unwrap() {
            "server" => SpanKind::Server,
            "consumer" => SpanKind::Consumer,
            "client" => SpanKind::Client,
            _ => SpanKind::Internal,
        };
        let mut span = tracer
            .span_builder(s["name"].as_str().unwrap().to_owned())
            .with_kind(kind)
            .with_attributes(attrs(s))
            .start(&tracer);
        if let Some(events) = s["events"].as_array() {
            for e in events {
                span.add_event(e["name"].as_str().unwrap().to_owned(), attrs(e));
            }
        }
        span.end();
    }
    client
        .audit(SecurityAudit {
            hashes: std::collections::BTreeMap::from([(
                "manifest",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            )]),
            debug: false,
            session_secure: true,
            directory_listing: false,
            suspicious_files: vec![],
            dependencies: 10,
        })
        .unwrap();
    provider.shutdown().unwrap();
    client.flush().await.unwrap();
    let data = data.lock().unwrap();
    assert_eq!(data.len(), 17);
    assert_eq!(client.stats().dropped, 0);
    let raw = serde_json::to_string(&*data).unwrap();
    assert!(raw.contains("catalog:42"));
    let custom = data.iter().find(|r| r["t"] == "custom-event").unwrap();
    assert_eq!(custom["properties"], json!({"currency":"USD"}));
    assert!(!raw.contains("SECRET"));
    if let Some(dir) = env::var_os("OWL_CONTRACT_RUN") {
        std::fs::write(PathBuf::from(dir).join("rust.json"), raw).unwrap();
    }
}

#[tokio::test]
#[ignore = "run with explicit header redaction in tests/isolated.sh"]
async fn header_privacy() {
    use opentelemetry::{
        KeyValue,
        trace::{Span as _, SpanKind, Tracer as _, TracerProvider as _},
    };
    let output = Arc::new(Mutex::new(Vec::new()));
    let sink = output.clone();
    let client = Client::with_sender(config(), move |req| {
        let batch: Value = serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
        sink.lock().unwrap().push(batch["records"][0].clone());
        std::future::ready(reply(200))
    })
    .unwrap();
    let provider = client.provider();
    let tracer = provider.tracer("header-test");
    let mut span = tracer
        .span_builder("GET /orders/{id?}")
        .with_kind(SpanKind::Server)
        .with_attributes([
            KeyValue::new("http.request.method", "GET"),
            KeyValue::new("http.route", "/orders/{id?}"),
            KeyValue::new("laraowl.headers.accept", "SECRET"),
            KeyValue::new("laraowl.headers.accept", "SECRET2"),
            KeyValue::new("laraowl.response_headers.accept", "SECRET3"),
            KeyValue::new("laraowl.headers.cookie", "SECRET4"),
            KeyValue::new("laraowl.response_headers.content-type", "text/plain"),
            KeyValue::new("laraowl.headers.content-length", "7"),
            KeyValue::new("laraowl.headers.content-encoding", "bad\r\nSECRET"),
            KeyValue::new("laraowl.action", 42_i64),
        ])
        .start(&tracer);
    span.end();
    provider.shutdown().unwrap();
    client.flush().await.unwrap();
    let records = output.lock().unwrap();
    assert_eq!(records.len(), 1);
    let event = &records[0];
    assert_eq!(event["route_path"], "/orders/{id?}");
    assert_eq!(event["action"], 42);
    assert_eq!(event["headers"], json!({"content-length":["7"]}));
    assert_eq!(
        event["response_headers"],
        json!({"content-type":["text/plain"]})
    );
    assert!(!event.to_string().contains("SECRET"));
}

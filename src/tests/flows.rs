use super::*;
#[tokio::test]
async fn flow_acknowledgement() {
    let client = Client::with_sender(config(), |req| {
        let path = req.url().path().strip_prefix("/api/flows/").unwrap();
        assert!(matches!(path, "events" | "health"));
        let raw = req.body().unwrap().as_bytes().unwrap();
        let data: Value = serde_json::from_slice(raw).unwrap();
        assert_eq!(data["service"], "orders-rust");
        assert!(data.get("records").is_none());
        if let Some(dir) = env::var_os("OWL_CONTRACT_RUN") {
            std::fs::write(PathBuf::from(dir).join(format!("rust-{path}.flow")), raw).unwrap();
        }
        std::future::ready(reply(200))
    })
    .unwrap();
    let event = FlowEvent {
        run_id: "test-1",
        event_id: "rust1",
        step: "delivered",
        attempt: 1,
        trace_id: Some(&TRACE[3..35]),
        occurred_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64,
    };
    client.flow(event).await.unwrap();
    client.flow_health(true).await.unwrap();
    let denied = Client::with_sender(config(), |_| std::future::ready(reply(401))).unwrap();
    assert!(denied.flow_health(true).await.is_err());
}

use laraowl::{Client, Config, Stats};

#[tokio::test]
async fn empty_client_drains_without_network_traffic() {
    let client = Client::new(Config {
        server_url: "https://example.invalid".into(),
        token: "synthetic-token".into(),
        service: "integration".into(),
        environment: "testing".into(),
        deploy: "test".into(),
        trust_traceparent: false,
    })
    .unwrap();
    client.flush().await.unwrap();
    assert_eq!(
        client.stats(),
        Stats {
            sent: 0,
            dropped: 0
        }
    );
}

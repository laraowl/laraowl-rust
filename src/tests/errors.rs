use super::*;
use crate::RequestDetails;
#[tokio::test]
#[ignore = "process-global logging, run via tests/isolated.sh"]
async fn framework_error() {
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
    let reporter = client.clone();
    let provider = client.provider();
    let app = Application::configure()
        .replace_env(Env::from_iter([("LOG_LEVEL", "off")]))
        .with_schedule(|schedule, _| {
            schedule.call(|| async { Ok(()) }).name("cleanup");
        })
        .with_errors(move |errors, _| {
            errors.report_all(move |error| reporter.report(error));
        })
        .with_middleware(|m, _| {
            m.prepend(RequestDetails);
        })
        .with_logging(move |logging, _| {
            logging.tracer_provider(provider);
        })
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get("/failed", || async {
                    if std::env::var_os("OWL_ISSUE_FIXTURE").is_some() {
                        return Err::<(), _>(reservation_failure());
                    }
                    Err::<(), _>(laravel::Error::msg("SECRET"))
                });
            });
        })
        .create();
    let logs = app.init_logging().unwrap();
    app.get("/failed").await.assert_status(500);
    app.command("schedule:run").await.assert_successful();
    drop(logs);
    client.flush().await.unwrap();
    let events = data.lock().unwrap();
    let request = events.iter().find(|e| e["t"] == "request").unwrap();
    let error = events.iter().find(|e| e["t"] == "exception").unwrap();
    assert_eq!(request["span"], error["span"]);
    if let Ok(out) = std::env::var("OWL_ISSUE_FIXTURE") {
        assert_eq!(error["message"], "Stock reservation failed");
        assert!(error["stack"][0]["code"].is_object());
        std::fs::write(out, serde_json::to_vec(&[request, error]).unwrap()).unwrap();
    }
    assert_eq!(error["runtime"], "rust");
    assert_eq!(error["laravel_version"], laravel::VERSION);
    assert!(error["runtime_version"].is_string());
    assert!(
        events
            .iter()
            .any(|e| e["t"] == "command" && e["exit_code"] == 0)
    );
    assert!(events.iter().any(|e| e["t"] == "scheduled-task"
        && e["status"] == "processed"
        && e["name"] == "cleanup"));
    assert_eq!(events.iter().filter(|e| e["t"] == "exception").count(), 1);
    assert!(!serde_json::to_string(&*events).unwrap().contains("SECRET"));
}

fn reservation_failure() -> laravel::Error {
    let message = "Stock reservation failed";
    laravel::Error::msg(message)
}

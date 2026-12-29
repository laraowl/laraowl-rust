use crate::Config;
use crate::context::release;
use crate::diagnostics;
use crate::security::SecurityMac;
use crate::settings;
use crate::telemetry::metrics;
use crate::transport;
use crate::transport::spool;
use hmac::KeyInit;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
#[derive(Default)]
pub(crate) struct Counters {
    pub(crate) buffered: AtomicU64,
    pub(crate) sent: AtomicU64,
    pub(crate) dropped: AtomicU64,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Stats {
    pub sent: u64,
    pub dropped: u64,
}
pub(crate) enum Message {
    Event(Vec<u8>),
    Flow(&'static str, Value, oneshot::Sender<bool>),
    Flush(oneshot::Sender<()>),
}

pub(crate) struct Inner {
    pub(crate) inventory: std::sync::Mutex<Option<(String, std::time::Instant)>>,
    pub(crate) metrics: metrics::Metrics,
    pub(crate) exposure_key: Option<String>,
    pub(crate) security_mac: Option<SecurityMac>,
    pub(crate) server: Option<String>,
    pub(crate) service: String,
    pub(crate) environment: String,
    pub(crate) release: Value,
    pub(crate) trust_traceparent: bool,
    pub(crate) queue: mpsc::Sender<Message>,
    pub(crate) counts: Arc<Counters>,
}

#[derive(Clone)]
pub struct Client(pub(crate) Arc<Inner>);

impl Client {
    /// Construct once. Before Laravel starts Tokio, use a dedicated background thread.
    pub fn new(config: Config) -> Result<Self, &'static str> {
        if !settings::enabled() {
            let (queue, _) = mpsc::channel(1);
            return Ok(Self(Arc::new(Inner {
                inventory: Default::default(),
                metrics: metrics::Metrics::default(),
                server: None,
                exposure_key: None,
                security_mac: None,
                service: String::new(),
                environment: String::new(),
                release: Value::Null,
                trust_traceparent: false,
                queue,
                counts: Arc::new(Counters::default()),
            })));
        }
        let http = transport::http_client()?;
        Self::with_sender(config, move |req| {
            let http = http.clone();
            async move { http.execute(req).await.ok() }
        })
    }

    pub(crate) fn with_sender<F>(
        config: Config,
        send: impl Fn(reqwest::Request) -> F + Send + Sync + 'static,
    ) -> Result<Self, &'static str>
    where
        F: Future<Output = Option<reqwest::Response>> + Send + 'static,
    {
        if config.service.trim().is_empty()
            || config.service.len() > 128
            || config.environment.len() > 64
            || config.deploy.len() > 128
        {
            return Err("Invalid LaraOwl service metadata");
        }
        let mut transport = transport::Transport::new(&config.server_url, &config.token)?;
        transport.spool = spool::Spool::from_env(&config)?;
        transport.pending = spool::Spool::records(&config)?;
        let (queue, rx) = mpsc::channel(settings::limits().0);
        let counts = Arc::new(Counters::default());
        let worker = transport.run(rx, counts.clone(), send);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(worker);
        } else {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| "Could not create LaraOwl runtime")?;
            std::thread::Builder::new()
                .name("laraowl".into())
                .spawn(move || runtime.block_on(worker))
                .map_err(|_| "Could not start LaraOwl worker")?;
        }
        Ok(Self(Arc::new(Inner {
            inventory: Default::default(),
            metrics: metrics::Metrics::default(),
            server: crate::context::system::server_name(),
            exposure_key: (diagnostics::enabled("LARAOWL_DETECT_TOKEN_EXPOSURE")
                && crate::security::capturing()
                && config.token.len() == 56
                && config.token.starts_with("owl_ing_"))
            .then(|| config.token.clone()),
            security_mac: if config.token.trim().is_empty() {
                None
            } else {
                SecurityMac::new_from_slice(config.token.as_bytes()).ok()
            },
            service: config.service,
            environment: config.environment,
            release: release::discover(config.deploy),
            trust_traceparent: config.trust_traceparent,
            queue,
            counts,
        })))
    }
    pub fn stats(&self) -> Stats {
        Stats {
            sent: self.0.counts.sent.load(Relaxed),
            dropped: self.0.counts.dropped.load(Relaxed),
        }
    }
    /// Wait for events already queued. Inspect stats for delivery failures.
    pub async fn flush(&self) -> Result<(), &'static str> {
        if !settings::enabled() {
            return Ok(());
        }
        let (tx, rx) = oneshot::channel();
        self.0
            .queue
            .send(Message::Flush(tx))
            .await
            .map_err(|_| "LaraOwl worker stopped")?;
        rx.await.map_err(|_| "LaraOwl worker stopped")
    }
    /// Drain after Application::run returns, outside any Tokio runtime.
    pub fn flush_blocking(&self, timeout: std::time::Duration) -> Result<(), &'static str> {
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err("Use flush().await inside Tokio");
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|_| "Could not create shutdown runtime")?;
        runtime.block_on(async {
            tokio::time::timeout(timeout, self.flush())
                .await
                .map_err(|_| "LaraOwl flush timed out")?
        })
    }

    pub(crate) fn enqueue(&self, mut event: Value) {
        if !settings::enabled()
            || !metrics::sample(&event)
            || !diagnostics::user::filter(&mut event)
        {
            return;
        }
        diagnostics::prepare(&mut event);
        let Ok(mut raw) = serde_json::to_vec(&event) else {
            self.0.counts.dropped.fetch_add(1, Relaxed);
            return;
        };
        crate::security::mask_ingest_keys(&mut raw);
        let size = raw.len() as u64;
        if self.0.counts.buffered.fetch_add(size, Relaxed) + size > 16 << 20
            || size > transport::MAX_RECORD_BYTES as u64
            || self.0.queue.try_send(Message::Event(raw)).is_err()
        {
            self.0.counts.buffered.fetch_sub(size, Relaxed);
            self.0.counts.dropped.fetch_add(1, Relaxed);
        }
    }
}

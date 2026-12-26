use super::{retry::retry_delay, spool};
use reqwest::{
    Client, Url,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, RETRY_AFTER},
    redirect::Policy,
};
use serde_json::Value;
use std::{io::Write, sync::atomic::AtomicBool};
use std::{sync::atomic::Ordering::Relaxed, time::Duration};
use uuid::Uuid;
pub(crate) struct Transport {
    pub(crate) pending: Option<spool::Spool>,
    plain: AtomicBool,
    pub(crate) spool: Option<spool::Spool>,
    pub(crate) endpoint: Url,
    auth: HeaderValue,
}

pub(crate) fn http_client() -> Result<Client, &'static str> {
    Client::builder()
        .tls_backend_native()
        .timeout(crate::settings::limits().1)
        .redirect(Policy::none())
        .build()
        .map_err(|_| "HTTP initialization failed")
}

impl Transport {
    pub fn new(server: &str, token: &str) -> Result<Self, &'static str> {
        let invalid = "Invalid LaraOwl server URL (HTTPS required outside loopback)";
        let mut url = Url::parse(server).map_err(|_| invalid)?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !(url.scheme() == "https" || url.scheme() == "http" && local)
            || !url.has_host()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.password().is_some()
            || !url.username().is_empty()
        {
            return Err(invalid);
        }
        url.set_path(&format!("{}/api/records", url.path().trim_end_matches('/')));
        if token.is_empty() || token.len() > 64 || token.contains(char::is_whitespace) {
            return Err("Invalid LaraOwl token");
        }
        let mut auth = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| "Invalid LaraOwl token")?;
        auth.set_sensitive(true);
        Ok(Self {
            spool: None,
            pending: None,
            plain: AtomicBool::new(false),
            endpoint: url,
            auth,
        })
    }

    pub(crate) async fn flow<F: Future<Output = Option<reqwest::Response>>>(
        &self,
        route: &str,
        data: Value,
        send: &impl Fn(reqwest::Request) -> F,
    ) -> bool {
        let mut url = self.endpoint.clone();
        url.set_path(&format!(
            "{}/flows/{route}",
            self.endpoint.path().trim_end_matches("/records")
        ));
        self.deliver(
            &url,
            data.to_string().as_bytes(),
            &Uuid::new_v4().to_string(),
            false,
            send,
        )
        .await
            == Some(true)
    }

    // None is a transient failure eligible for disk replay.
    pub(crate) async fn deliver<F: Future<Output = Option<reqwest::Response>>>(
        &self,
        endpoint: &Url,
        raw: &[u8],
        batch: &str,
        telemetry: bool,
        send: &impl Fn(reqwest::Request) -> F,
    ) -> Option<bool> {
        let mut compressed = None;
        if telemetry && raw.len() >= 16384 && !self.plain.load(Relaxed) {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            if encoder.write_all(raw).is_ok()
                && let Ok(gz) = encoder.finish()
                && gz.len() < raw.len()
            {
                compressed = Some(gz);
            }
        }
        let attempts = if crate::diagnostics::enabled("LARAOWL_QUEUE_RETRY") {
            20
        } else {
            3
        };
        let mut request = reqwest::Request::new(reqwest::Method::POST, endpoint.clone());
        let headers = request.headers_mut();
        headers.insert(AUTHORIZATION, self.auth.clone());
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(
            "X-Laraowl-Batch-Id",
            HeaderValue::from_str(batch).expect("UUID header"),
        );
        let mut gzip = compressed.is_some();
        if gzip {
            headers.insert(
                reqwest::header::CONTENT_ENCODING,
                HeaderValue::from_static("gzip"),
            );
        }
        *request.body_mut() = Some(compressed.unwrap_or_else(|| raw.to_vec()).into());
        // An in-memory reqwest body is shared across retries.
        let mut attempt = 1;
        while attempt <= attempts {
            let outgoing = request.try_clone()?;
            let result = send(outgoing).await;
            let mut delay = Duration::from_millis(100 * attempt);
            if let Some(response) = result {
                match response.status().as_u16() {
                    200 => return Some(true),
                    415 if gzip => {
                        self.plain.store(true, Relaxed);
                        gzip = false;
                        request
                            .headers_mut()
                            .remove(reqwest::header::CONTENT_ENCODING);
                        *request.body_mut() = Some(raw.to_vec().into());
                        continue;
                    }
                    408 | 429 | 500..=599 => {}
                    _ => return Some(false),
                }
                if let Some(value) = response.headers().get(RETRY_AFTER) {
                    delay = value.to_str().ok().and_then(retry_delay)?;
                }
            }
            if attempt < attempts {
                tokio::time::sleep(delay).await;
            }
            attempt += 1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Transport, retry_delay};
    #[test]
    fn reject_invalid_config_and_long_delays() {
        for url in [
            "http://example.com",
            "https://user:secret@example.com",
            "https://example.com?x=y",
            "file:///tmp",
        ] {
            assert!(Transport::new(url, "test").is_err());
        }
        assert!(Transport::new("https://example.com", "").is_err());
        assert_eq!(retry_delay("3"), None);
        assert_eq!(retry_delay("1"), Some(Duration::from_secs(1)));
        assert_eq!(retry_delay("bad"), None);
    }
}

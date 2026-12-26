use crate::diagnostics;
use std::time::Duration;
use std::time::SystemTime;
pub(crate) fn retry_delay(value: &str) -> Option<Duration> {
    let wait = value
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
        .or_else(|| {
            Some(
                httpdate::parse_http_date(value)
                    .ok()?
                    .duration_since(SystemTime::now())
                    .unwrap_or_default(),
            )
        })?;
    (wait
        <= Duration::from_secs(if diagnostics::enabled("LARAOWL_QUEUE_RETRY") {
            300
        } else {
            2
        }))
    .then_some(wait)
}

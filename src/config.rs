use std::env;
pub struct Config {
    pub server_url: String,
    pub token: String,
    pub service: String,
    pub environment: String,
    pub deploy: String,
    /// Only for ingress that replaces untrusted trace headers.
    pub trust_traceparent: bool,
}

impl Config {
    pub fn from_env() -> Self {
        let read = |name| env::var(name).unwrap_or_default();
        let option = |name, default: &str| {
            env::var(name)
                .ok()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| default.to_owned())
        };
        Self {
            server_url: option("LARAOWL_SERVER_URL", "https://app.laraowl.com"),
            token: read("LARAOWL_TOKEN"),
            service: option("LARAOWL_SERVICE_NAME", "laravel-rust"),
            environment: option("LARAOWL_ENVIRONMENT", &option("APP_ENV", "production")),
            deploy: String::new(),
            trust_traceparent: read("LARAOWL_ACCEPT_TRACEPARENT") == "true",
        }
    }
}

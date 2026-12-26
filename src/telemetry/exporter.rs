//! Convert only known Laravel operations and explicitly allowed attributes.
//! Query templates and filtered diagnostic text respect client capture settings.
use crate::Client;
use opentelemetry_sdk::{
    error::OTelSdkResult,
    trace::{SdkTracerProvider, SpanData, SpanExporter},
};
struct Exporter(Client);
impl std::fmt::Debug for Exporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LaraOwlExporter")
    }
}
impl Client {
    /// Install with logging.tracer_provider(). Do not also register the request middleware.
    pub fn provider(&self) -> SdkTracerProvider {
        SdkTracerProvider::builder()
            .with_simple_exporter(Exporter(self.clone()))
            .build()
    }
}
impl SpanExporter for Exporter {
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        for span in batch {
            super::events::capture(&self.0, span);
        }
        Ok(())
    }
}

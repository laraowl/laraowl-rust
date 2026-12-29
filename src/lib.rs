//! Native Laravel Rust monitoring via a tracer provider or request middleware.
//! Start with [run] for automatic setup or [Client::install] for custom configuration.
mod client;
mod config;
mod context;
mod diagnostics;
mod laravel;
mod monitoring;
mod security;
mod settings;
mod telemetry;
mod transport;

pub use client::{Client, Stats};
pub use config::Config;
pub use diagnostics::user::identify;
pub use laravel::{
    middleware::{exception, report_exception, traceparent},
    request::RequestDetails,
    run,
};
pub use monitoring::{audit::SecurityAudit, flow::FlowEvent};
pub use security::{SecurityEvent, security_event};

#[cfg(test)]
mod tests;

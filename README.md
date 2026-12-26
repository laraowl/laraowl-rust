# LaraOwl for Rust

Trace Laravel Rust requests, queries, jobs and errors in LaraOwl. The repository is `laraowl-rust` and the crate name is `laraowl`.

**Requirements** · Rust 1.99 or later · Tested with `laravel-rust` 0.3.0

## Configure the service

Create an ingestion key under **Project Settings → API Keys**. For LaraOwl Cloud, set the token in the process environment before startup.

```dotenv
LARAOWL_TOKEN=your-project-ingestion-key
```

The default endpoint is `https://app.laraowl.com`. For Community, staging or private deployments, set `LARAOWL_SERVER_URL` to your own base URL before setting the token. HTTP is allowed only on loopback. The service defaults to `laravel-rust` and the environment to `APP_ENV` or `production`. Use `LARAOWL_SERVICE_NAME` and `LARAOWL_ENVIRONMENT` to override these values.

## Connect Laravel Rust

Run this from the application directory containing `Cargo.toml`.

```sh
cargo add laraowl --git https://github.com/laraowl/laraowl-rust.git
```

Pass the configured application builder to `laraowl::run` in place of the final `.run()` call. This wires up the provider, starts delivery and drains pending events at shutdown. The application still runs if monitoring cannot be configured.

```rust
fn main() -> std::process::ExitCode {
    let builder = laravel::Application::configure();
    laraowl::run(builder)
}
```

For custom setup use `Client::new(Config::from_env())` and `client.install(builder)`. Inside an existing Tokio runtime await `client.flush()` before shutdown.

## Privacy and diagnostics

**Source code excerpts are off by default.** All other `LARAOWL_CAPTURE_*` switches default to `true`, including filtered SQL templates. Review messages, IP addresses and context before deploying. Set any capture switch to false in the service environment to disable it. Restart the service to apply changes.

Stack frames can include file names and line numbers. For source excerpts, explicitly set `LARAOWL_CAPTURE_SOURCE_CODE=true` and point `LARAOWL_SOURCE_ROOT` at readable files matching the deployed build. Keep stack capture enabled. Header filtering and field redaction still apply. The payload, query and context allowlist starts empty. Set `LARAOWL_PAYLOAD_FIELDS` to approved numeric and boolean field names only.

## User profiles

By default, project members can see the authenticated user's ID, name and email when available. Set these options in the monitored application before sending traffic.

```dotenv
LARAOWL_CAPTURE_USER=true
LARAOWL_CAPTURE_USER_ID=true
LARAOWL_CAPTURE_USER_NAME=true
LARAOWL_CAPTURE_USER_EMAIL=true
LARAOWL_HASH_USER_ID=false
```

Set either of the first two options to `false` to omit the profile and its request references. Name and email can be disabled separately. For pseudonymous tracking, enable `LARAOWL_HASH_USER_ID` and supply a private random `LARAOWL_USER_HASH_KEY`. The SDK uses HMAC-SHA256 and omits name and email. Without a key it omits the identity entirely. Use a different key per project and the same key across services that share an identity namespace.

Changes apply to future telemetry. Previously collected records remain until deleted or expired. Check custom logs and request fields separately.

Laravel Rust reads the authenticated user ID from the web session. When only the user ID is available, call `laraowl::identify(&id, &name, &email)` in your authenticated handler with tracing installed. Existing `user.id`, `user.name` and `user.email` request span attributes also work.

## Inspect a request

After starting the application with `laraowl::run`, visit a route. Open **Requests** in LaraOwl and select an occurrence to check its trace and related events. The SDK reports the Rust compiler version used at build time and the Laravel crate version.

- **Memory** measures peak resident memory for the process on Linux and macOS. Concurrent requests share this value.
- **Response size** stays unknown for streams without a known length. The SDK never drains a stream to measure it.
- **Headers** are limited to Accept, Content-Type, Content-Length, Accept-Encoding and Content-Encoding.
- **Server** defaults to the host name. Set `LARAOWL_SERVER_NAME` to override it with a non-sensitive label. Cloud may mask the label.

## Choose what to capture

Register exactly one request integration per service. The framework provider uses Laravel's trace context and sampling. Strip untrusted `traceparent` and `tracestate` at public ingress. Only the standalone middleware uses `LARAOWL_ACCEPT_TRACEPARENT`, which defaults to false. Forward context only to trusted downstream services.

| Record | Source and fields |
| --- | --- |
| Request and outgoing request | HTTP server and client spans, method, template or peer host, status and duration |
| Query, cache, mail | Database operation and collection, cache operation and store, mailer and recipient count |
| Command, scheduled task | Exit code, task name and outcome. The SDK observes tasks that emit spans. |
| Job attempt, queued job | Consumer and publish spans. Use `laraowl.queued` if the producer emits no span. |
| Notification | SMS or notification send span, or `laraowl.notification` with `name` and `channel` |
| Exception | Laravel report hook or `exception` span event with `exception.type` |
| User, log | Authenticated ID and leveled span events, or `laraowl.user` with `id`, optional `name` and `email`, `laraowl.log` with `level` and a static `name` |
| Custom event | `laraowl.custom` with `name` and optional `property.*` label attributes |
| Queue depth, heartbeat | Scheduled queue measurements or `laraowl.depth` with `queue` and `count`, `laraowl.heartbeat` with `slug` and `interval` in minutes |
| Security audit | Scheduled project audit or explicit `owl.audit` with a complete `SecurityAudit` snapshot |

Add explicit events on a sampled OpenTelemetry span. Use `opentelemetry::Context::current().span().add_event("laraowl.custom", vec![opentelemetry::KeyValue::new("name", "InventoryChecked")])` with the `TraceContextExt` trait. For `laraowl.queued`, supply `name`, `id` and `queue`. The [shared fixtures](tests/fixtures/spans.json) list supported attributes.

Use static labels with ASCII letters, digits and `._:-`. Keep labels free of secrets and personal data. The projection excludes bindings, cache keys, unapproved query parameters and recipient addresses. Review the capture options before enabling them.

## Configuration reference

Set these variables in the monitored service before startup. The Laravel scheduler must run for the two scheduled checks.

| Environment variable | Behavior |
| --- | --- |
| `LARAOWL_ENABLED=false` | Disable the integration before constructing the client. Flow sends cannot receive an acknowledgement while disabled. |
| `LARAOWL_INGEST_BUFFER`, `LARAOWL_INGEST_TIMEOUT` | Sender capacity (1–65536, default 5000) and per-attempt timeout in seconds (0.01–60, default 5). |
| `LARAOWL_REDACT_HEADERS`, `LARAOWL_REDACT_FIELDS` | Comma-separated exclusions. These override the header and scalar field allowlists. |
| `LARAOWL_CAPTURE_IP=true` | Capture the Rust request IP. Review proxy settings before deployment. |
| `LARAOWL_CAPTURE_QUERY_STRING=true`, `LARAOWL_CAPTURE_PAYLOAD=true`, `LARAOWL_CAPTURE_CONTEXT=true` | Each switch requires explicit names in `LARAOWL_PAYLOAD_FIELDS`. Only small integers and booleans are supported. Rust reads buffered JSON up to 16 KiB. Supply additional approved fields via `laraowl.payload.<field>` or `laraowl.context.<field>` server span attributes. |
| `LARAOWL_MONITOR_QUEUES=default,orders` | Read pending, delayed and reserved counts every minute on the default connection when the driver supports sizes. |
| `LARAOWL_AUDIT_ROOT=/srv/app` | Once an hour, hash `Cargo.toml` and `Cargo.lock`, estimate dependency counts, read debug and cookie settings and check for exposed manifest names, `.env` and `debug.log` in `public/`. Use a trusted root and one publisher per project. The check does not test directory listing over HTTP. Cloud shadow storage drops audit details. |
| `LARAOWL_CAPTURE_USER=false` | Disable user records and request user IDs. By default use the authenticated ID from the Rust web session or a supported span attribute. |
| `LARAOWL_CAPTURE_LOG_MESSAGES=true` | Send filtered event names for leveled span events. Set to false to redact log messages. |
| `LARAOWL_CAPTURE_SQL=true` | Accept restricted query templates from sanitized `db.query.text` attributes. Set to false to report only operation and collection when the query source does not reliably parameterize SQL. |
| `LARAOWL_SAMPLE_REQUESTS`, `LARAOWL_SAMPLE_COMMANDS`, `LARAOWL_SAMPLE_TASKS`, `LARAOWL_SAMPLE_EXCEPTIONS` | Fraction from 0 to 1, default 1. The decision for each record type uses the trace ID. Other types remain independent. |
| `LARAOWL_KEEP_HTTP_ERRORS=true`, `LARAOWL_KEEP_SLOW_MS=500` | Retain request records with status 400 or above or duration at least the configured threshold. This cannot recover spans already discarded by the framework. |
| `LARAOWL_IGNORE_QUERIES`, `LARAOWL_IGNORE_CACHE`, `LARAOWL_IGNORE_MAIL`, `LARAOWL_IGNORE_NOTIFICATIONS`, `LARAOWL_IGNORE_OUTGOING` | Set a flag to `true` to suppress that category and its count. |

Counters reflect completed child spans and recorded events observed before their parent ends. Web and API group middleware measure time before, inside and after the downstream handler chain. Additional phases require measured `laraowl.bootstrap`, `laraowl.sending` or `laraowl.terminating` attributes in microseconds. Rendering, file operations, hydration and lazy loading require corresponding spans such as `view.render`, `storage.read`, `storage.write`, `model.hydrated` and `model.lazy_load`. The framework does not emit all these spans automatically. Add application instrumentation for missing operations, queue publishers and custom business events.

## Track fulfilment

Call `owl.flow(event).await` from a worker. Use `FlowEvent` with stable run and event IDs, an occurrence time in Unix milliseconds, a positive attempt, optional 32-character trace ID and one of `started`, `paid`, `queued`, `prepared`, `delivered` or `failed`. Send health with `owl.flow_health(true).await`. These methods wait for acknowledgement on the separate `/api/flows` endpoints. Keep the original event in your application outbox until acknowledged.

Set `LARAOWL_FLOW_SPOOL` to a private writable directory for automatic recovery of validated Flow transitions. The SDK writes the event before sending and replays pending files at startup and each minute. Acknowledged files are removed. Use stable IDs for deduplication. A separate directory is derived from the destination, service, environment and key, so drain it before rotating credentials. The files contain event data without the ingestion key. Monitor disk usage during outages.

## Delivery and verification

The SDK starts its own background sender with a bounded 5,000-record queue (16 MiB of encoded events). It sends up to 500 events per batch, after one second or when the payload approaches 4 MiB, with at most two telemetry requests in flight. Bodies of 16 KiB or more use gzip when smaller, with plain JSON fallback on HTTP 415.

Timeouts and transient responses (408, 429 and 5xx) allow up to three attempts with the same batch ID. Set `LARAOWL_QUEUE_RETRY=true` for up to 20 attempts. The per-attempt timeout defaults to five seconds. Queue overflow, permanent rejections or shutdown without a drain can lose records.

Set `LARAOWL_INGEST_SPOOL` to a private directory to retain transient failures on disk for automatic replay on startup and once per minute. The spool stores filtered JSON, scoped to the destination, service, environment and token. Each spool targets at most 64 batches and 32 MiB, with 24-hour expiry. Monitor sent and dropped counters and disk usage separately. Flows use a separate spool.

## Release detection

Set `LARAOWL_RELEASE` to identify a deployment explicitly. Otherwise the SDK looks for an exact Git tag, CI build ID, commit SHA or application version. The SDK checks the application checkout and the root package in its local `Cargo.toml`. For builds without this metadata, set `LARAOWL_COMMIT`, `LARAOWL_BRANCH` and `LARAOWL_REPOSITORY` alongside the release. The legacy `LARAOWL_DEPLOY` variable is also supported.

See the [minimal Laravel application](examples/basic.rs). Import public types from `laraowl` directly. The crate keeps its Laravel adapter, telemetry, delivery, diagnostics and monitoring modules private.

## Test this checkout

```sh
cargo fmt --check
cargo clippy --locked --tests -- -D warnings
cargo test --locked
cargo test --locked --lib -- --ignored --exact tests::framework_trace
bash tests/isolated.sh
```

These tests use synthetic data and local transports.

[Laravel Rust setup guide](https://docs.laraowl.com/laravel-rust) · [Delivery](https://docs.laraowl.com/delivery) · [Privacy](https://docs.laraowl.com/privacy)

## License

[MIT](LICENSE.md)

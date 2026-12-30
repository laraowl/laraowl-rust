# LaraOwl for Rust

> **Upgrading to v0.2.0?** [Follow the upgrade checklist](RELEASE_NOTES.md#upgrade-from-v010). Update Community to v1.5.0 and migrate first, or confirm Cloud accepts security events and inventory. On older receivers, set both `LARAOWL_CAPTURE_SECURITY_EVENTS=false` and `LARAOWL_DEPENDENCY_MONITORING=false` before upgrading. Older servers may reject mixed batches.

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
cargo add laraowl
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

## Activity privacy

Set these options in the monitored service. Each defaults to `true`. Set
`LARAOWL_CAPTURE_CACHE_KEYS=false` to hide cache keys, `LARAOWL_CAPTURE_SERVER=false`
to omit server names or `LARAOWL_CAPTURE_EXECUTION_IDS=false` to omit worker and
execution identifiers. Sensitive cache keys stay redacted. Use
`LARAOWL_CAPTURE_SQL=false` to omit SQL text. Trace and span IDs still link events.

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

## Dependency monitoring

The Laravel Rust integration schedules `laraowl:dependencies` hourly. Keep the scheduler running. With a standalone client, call `client.report_dependencies()` periodically outside request handling. The default report includes the compiler used to build the SDK, the framework and the SDK version.

### Optional Cargo inventory

For more coverage, use Python 3 and `scripts/inventory.py` from the matching LaraOwl Rust SDK checkout. Run the following in Bash in the application directory. Set `SDK_DIR` to the SDK checkout. Select the application's manifest in a workspace and use the target and feature flags of your deployed build.

```bash
set -euo pipefail
: "${SDK_DIR:?Set SDK_DIR to the LaraOwl Rust SDK checkout}"
target="${TARGET:-$(rustc -vV | awk '/^host:/ {print $2}')}"
cargo metadata --locked --manifest-path Cargo.toml --format-version 1 --filter-platform "$target" \
  | python3 "$SDK_DIR/scripts/inventory.py" > laraowl-inventory.json.tmp
mv laraowl-inventory.json.tmp laraowl-inventory.json
```

The helper walks normal dependency edges from the selected root and emits crates.io package names, versions and direct or transitive labels. It excludes path, Git and other registry sources from the output. This describes resolved dependencies, which may differ from linked code.

Deploy the generated JSON alongside the matching binary and set `LARAOWL_CARGO_INVENTORY` to its absolute path in the running service. The SDK reads up to 200,000 bytes and at most 998 extra entries. Avoid manually adding private package names. Inspect the selected instance in Insights after deployment.

| Application setting | Default | Effect |
| --- | --- | --- |
| `LARAOWL_DEPENDENCY_MONITORING` | `true` | Send scheduled inventory reports |
| `LARAOWL_CAPTURE_RUNTIME_VERSIONS` | `true` | Include runtime versions in the inventory |
| `LARAOWL_CAPTURE_DEPENDENCIES` | `true` | Include supported package versions |
| `LARAOWL_INSTANCE_ID` | Automatic | Override the identity of this reporting instance |

Leave `LARAOWL_INSTANCE_ID` unset to use the server name configured by `LARAOWL_SERVER_NAME`, then the hostname when available. For changing hostnames, assign a stable, distinct value to each concurrent replica of the same service, such as `web-01` and `web-02`. The inventory sends a SHA-256 digest of the identifier. Avoid secrets and customer data in this value.

The Cargo inventory helper selects public crates.io dependencies for your build target. The SDK now counts excluded and malformed entries, and skips invalid versions without losing the rest of the inventory. Use `LARAOWL_EXCLUDE_PACKAGES` for comma-separated exact package names to omit, including built-in packages. Runtime and framework reporting are configured separately. Issue and notification thresholds are managed on the v1.5.0 receiver.

An unchanged inventory can send a heartbeat instead of the package list for up to 24 hours. Check **Insights → Dependencies** after the first scheduled report. The receiving server matches reported versions against its local advisory feeds. Missing coverage cannot establish that an application is free of vulnerabilities.

## Security events

`laraowl::run` and `Client::install` observe Laravel Rust web session sign-in and sign-out transitions, the standard credential rejection returned by `Auth::attempt` for email, username or login, and typed `TooManyAttempts` errors. The adapter also recognizes the default Laravel 403 policy denial and returned 429 responses with a valid Retry-After delay or HTTP date. Custom denial messages require explicit reporting. Reading an existing session, ordinary validation errors and HTTP status codes alone emit no security events.

Use the typed API for custom authentication, localized errors, or decisions known only to your application. For example, call this once when a second factor has actually failed.

```rust
laraowl::security_event(&request, laraowl::SecurityEvent::MfaFailed, Some(account_id));
```

Outside a request, use `client.security(kind, account_id, ip)`. Pass `None` for unknown account IDs and untrusted IPs. Never pass a submitted login, credentials or session IDs.

Security events contain a fixed outcome name and trace metadata. A known account ID becomes a keyed pseudonym scoped to the ingestion token. Token rotation changes the pseudonym. Disable it with `LARAOWL_CAPTURE_USER_ID=false` or `LARAOWL_CAPTURE_USER=false`. Set `LARAOWL_CAPTURE_IP=false` to omit the client address. Set `LARAOWL_CAPTURE_SECURITY_EVENTS=false` to disable automatic and manual security events. These settings are independent of project security audits.

Set `LARAOWL_DETECT_TOKEN_EXPOSURE=true` to check for your project's exact `owl_ing_` key in response headers at the framework hook. This optional check skips Set-Cookie and stops after 16 KiB of header values. It emits `response.sensitive_data` without copying the matching header or reading the response body. It does not inspect files or detect arbitrary secrets. Leave it off for endpoints that intentionally return an ingestion key.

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

Use static labels with ASCII letters, digits and `._:-`. Keep labels free of secrets and personal data. The projection excludes bindings, sensitive cache keys, unapproved query parameters and recipient addresses. Review the capture options before enabling them.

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

# LaraOwl Rust SDK v0.2.0

The Cargo inventory helper selects public crates.io dependencies for your build target. The SDK now counts excluded and malformed entries, and skips invalid versions without losing the rest of the inventory. Use `LARAOWL_EXCLUDE_PACKAGES` for comma-separated exact package names to omit, including built-in packages. Runtime and framework reporting are configured separately. Issue and notification thresholds are managed on the v1.5.0 receiver.

## What changed

- The Laravel Rust adapter observes session transitions, standard credential rejection, typed throttling, default policy denials and eligible 429 responses. Use `laraowl::security_event` or `Client::security` for confirmed custom outcomes.
- Hourly inventory includes the build compiler, Laravel Rust framework and SDK versions by default. An optional Cargo metadata helper adds public direct and transitive dependencies for a selected build target.
- Profile and cache controls apply during export. Sensitive credentials, ingestion keys, payment data and verification codes receive additional filtering.
- Exporting HTTP headers and timing attributes uses fewer allocations per request.

You can control user ID, name, email, IP and security event collection separately. Optional response-header checks report exposure of the configured ingestion key without copying the matching header. Never put credentials, payment data or verification codes in custom events.

## Upgrade from v0.1.0

**Update the receiver first.** Use Community v1.5.0 or later with migrations applied, or confirm Cloud accepts both `security-event` and `inventory_v1`. Older receivers can reject mixed batches or treat inventory as a regular custom event. If the receiver must stay on an older version, set both flags in the monitored service before updating.

```dotenv
LARAOWL_CAPTURE_SECURITY_EVENTS=false
LARAOWL_DEPENDENCY_MONITORING=false
```

Use Rust 1.99 or later. The adapter was tested with `laravel-rust` 0.3.0. Update the `laraowl` dependency in `Cargo.toml` from `0.1` to `0.2`, retaining any options already configured.

```sh
cargo update -p laraowl --precise 0.2.0
cargo test --locked
cargo build --release --locked
```

Review and retain the updated lock file. Rebuild and restart the application and scheduler. For coverage beyond the default versions, follow the Cargo inventory instructions in the README before deploying the binary. Regenerate that file for every release and target. A missing or unreadable file leaves the default version report available.

## Verify the rollout

1. Review capture settings before enabling either feature. Security events and dependency monitoring default to enabled. Use `LARAOWL_CAPTURE_RUNTIME_VERSIONS=false` or `LARAOWL_CAPTURE_DEPENDENCIES=false` to narrow the inventory. `LARAOWL_INSTANCE_ID` is optional.
2. Deploy one instance and verify a normal request and its trace in LaraOwl. Once the receiver supports both features, remove any temporary disable flags and reload the configuration.
3. After the hourly inventory runs, check **Insights → Dependencies** for the correct service, environment, instance and versions. Check that excluded fields stay absent. An ordinary login can be recorded without opening an issue.
4. To roll back, disable the new reports before downgrading the receiver. Restore the previous application build and its locked dependencies, restart long-running processes and verify request delivery.

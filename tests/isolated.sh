#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
unset OWL_RUN_STAGING OWL_TEST_ORIGIN OWL_TEST_KEY OWL_ISSUE_FIXTURE OWL_FRAMEWORK_RUN OWL_TEST_CAPTURE OWL_CONTRACT_RUN
for option in ${!LARAOWL_@}; do
    unset "$option"
done
LARAOWL_CAPTURE_CACHE_KEYS=true cargo test --locked --lib -- --ignored --exact tests::framework_trace
LARAOWL_CAPTURE_CACHE_KEYS=false cargo test --locked --lib -- --ignored --exact tests::framework_trace
LARAOWL_REDACT_FIELDS=cache.key cargo test --locked --lib -- --ignored --exact tests::framework_trace
LARAOWL_CAPTURE_USER_EMAIL=false cargo test --locked --lib -- --ignored --exact diagnostics::user::tests::restricted_profile
cargo test --locked --lib -- --ignored --exact tests::errors::framework_error
LARAOWL_MONITOR_QUEUES=orders cargo test --locked --lib -- --ignored --exact tests::monitoring::automatic_monitoring
LARAOWL_CAPTURE_HEADERS=false LARAOWL_CAPTURE_PAYLOAD=true LARAOWL_PAYLOAD_FIELDS=quantity,password,otp,cvv,cvc,pin,mfa_code,card_number \
    cargo test --locked --lib -- --ignored --exact diagnostics::privacy_before_export
LARAOWL_CAPTURE_USER=false LARAOWL_CAPTURE_SQL=true LARAOWL_QUEUE_RETRY=true LARAOWL_IGNORE_QUERIES=true \
    LARAOWL_SAMPLE_REQUESTS=0 LARAOWL_KEEP_HTTP_ERRORS=true cargo test --locked --lib -- --ignored --exact tests::monitoring::parity_settings
LARAOWL_ENABLED=false LARAOWL_CAPTURE_QUERY_STRING=true LARAOWL_CAPTURE_PAYLOAD=true \
    LARAOWL_PAYLOAD_FIELDS=quantity,page,pin,token LARAOWL_REDACT_FIELDS=PIN LARAOWL_REDACT_HEADERS=Accept \
    LARAOWL_INGEST_TIMEOUT=0.75 LARAOWL_INGEST_BUFFER=37 cargo test --locked --lib -- --ignored --exact settings::privacy_settings
cargo test --locked --lib -- --ignored --exact tests::security::automatic_security
LARAOWL_CAPTURE_SECURITY_EVENTS=false cargo test --locked --lib -- --ignored --exact tests::security::privacy
LARAOWL_CAPTURE_IP=false LARAOWL_CAPTURE_USER_ID=false cargo test --locked --lib -- --ignored --exact tests::security::privacy
LARAOWL_CAPTURE_IP=false LARAOWL_HASH_USER_ID=true cargo test --locked --lib -- --ignored --exact tests::security::privacy
LARAOWL_REDACT_HEADERS=Accept cargo test --locked --lib -- --ignored --exact tests::telemetry::header_privacy

mod batch;
mod http;
mod retry;
pub(crate) mod spool;
pub(crate) use http::{Transport, http_client};
pub(crate) const BATCH_BYTES: usize = 4 << 20;

mod replay;
const PREFIX: &[u8] = br#"{"records":["#;
pub(crate) const MAX_RECORD_BYTES: usize = BATCH_BYTES - PREFIX.len() - 2;
const MAX_RECORDS: usize = 500;

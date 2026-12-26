use serde_json::Value;
use serde_json::json;
use std::env;
pub(crate) fn server_name() -> Option<String> {
    let configured = env::var("LARAOWL_SERVER_NAME").ok();
    #[cfg(unix)]
    let configured = configured.or_else(|| {
        let mut buf = [0u8; 256];
        // SAFETY: gethostname receives the size of the writable byte buffer.
        if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
            return None;
        }
        let n = buf.iter().position(|b| *b == 0)?;
        String::from_utf8(buf[..n].to_vec()).ok()
    });
    configured
        .or_else(|| env::var("COMPUTERNAME").ok())
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 255
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

pub(crate) fn peak(event: &mut Value) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let mut stats = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: getrusage initializes the output on success.
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, stats.as_mut_ptr()) } == 0 {
            let bytes = unsafe { stats.assume_init() }.ru_maxrss;
            if bytes > 0 {
                let factor = if cfg!(target_os = "macos") { 1 } else { 1024 };
                event["peak_memory_usage"] = json!(bytes as u64 * factor);
                event["memory_scope"] = json!("process");
            }
        }
    }
}

use serde_json::Value;
use serde_json::json;
// Only read compiler-provided Rust paths, never strings from an error or request.
use super::{enabled, sensitive};
use std::path::Path;
pub(crate) fn excerpt(root: Option<&Path>, path: &Path, line: u32) -> Option<Value> {
    if enabled("LARAOWL_CAPTURE_SOURCE_CODE")
        && let Some(dir) = root
        && let Ok(full) = dir.join(path).canonicalize()
        && full.starts_with(dir)
        && full.extension().is_some_and(|e| e == "rs")
        && full
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 1_048_576)
        && let Ok(text) = std::fs::read_to_string(full)
    {
        let mut lines = json!({});
        for (i, s) in text
            .lines()
            .enumerate()
            .filter(|(i, _)| (*i + 1).abs_diff(line as usize) <= 5)
        {
            lines[(i + 1).to_string()] = if sensitive(s) {
                json!("[redacted]")
            } else {
                json!(s.chars().take(240).collect::<String>())
            };
        }
        return Some(lines);
    }
    None
}

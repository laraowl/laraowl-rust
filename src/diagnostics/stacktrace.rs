use super::enabled;
use serde_json::Value;
use serde_json::json;
use std::env;
use std::{panic::Location, path::Path};
pub(crate) fn capture(
    event: &mut Value,
    site: Option<&Location<'_>>,
    trace: Option<&std::backtrace::Backtrace>,
) {
    if !enabled("LARAOWL_CAPTURE_STACK") {
        return;
    }
    let root = env::var_os("LARAOWL_SOURCE_ROOT")
        .filter(|v| !v.is_empty())
        .and_then(|p| Path::new(&p).canonicalize().ok());
    let mut frames = Vec::new();
    if let Some(loc) = site {
        let path = Path::new(loc.file());
        let line = loc.line();
        let file = root
            .as_ref()
            .and_then(|r| path.strip_prefix(r).ok())
            .or_else(|| (!path.is_absolute()).then_some(path))
            .unwrap_or_else(|| Path::new(path.file_name().unwrap_or_default()));
        let mut first = json!({"file":file,"line":line});
        if let Some(lines) = super::source::excerpt(root.as_deref(), path, line) {
            first["code"] = lines;
        }
        event["file"] = json!(file);
        event["line"] = json!(line);
        frames.push(first);
    }
    if let Some(bt) = trace {
        let mut symbol = String::new();
        for s in bt.to_string().lines().take(192).map(str::trim) {
            if let Some((id, name)) = s.split_once(": ")
                && id.parse::<usize>().is_ok()
            {
                symbol = name.chars().take(160).collect();
                frames.push(json!({"function":symbol}));
            } else if let Some(at) = s.strip_prefix("at ")
                && !symbol.is_empty()
                && let Some((path, _)) = at.rsplit_once(':')
                && let Some((path, line)) = path.rsplit_once(':')
                && let Ok(n) = line.parse::<u32>()
                && let Some(frame) = frames.last_mut()
            {
                frame["file"] = json!(
                    Path::new(path)
                        .file_name()
                        .and_then(|v| v.to_str())
                        .unwrap_or_default()
                );
                frame["line"] = json!(n);
                frame["vendor"] = json!(path.contains("/registry/") || path.contains("/rustc/"));
            }
            if frames.len() >= 48 {
                break;
            }
        }
    }
    event["stack"] = json!(frames);
}

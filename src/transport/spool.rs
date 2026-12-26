use crate::Config;
use serde_json::Value;

use sha2::{Digest, Sha256};
use std::env;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(crate) fn digest(input: &[u8]) -> String {
    Sha256::digest(input)
        .iter()
        .map(|n| format!("{n:02x}"))
        .collect()
}

#[derive(Clone)]
pub(crate) struct Spool(PathBuf);
impl Spool {
    pub(crate) fn records(cfg: &Config) -> Result<Option<Self>, &'static str> {
        let Some(base) = env::var_os("LARAOWL_INGEST_SPOOL").filter(|v| !v.is_empty()) else {
            return Ok(None);
        };
        Self::open(&Path::new(&base).join("records"), cfg).map(Some)
    }
    pub(crate) fn save_batch(&self, id: &str, body: &[u8]) -> bool {
        let Ok(entries) = fs::read_dir(&self.0) else {
            return false;
        };
        let mut size = body.len() as u64;
        for (index, e) in entries.flatten().enumerate() {
            if let Ok(m) = e.metadata() {
                size += m.len();
            }
            if index >= 63 || size > 32 << 20 {
                return false;
            }
        }
        let path = self.0.join(format!("{id}.batch"));
        self.write(&path, body).is_ok()
    }
    pub(crate) fn batches(&self) -> Vec<(PathBuf, String)> {
        let Ok(entries) = fs::read_dir(&self.0) else {
            return vec![];
        };
        entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if !e.file_type().ok()?.is_file() || path.extension()? != "batch" {
                    return None;
                }
                let id = Uuid::parse_str(path.file_stem()?.to_str()?).ok()?;
                let meta = e.metadata().ok()?;
                if meta.modified().ok()?.elapsed().ok()?.as_secs() >= 86400 {
                    let _ = fs::remove_file(path);
                    return None;
                }
                if meta.len() > crate::transport::BATCH_BYTES as u64 + 64 {
                    return None;
                }
                Some((path, id.to_string()))
            })
            .take(64)
            .collect()
    }
    pub(crate) fn from_env(cfg: &Config) -> Result<Option<Self>, &'static str> {
        let Some(base) = env::var_os("LARAOWL_FLOW_SPOOL").filter(|v| !v.is_empty()) else {
            return Ok(None);
        };
        Self::open(Path::new(&base), cfg).map(Some)
    }
    fn open(base: &Path, cfg: &Config) -> Result<Self, &'static str> {
        let key = digest(
            [
                cfg.server_url.as_str(),
                &cfg.service,
                &cfg.environment,
                &cfg.token,
            ]
            .join("\0")
            .as_bytes(),
        );
        let path = base.join(format!("rust-{key}"));
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.recursive(true)
            .create(&path)
            .map_err(|_| "Cannot create flow directory")?;
        let meta = path
            .symlink_metadata()
            .map_err(|_| "Cannot inspect flow directory")?;
        if !meta.is_dir() {
            return Err("Invalid flow directory");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err("Private flow directory required");
            }
        }
        Ok(Self(path))
    }
    pub(crate) fn store(&self, data: &Value) -> Result<PathBuf, &'static str> {
        let body = data.to_string();
        let path = self.0.join(format!("{}.json", digest(body.as_bytes())));
        self.write(&path, body.as_bytes())?;
        Ok(path)
    }
    fn write(&self, path: &Path, body: &[u8]) -> Result<(), &'static str> {
        let temp = self.0.join(format!(".event-{}", Uuid::new_v4()));
        let write = || -> std::io::Result<()> {
            let mut options = fs::OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.create_new(true).write(true).open(&temp)?;
            file.write_all(body)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)
        };
        if write().is_err() {
            let _ = fs::remove_file(temp);
            return Err("Could not persist flow");
        }
        Ok(())
    }
    pub(crate) fn pending(&self) -> Vec<(PathBuf, Value)> {
        let Ok(entries) = fs::read_dir(&self.0) else {
            return vec![];
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if !entry.file_type().ok()?.is_file()
                    || path.extension()? != "json"
                    || entry.metadata().ok()?.len() > 8192
                {
                    return None;
                }
                let bytes = fs::read(&path).ok()?;
                if path.file_stem()?.to_str()? != digest(&bytes) {
                    let _ = fs::rename(&path, path.with_extension("invalid"));
                    return None;
                }
                Some((path, serde_json::from_slice(&bytes).ok()?))
            })
            .take(64)
            .collect()
    }
}
#[test]
fn survives_restart() {
    let cfg = Config {
        server_url: "https://example.invalid".into(),
        token: "private-token".into(),
        service: "inventory".into(),
        environment: "test".into(),
        deploy: String::new(),
        trust_traceparent: false,
    };
    let base = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let data = serde_json::json!({"event_id":"one","service":"inventory","step":"paid"});
    let path = Spool::open(&base, &cfg).unwrap().store(&data).unwrap();
    assert!(!fs::read_to_string(&path).unwrap().contains(&cfg.token));
    let reopened = Spool::open(&base, &cfg).unwrap();
    assert_eq!(reopened.pending(), vec![(path.clone(), data)]);
    fs::remove_file(path).unwrap();
    assert!(reopened.pending().is_empty());
    fs::remove_dir_all(base).unwrap();
}

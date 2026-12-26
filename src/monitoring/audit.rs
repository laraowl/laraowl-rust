use crate::Client;
use crate::context::Scope;
use crate::monitoring::flow;
use crate::transport::spool;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::SystemTime;
use uuid::Uuid;

/// Complete snapshot for a project with one baseline owner. Use public artifact names.
pub struct SecurityAudit<'a> {
    pub hashes: BTreeMap<&'a str, &'a str>,
    pub debug: bool,
    pub session_secure: bool,
    pub directory_listing: bool,
    pub suspicious_files: Vec<&'a str>,
    pub dependencies: u32,
}

impl Client {
    /// Supply SHA-256 digests of public artifacts. Never pass file contents.
    pub fn audit(&self, a: SecurityAudit<'_>) -> Result<(), &'static str> {
        if a.hashes.is_empty()
            || a.hashes.len() > 64
            || a.suspicious_files.len() > 32
            || !flow::valid(&self.0.environment, 64, true)
            || a.hashes.iter().any(|(name, digest)| {
                !flow::valid(name, 128, false)
                    || digest.len() != 64
                    || !digest
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            || a.suspicious_files
                .iter()
                .any(|name| !flow::valid(name, 128, false))
        {
            return Err("Invalid security snapshot");
        }
        let scope = Scope {
            client: self.clone(),
            trace: Uuid::new_v4().simple().to_string(),
            span: Uuid::new_v4().simple().to_string()[..16].to_owned(),
            upstream: None,
        };
        let mut e = scope.event("security-audit", SystemTime::now());
        e["payload"] = json!({"hashes":a.hashes,
            "environment":{"app_env":self.0.environment,"app_debug":a.debug,"session_secure":a.session_secure},
            "public_files":{"directory_listing_enabled":a.directory_listing,"suspicious_files_found":a.suspicious_files},
            "dependencies":{"count":a.dependencies}});
        self.enqueue(e);
        Ok(())
    }
}

impl Client {
    /// Only fixed project manifests are read. Never send their contents.
    pub fn audit_project(
        &self,
        root: &std::path::Path,
        debug: bool,
        session_secure: bool,
    ) -> Result<(), &'static str> {
        use std::io::Read;
        let mut hashes = BTreeMap::new();
        let mut dependencies = 0;
        for name in ["Cargo.toml", "Cargo.lock"] {
            let path = root.join(name);
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if !meta.is_file() || meta.len() > 4194304 {
                return Err("Invalid audit manifest");
            }
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .and_then(|f| f.take(4194305).read_to_end(&mut bytes))
                .map_err(|_| "Cannot read manifest")?;
            if bytes.len() > 4194304 {
                return Err("Oversize manifest");
            }
            if name == "Cargo.lock" {
                dependencies = String::from_utf8_lossy(&bytes)
                    .lines()
                    .filter(|s| s.trim() == "[[package]]")
                    .count()
                    .saturating_sub(1) as u32;
            }
            hashes.insert(name, spool::digest(&bytes));
        }
        let suspicious_files = [".env", "Cargo.toml", "Cargo.lock", "debug.log"]
            .into_iter()
            .filter(|name| root.join("public").join(name).is_file())
            .collect();
        self.audit(SecurityAudit {
            hashes: hashes.iter().map(|(k, v)| (*k, v.as_str())).collect(),
            debug,
            session_secure,
            directory_listing: false,
            suspicious_files,
            dependencies,
        })
    }
}

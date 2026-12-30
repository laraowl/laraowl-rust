use crate::{Client, context::Scope};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{env, time::SystemTime};
use uuid::Uuid;

fn hex(data: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(64);
    for b in Sha256::digest(data) {
        write!(s, "{b:02x}").unwrap();
    }
    s
}
fn enabled(key: &str) -> bool {
    !env::var(key).is_ok_and(|s| s.trim() == "0" || s.trim().eq_ignore_ascii_case("false"))
}

fn inventory() -> Value {
    inventory_excluding(&env::var("LARAOWL_EXCLUDE_PACKAGES").unwrap_or_default())
}

fn inventory_excluding(excludes: &str) -> Value {
    let excluded = |name: &str| excludes.split(',').any(|s| s.trim() == name);
    let mut omitted = 0;
    let mut items = vec![];
    let mut source = "runtime";
    if enabled("LARAOWL_CAPTURE_RUNTIME_VERSIONS") {
        items.push(json!(["rustc", env!("OWL_RUSTC_VERSION"), "runtime"]));
        items.push(json!(["laravel-rust", laravel::VERSION, "framework"]));
    }
    if enabled("LARAOWL_CAPTURE_DEPENDENCIES") {
        if excluded("laraowl") {
            omitted += 1;
        } else {
            items.push(json!(["laraowl", env!("CARGO_PKG_VERSION"), "linked"]));
        }
        if let Some(input) = env::var_os("LARAOWL_CARGO_INVENTORY").and_then(|p| {
            use std::io::Read;
            let mut buf = Vec::new();
            std::fs::File::open(p)
                .ok()?
                .take(200001)
                .read_to_end(&mut buf)
                .ok()?;
            if buf.len() > 200000 {
                return None;
            }
            serde_json::from_slice::<Vec<[String; 3]>>(&buf).ok()
        }) {
            source = "cargo";
            for [name, version, kind] in input {
                if !excluded(&name)
                    && items.len() < 1000
                    && !name.is_empty()
                    && version.as_bytes().first().is_some_and(u8::is_ascii_digit)
                    && name != "laraowl"
                    && name != "laravel-rust"
                    && name.len() <= 100
                    && version.len() <= 64
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    && version
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
                    && matches!(kind.as_str(), "direct" | "transitive")
                {
                    items.push(json!([name, version, kind]));
                } else {
                    omitted += 1;
                }
            }
        }
    }
    json!({"ecosystem":"crates.io","source":source,"items":items,"omitted":omitted})
}

impl Client {
    pub fn report_dependencies(&self) {
        if !enabled("LARAOWL_DEPENDENCY_MONITORING") {
            return;
        }
        let mut data = inventory();
        if data["items"].as_array().is_none_or(Vec::is_empty) {
            return;
        }
        let host = env::var("LARAOWL_INSTANCE_ID")
            .ok()
            .or_else(crate::context::system::server_name)
            .unwrap_or_default();
        data["instance"] = json!(hex(host.as_bytes()));
        let digest = hex(data.to_string().as_bytes());
        data["digest"] = json!(digest);
        if let Ok(mut last) = self.0.inventory.lock() {
            if last
                .as_ref()
                .is_some_and(|(s, t)| s == &digest && t.elapsed().as_secs() < 86400)
            {
                data.as_object_mut().unwrap().remove("items");
            } else {
                *last = Some((digest, std::time::Instant::now()));
            }
        }
        let scope = Scope {
            client: self.clone(),
            trace: Uuid::new_v4().simple().to_string(),
            span: Uuid::new_v4().simple().to_string()[..16].to_owned(),
            upstream: None,
        };
        let mut e = scope.event("custom-event", SystemTime::now());
        e["name"] = json!("laraowl.inventory");
        e["payload"] = json!({"inventory_v1":data});
        self.enqueue(e);
    }
}
#[test]
fn runtime_inventory() {
    let data = inventory();
    assert_eq!(data["ecosystem"], "crates.io");
    assert!(!data.to_string().contains("file://"));
}

#[test]
fn exclusions_override_sdk_inventory() {
    let data = inventory_excluding("other, laraowl");
    assert!(
        data["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i[0] != "laraowl")
    );
    assert_eq!(data["omitted"], 1);
}

use serde_json::{Value, json};
use std::{env, path::Path, process::Command};

fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./+-".contains(&b))
}
fn read(keys: &[&str]) -> String {
    keys.iter()
        .filter_map(|k| env::var(k).ok())
        .find(|s| valid(s))
        .unwrap_or_default()
}
fn git(args: &[&str]) -> String {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}
// Read only the application package, never this dependency's CARGO_PKG_VERSION.
fn package_version(manifest: &str) -> Option<String> {
    let mut package = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            package = line == "[package]";
            continue;
        }
        if package
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "version"
        {
            let v = v.trim().split('#').next()?.trim().trim_matches(['"', '\'']);
            if valid(v) {
                return Some(v.to_owned());
            }
        }
    }
    None
}
pub(crate) fn discover(explicit: String) -> Value {
    let mut sha = read(&[
        "LARAOWL_COMMIT",
        "GITHUB_SHA",
        "CI_COMMIT_SHA",
        "GIT_COMMIT",
        "SOURCE_COMMIT",
    ]);
    let mut branch = read(&[
        "LARAOWL_BRANCH",
        "CI_COMMIT_BRANCH",
        "GITHUB_HEAD_REF",
        "GIT_BRANCH",
    ]);
    let mut tag = read(&["CI_COMMIT_TAG"]);
    if read(&["GITHUB_REF_TYPE"]) == "tag" {
        if tag.is_empty() {
            tag = read(&["GITHUB_REF_NAME"])
        }
    } else if branch.is_empty() {
        branch = read(&["GITHUB_REF_NAME"])
    }
    if Path::new(".git").exists() {
        let head = git(&["rev-parse", "HEAD"]);
        if !head.is_empty() && (sha.is_empty() || sha == head) {
            sha = head;
            if branch.is_empty() {
                branch = git(&["branch", "--show-current"])
            }
            if tag.is_empty() {
                tag = git(&["describe", "--tags", "--exact-match", "HEAD"])
            }
        }
    }
    if !(7..=64).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        sha.clear()
    }
    let mut name = explicit;
    if name.is_empty() {
        name = read(&["LARAOWL_RELEASE", "LARAOWL_DEPLOY"])
    }
    if name.is_empty() && valid(&tag) {
        name = tag
    }
    if name.is_empty() {
        let id = read(&["CI_PIPELINE_ID", "GITHUB_RUN_ID", "BUILD_NUMBER"]);
        name = if !id.is_empty() {
            format!("build-{id}")
        } else if !sha.is_empty() {
            sha.chars().take(12).collect()
        } else {
            std::fs::read_to_string("Cargo.toml")
                .ok()
                .and_then(|s| package_version(&s))
                .unwrap_or_default()
        };
    }
    let mut out = json!({});
    for (key, value) in [
        ("deploy", name),
        ("commit_sha", sha),
        ("branch", branch),
        (
            "repository",
            read(&["LARAOWL_REPOSITORY", "GITHUB_REPOSITORY"]),
        ),
    ] {
        if valid(&value) {
            out[key] = json!(value)
        }
    }
    out
}
#[test]
fn reads_only_the_root_package() {
    assert_eq!(
        package_version("[package]\nversion = \"2.4.1\"\n[dependencies]"),
        Some("2.4.1".into())
    );
    assert_eq!(
        package_version("[dependencies.abc]\nversion=\"3.0.0\""),
        None
    );
    assert_eq!(discover("v2.4.1".into())["deploy"], "v2.4.1");
}

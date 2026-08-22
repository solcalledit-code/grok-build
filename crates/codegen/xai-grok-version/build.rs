use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=GROK_VERSION");
    println!("cargo:rerun-if-env-changed=GROK_HOME");
    println!("cargo:rerun-if-env-changed=USERPROFILE");
    println!("cargo:rerun-if-env-changed=HOME");

    // Stamp the same semver the official installer reports, so Grey builds
    // report 1.x.y instead of the internal crate version (0.2.x).
    let version = std::env::var("GROK_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(read_official_installed_version)
        .or_else(|| std::env::var("CARGO_PKG_VERSION").ok())
        .unwrap_or_else(|| "0.0.0".to_string());

    println!("cargo:rustc-env=GROK_VERSION={version}");
}

fn read_official_installed_version() -> Option<String> {
    let path = official_version_json_path()?;
    println!("cargo:rerun-if-changed={}", path.display());
    let content = std::fs::read_to_string(&path).ok()?;
    extract_json_string_field(&content, "version")
        .or_else(|| extract_json_string_field(&content, "stable_version"))
}

fn official_version_json_path() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("GROK_HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("version.json"));
        }
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".grok").join("version.json"))
}

fn extract_json_string_field(json: &str, field: &str) -> Option<String> {
    let key = format!("\"{field}\"");
    let mut search_from = 0;
    while let Some(rel) = json[search_from..].find(&key) {
        let idx = search_from + rel;
        let after_key = &json[idx + key.len()..];
        let Some(colon) = after_key.find(':') else {
            search_from = idx + key.len();
            continue;
        };
        let after_colon = after_key[colon + 1..].trim_start();
        if !after_colon.starts_with('"') {
            search_from = idx + key.len();
            continue;
        }
        let rest = &after_colon[1..];
        let Some(end) = rest.find('"') else {
            search_from = idx + key.len();
            continue;
        };
        let val = rest[..end].trim();
        if !val.is_empty() {
            return Some(val.to_string());
        }
        search_from = idx + key.len();
    }
    None
}

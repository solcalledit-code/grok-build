use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-env-changed=GROK_VERSION");
    println!("cargo:rerun-if-env-changed=GROK_HOME");
    println!("cargo:rerun-if-env-changed=USERPROFILE");
    println!("cargo:rerun-if-env-changed=HOME");

    // Windows main-thread stack defaults to 1 MiB. Debug builds of this TUI
    // exceed that during startup (large clap / tokio / theme init frames) and
    // abort with: thread 'main' has overflowed its stack.
    // RUST_MIN_STACK only affects spawned threads — main stack is linker-set.
    let stack = 16 * 1024 * 1024; // 16 MiB
    // --stack is a Windows PE flag. Linux gnu also reports TARGET_ENV=gnu.
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "windows" {
        match env.as_str() {
            "msvc" => println!("cargo:rustc-link-arg=/STACK:{stack}"),
            "gnu" => println!("cargo:rustc-link-arg=-Wl,--stack,{stack}"),
            _ => {}
        }
    }

    let commit = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "unknown".to_string());

    // Prefer explicit GROK_VERSION, then the official install's version.json,
    // then the crate version. Grey rebuilds thus stamp the same number as
    // `grok --version` without hand-editing Cargo.toml.
    let version = std::env::var("GROK_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(read_official_installed_version)
        .or_else(|| std::env::var("CARGO_PKG_VERSION").ok())
        .unwrap_or_else(|| "0.0.0".to_string());

    // Propagate so dependent crates (xai-grok-version) compile with the same stamp.
    println!("cargo:rustc-env=GROK_VERSION={version}");

    println!(
        "cargo:rustc-env=VERSION_WITH_COMMIT={} ({})",
        version, commit
    );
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


//! Installed grok CLI version, lockstepped with shipping binaries.

use semver::Version;
use std::path::PathBuf;

pub const TEST_VERSION_ENV: &str = "GROK_TEST_VERSION";

/// Controls whether [`installed`] prefers the official install's
/// `~/.grok/version.json` (or `$GROK_HOME/version.json`).
///
/// Default is **on** when the env var is unset, so Grok Grey always surfaces
/// the same version number as the installed official `grok` binary. Set to
/// `0` / `false` / `no` to force the compile-time crate version instead.
pub const MATCH_INSTALLED_VERSION_ENV: &str = "GROK_MATCH_INSTALLED_VERSION";

pub const VERSION: &str = match option_env!("GROK_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Resolve the version string this process should report.
///
/// Order:
/// 1. [`TEST_VERSION_ENV`] (test / policy override)
/// 2. Official `version.json` when [`MATCH_INSTALLED_VERSION_ENV`] is truthy
/// 3. Compile-time [`VERSION`]
pub fn installed() -> String {
    if let Ok(v) = std::env::var(TEST_VERSION_ENV) {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if match_installed_version_enabled() {
        if let Some(v) = official_installed_version() {
            return v;
        }
    }
    VERSION.to_string()
}

pub fn installed_semver() -> Result<Version, semver::Error> {
    Version::parse(&installed())
}

/// Format the active version with a channel label for user-facing display.
///
/// `channel_label` is a pre-formatted suffix such as `" [alpha]"`, `" [stable]"`,
/// or `""` (empty when no cached pointer is available). Obtain it from
/// `xai_grok_update::channel_label()`.
///
/// Example: `"0.2.5 [stable]"` or `"0.2.5 [alpha]"`.
pub fn display_version(channel_label: &str) -> String {
    format!("{}{}", installed(), channel_label)
}

/// Format a version-with-commit string with a channel label.
///
/// When matching the official install is enabled, the semver prefix is replaced
/// with [`installed`] while the `(commit)` suffix from `version_with_commit` is
/// preserved (so Grey still shows its own build commit).
///
/// Same semantics as [`display_version`] but for the full
/// `"0.2.5 (abc1234)"` string.
pub fn display_version_with_commit(version_with_commit: &str, channel_label: &str) -> String {
    format!(
        "{}{}",
        resolve_version_with_commit(version_with_commit),
        channel_label
    )
}

/// Rewrite `version_with_commit` so the semver matches [`installed`], keeping
/// any trailing ` (commit)` segment from the compiled string.
///
/// When no override is active (match-installed off / no official file, and no
/// test override), returns `version_with_commit` unchanged.
pub fn resolve_version_with_commit(version_with_commit: &str) -> String {
    if !version_override_active() {
        return version_with_commit.to_string();
    }
    let version = installed();
    if let Some(paren) = version_with_commit.find(" (") {
        format!("{version}{}", &version_with_commit[paren..])
    } else {
        version
    }
}

fn version_override_active() -> bool {
    if std::env::var(TEST_VERSION_ENV)
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
    {
        return true;
    }
    match_installed_version_enabled() && official_installed_version().is_some()
}

fn match_installed_version_enabled() -> bool {
    match std::env::var(MATCH_INSTALLED_VERSION_ENV) {
        Ok(v) => {
            let v = v.trim();
            // Explicit opt-out only; unset or any other value keeps matching on.
            !(v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("no"))
        }
        // Default on: Grey tracks the official install without launcher env.
        Err(_) => true,
    }
}

/// Read the official installed version from `version.json` written by the
/// official installer / auto-updater.
pub fn official_installed_version() -> Option<String> {
    let path = version_json_path()?;
    let content = std::fs::read_to_string(path).ok()?;
    // Prefer `version` (what is installed); fall back to `stable_version`.
    extract_json_string_field(&content, "version")
        .or_else(|| extract_json_string_field(&content, "stable_version"))
}

fn version_json_path() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("GROK_HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("version.json"));
        }
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".grok").join("version.json"))
}

/// Minimal JSON string-field extractor (avoids a serde dependency here).
fn extract_json_string_field(json: &str, field: &str) -> Option<String> {
    let key = format!("\"{field}\"");
    let mut search_from = 0;
    while let Some(rel) = json[search_from..].find(&key) {
        let idx = search_from + rel;
        let after_key = &json[idx + key.len()..];
        let colon = after_key.find(':')?;
        let after_colon = after_key[colon + 1..].trim_start();
        if !after_colon.starts_with('"') {
            search_from = idx + key.len();
            continue;
        }
        let rest = &after_colon[1..];
        let end = rest.find('"')?;
        let val = rest[..end].trim();
        if !val.is_empty() {
            return Some(val.to_string());
        }
        search_from = idx + key.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Env-touching tests must not run in parallel with each other.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// Display formatting invariant matrix — verifies label appending
    /// works correctly across all label states (alpha, stable, empty).
    #[test]
    fn test_display_version_formatting_matrix() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Opt out of match-installed so host ~/.grok/version.json cannot
        // rewrite the compiled prefix under pure formatting tests.
        // SAFETY: held under ENV_LOCK; no concurrent env readers in these tests.
        unsafe {
            std::env::set_var(MATCH_INSTALLED_VERSION_ENV, "0");
            std::env::remove_var(TEST_VERSION_ENV);
        }

        let cases: &[(&str, &str, &str)] = &[
            // (version_with_commit,    label,        expected_suffix)
            ("0.2.5 (abc1234)", " [alpha]", "0.2.5 (abc1234) [alpha]"),
            ("0.2.5 (abc1234)", " [stable]", "0.2.5 (abc1234) [stable]"),
            ("0.2.5 (abc1234)", "", "0.2.5 (abc1234)"),
            (
                "0.1.220-alpha.2 (def0)",
                " [alpha]",
                "0.1.220-alpha.2 (def0) [alpha]",
            ),
        ];
        for (vwc, label, expected) in cases {
            assert_eq!(
                display_version_with_commit(vwc, label),
                *expected,
                "display_version_with_commit({:?}, {:?})",
                vwc,
                label,
            );
        }
        // display_version uses installed() — with match off that is VERSION
        assert_eq!(display_version(""), installed());
        assert_eq!(display_version(""), VERSION);
        assert!(display_version(" [stable]").ends_with("[stable]"));
    }

    #[test]
    fn test_extract_json_string_field() {
        let json = r#"{
  "version": "1.0.0",
  "stable_version": "1.0.0",
  "checked_at": "2026-08-09T03:47:20.6197883Z"
}"#;
        assert_eq!(
            extract_json_string_field(json, "version").as_deref(),
            Some("1.0.0")
        );
        assert_eq!(
            extract_json_string_field(json, "stable_version").as_deref(),
            Some("1.0.0")
        );
        assert_eq!(extract_json_string_field(json, "missing"), None);
    }

    #[test]
    fn test_resolve_version_with_commit_rewrites_prefix() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: held under ENV_LOCK; no concurrent env readers in these tests.
        unsafe {
            std::env::set_var(MATCH_INSTALLED_VERSION_ENV, "0");
            std::env::set_var(TEST_VERSION_ENV, "1.0.0");
        }
        assert_eq!(
            resolve_version_with_commit("0.2.110 (a5727c5)"),
            "1.0.0 (a5727c5)"
        );
        assert_eq!(resolve_version_with_commit("0.2.110"), "1.0.0");
        unsafe {
            std::env::remove_var(TEST_VERSION_ENV);
            std::env::set_var(MATCH_INSTALLED_VERSION_ENV, "0");
        }
    }
}

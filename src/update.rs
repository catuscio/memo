//! Tells the user when a newer release exists, without ever making them wait on the network.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REPO: &str = "https://github.com/catuscio/tote";
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Refreshes the cached latest version in the background when the last check is a day old.
pub fn check_in_background() {
    let Some(path) = cache_path() else { return };
    let cached = fs::read_to_string(&path).ok();
    let checked = cached.as_deref().and_then(parse_cache).map(|(t, _)| t);
    if checked.is_some_and(|t| now().saturating_sub(t) < CHECK_INTERVAL.as_secs()) {
        return;
    }
    std::thread::spawn(move || {
        // Record the attempt even when it fails, so an offline machine retries daily, not every run.
        let previous = cached.as_deref().and_then(parse_cache).map(|(_, v)| v);
        let latest = fetch_latest().or(previous).unwrap_or_default();
        let _ = save(&path, &format!("{}\n{latest}\n", now()));
    });
}

/// A note about the newer release, if the last check found one.
pub fn notice() -> Option<String> {
    let cache = fs::read_to_string(cache_path()?).ok()?;
    let (_, latest) = parse_cache(&cache)?;
    if !is_newer(&latest, CURRENT) {
        return None;
    }
    Some(format!(
        "tote {latest} is available (you have v{CURRENT}). Update with:\n  {}\n",
        update_command()
    ))
}

fn enabled() -> bool {
    std::env::var_os("TOTE_NO_UPDATE_CHECK").is_none_or(|v| v.is_empty() || v == "0")
}

fn cache_path() -> Option<PathBuf> {
    if !enabled() {
        return None;
    }
    let env = |k| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = env("XDG_CACHE_HOME")
        .or_else(|| env("HOME").map(|h| h.join(".cache")))
        .or_else(|| env("LOCALAPPDATA"))?;
    Some(base.join("tote").join("latest-version"))
}

fn fetch_latest() -> Option<String> {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let output = Command::new("curl")
        .args([
            "--proto",
            "=https",
            "--tlsv1.2",
            "-fsSL",
            "--max-time",
            "10",
        ])
        .args(["-o", null, "-w", "%{url_effective}"])
        .arg(format!("{REPO}/releases/latest"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let url = String::from_utf8(output.stdout).ok()?;
    let tag = url.rsplit('/').next()?.trim();
    version(tag).map(|_| tag.to_string())
}

fn save(path: &PathBuf, content: &str) -> std::io::Result<()> {
    fs::create_dir_all(path.parent().unwrap_or(path))?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)
}

fn parse_cache(s: &str) -> Option<(u64, String)> {
    let mut lines = s.lines();
    let checked = lines.next()?.trim().parse().ok()?;
    Some((checked, lines.next().unwrap_or("").trim().to_string()))
}

fn version(tag: &str) -> Option<(u64, u64, u64)> {
    let core = tag.strip_prefix('v').unwrap_or(tag);
    let core = core.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}

fn is_newer(latest: &str, current: &str) -> bool {
    matches!((version(latest), version(current)), (Some(l), Some(c)) if l > c)
}

fn update_command() -> String {
    let from_cargo = std::env::current_exe()
        .ok()
        .is_some_and(|p| p.components().any(|c| c.as_os_str() == ".cargo"));
    if from_cargo || cfg!(windows) {
        format!("cargo install --git {REPO}.git --branch main --locked --force")
    } else {
        "curl -fsSL https://raw.githubusercontent.com/catuscio/tote/main/install.sh | sh"
            .to_string()
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_release_tags() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.9.3"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.1.0", "0.2.0"));
        assert!(!is_newer("", "0.1.0"));
        assert!(!is_newer("latest", "0.1.0"));
        assert!(!is_newer("v1.2", "0.1.0"));
    }

    #[test]
    fn reads_cache_with_or_without_a_version() {
        assert_eq!(
            parse_cache("1700000000\nv0.2.0\n"),
            Some((1700000000, "v0.2.0".into()))
        );
        assert_eq!(
            parse_cache("1700000000\n\n"),
            Some((1700000000, String::new()))
        );
        assert_eq!(parse_cache("garbage"), None);
    }
}

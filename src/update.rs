//! Tells the user when a newer release exists, without ever making them wait on the network.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REPO: &str = "https://github.com/catuscio/tote";
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const INSTALL_SCRIPT: &str = "https://raw.githubusercontent.com/catuscio/tote/main/install.sh";

/// How this copy of tote was installed, which decides how to replace it.
enum Install {
    Cargo,
    Script { dir: PathBuf },
}

/// `tote update`: replaces this copy with the latest release, the same way it was installed.
pub fn run(force: bool) -> io::Result<()> {
    let latest = fetch_latest()
        .ok_or_else(|| io::Error::other("Could not reach GitHub to find the latest release"))?;
    record(&latest);
    if !force && !is_newer(&latest, CURRENT) {
        println!("tote v{CURRENT} is up to date (latest release: {latest}).");
        return Ok(());
    }
    let install = current_install()?;
    if cfg!(windows) {
        // A running .exe cannot be replaced on Windows, so leave the update to the user.
        println!(
            "tote {latest} is available. Close tote and run:\n  {}",
            command_for(&install)
        );
        return Ok(());
    }
    println!("Updating tote v{CURRENT} to {latest}...");
    let status = match &install {
        Install::Cargo => Command::new("cargo")
            .args([
                "install",
                "--git",
                &format!("{REPO}.git"),
                "--branch",
                "main",
                "--locked",
                "--force",
            ])
            .status(),
        Install::Script { dir } => Command::new("sh")
            .arg("-c")
            .arg(format!(
                "curl --proto '=https' --tlsv1.2 -fsSL {INSTALL_SCRIPT} | sh"
            ))
            .env("TOTE_INSTALL_DIR", dir)
            .env("TOTE_VERSION", &latest)
            .status(),
    }
    .map_err(|e| io::Error::other(format!("Could not start the update: {e}")))?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "Update failed. To update manually, run:\n  {}",
            command_for(&install)
        )));
    }
    Ok(())
}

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
        "tote {latest} is available (you have v{CURRENT}). Run `tote update` to install it.\n"
    ))
}

fn record(latest: &str) {
    if let Some(path) = cache_path() {
        let _ = save(&path, &format!("{}\n{latest}\n", now()));
    }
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

fn current_install() -> io::Result<Install> {
    let exe = std::env::current_exe()?;
    let exe = fs::canonicalize(&exe).unwrap_or(exe);
    Ok(install_of(&exe))
}

fn install_of(exe: &Path) -> Install {
    if exe.components().any(|c| c.as_os_str() == ".cargo") {
        Install::Cargo
    } else {
        let dir = exe.parent().map_or_else(PathBuf::new, Path::to_path_buf);
        Install::Script { dir }
    }
}

fn command_for(install: &Install) -> String {
    match install {
        Install::Cargo => format!("cargo install --git {REPO}.git --branch main --locked --force"),
        Install::Script { .. } => format!("curl -fsSL {INSTALL_SCRIPT} | sh"),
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
    fn tells_cargo_installs_from_installer_ones() {
        assert!(matches!(
            install_of(Path::new("/Users/a/.cargo/bin/tote")),
            Install::Cargo
        ));
        let Install::Script { dir } = install_of(Path::new("/Users/a/.local/bin/tote")) else {
            panic!("expected an installer copy");
        };
        assert_eq!(dir, Path::new("/Users/a/.local/bin"));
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

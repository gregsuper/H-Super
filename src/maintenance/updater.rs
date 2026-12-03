use crate::features::drivers;
use crate::maintenance::logger;
use crate::native::registry;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/gregsuper/H-Super/releases/latest";
pub const GITHUB_RELEASES_PAGE: &str =
    "https://github.com/gregsuper/H-Super/releases/latest";

const WEEKLY_INTERVAL_SECS: u64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseCheck {
    pub latest_tag: String,
    pub release_url: String,
    pub is_newer: bool,
}

fn parse_version_tuple(raw: &str) -> Option<(u32, u32, u32)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+', ' ']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    let patch = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_version_tuple(current), parse_version_tuple(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn check_latest_release() -> Result<ReleaseCheck, String> {
    let body = drivers::winhttp_get_text_public(GITHUB_RELEASES_API)?;
    let parsed: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("Invalid GitHub response: {e}"))?;
    let latest_tag = parsed["tag_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "GitHub release tag is missing".to_string())?
        .to_string();
    let release_url = parsed["html_url"]
        .as_str()
        .map(str::trim)
        .filter(|s| s.starts_with("https://"))
        .unwrap_or(GITHUB_RELEASES_PAGE)
        .to_string();

    let current = env!("CARGO_PKG_VERSION");
    let is_newer = is_newer_version(current, &latest_tag);

    let _ = registry::write_hkcu_string(
        registry::H_SUPER_KEY,
        "App.LastUpdateCheck",
        Some(&now_unix_secs().to_string()),
    );
    if is_newer {
        let _ = registry::write_hkcu_string(
            registry::H_SUPER_KEY,
            "App.LatestReleaseTag",
            Some(&latest_tag),
        );
        let _ = registry::write_hkcu_string(
            registry::H_SUPER_KEY,
            "App.LatestReleaseUrl",
            Some(&release_url),
        );
    } else {
        let _ = registry::write_hkcu_string(registry::H_SUPER_KEY, "App.LatestReleaseTag", None);
        let _ = registry::write_hkcu_string(registry::H_SUPER_KEY, "App.LatestReleaseUrl", None);
    }

    Ok(ReleaseCheck {
        latest_tag,
        release_url,
        is_newer,
    })
}

pub fn cached_available_update() -> Option<(String, String)> {
    let tag = registry::read_hkcu_string(registry::H_SUPER_KEY, "App.LatestReleaseTag")?;
    if !is_newer_version(env!("CARGO_PKG_VERSION"), &tag) {
        return None;
    }
    let url = registry::read_hkcu_string(registry::H_SUPER_KEY, "App.LatestReleaseUrl")
        .filter(|s| s.starts_with("https://"))
        .unwrap_or_else(|| GITHUB_RELEASES_PAGE.to_string());
    Some((tag, url))
}

pub fn maybe_check_weekly_in_background() {
    let enabled = registry::read_hkcu_flag(registry::H_SUPER_KEY, "App.UpdateCheck")
        .unwrap_or(true);
    if !enabled {
        return;
    }
    let last = registry::read_hkcu_string(registry::H_SUPER_KEY, "App.LastUpdateCheck")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let now = now_unix_secs();
    if now.saturating_sub(last) < WEEKLY_INTERVAL_SECS {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(20));
        match check_latest_release() {
            Ok(info) => {
                logger::info(&format!(
                    "Weekly update check: latest={} newer={}",
                    info.latest_tag, info.is_newer
                ));
            }
            Err(e) => {
                logger::warn(&format!("Weekly update check skipped/failed: {e}"));
            }
        }
    });
}

pub fn is_safe_release_url(url: &str) -> bool {
    url.starts_with("https://github.com/")
        || url.starts_with("https://api.github.com/")
}

pub fn open_url(url: &str) {
    if !is_safe_release_url(url) {
        return;
    }
    let verb_w: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
    let url_w: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let _ = windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::PCWSTR(verb_w.as_ptr()),
            windows::core::PCWSTR(url_w.as_ptr()),
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_accurately() {
        assert!(is_newer_version("0.1.0", "v1.0.0"));
        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(is_newer_version("1.0.9", "1.1.0"));
        assert!(is_newer_version("1.0.0", "v1.2.0-beta.1"));
        assert!(!is_newer_version("1.0.0", "v1.0.0"));
        assert!(!is_newer_version("1.2.0", "v1.1.9"));
        assert!(!is_newer_version("1.0.0", "latest"));
        assert!(!is_newer_version("1.0.0", ""));
    }

    #[test]
    fn validates_release_urls_strictly_https_github() {
        assert!(is_safe_release_url(GITHUB_RELEASES_PAGE));
        assert!(is_safe_release_url(GITHUB_RELEASES_API));
        assert!(is_safe_release_url("https://github.com/gregsuper/H-Super/releases/tag/v1.1.0"));
        assert!(!is_safe_release_url("http://github.com/gregsuper/H-Super/releases/latest"));
        assert!(!is_safe_release_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!is_safe_release_url("javascript:alert(1)"));
        assert!(!is_safe_release_url("https://evil.example.com/HSuper.exe"));
        assert!(!is_safe_release_url(""));
    }
}

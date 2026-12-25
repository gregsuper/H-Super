use crate::features::drivers;
use crate::i18n::t;
use crate::maintenance::logger;
use crate::native::registry;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/gregsuper/H-Super/releases/latest";
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/gregsuper/H-Super/releases/latest";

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

pub fn extract_tag_from_releases_html(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let needle = "/gregsuper/h-super/releases/tag/";
    let mut offset = 0usize;
    while let Some(pos) = lower[offset..].find(needle) {
        let start = offset + pos + needle.len();
        let rest = &html[start..];
        let end = rest
            .find(['"', '\'', '?', '#', '/', '<', '>', ' ', '\r', '\n'])
            .unwrap_or(rest.len());
        let candidate = rest[..end].trim();
        if parse_version_tuple(candidate).is_some() {
            return Some(candidate.to_string());
        }
        offset = start;
    }
    None
}

const RELEASES: &str = "https://github.com/gregsuper/H-Super/releases";
const EXE: &str = "HSuper.exe";
const SUMS: &str = "SHA256SUMS.txt";

struct ReleaseInfo {
    tag: String,
    assets: Option<ReleaseAssets>,
}

struct ReleaseAssets {
    exe_url: String,
    sums_url: String,
    // The HTML fallback has no asset size metadata.
    sizes: Option<AssetSizes>,
}

struct AssetSizes {
    exe: u64,
    sums: u64,
}

fn release_assets(tag: &str) -> Option<ReleaseAssets> {
    if tag.len() > 80
        || tag.contains("..")
        || parse_version_tuple(tag).is_none()
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    {
        return None;
    }
    let base = format!("{RELEASES}/download/{tag}");
    Some(ReleaseAssets {
        exe_url: format!("{base}/{EXE}"),
        sums_url: format!("{base}/{SUMS}"),
        sizes: None,
    })
}

fn parse_release_api_json(body: &str) -> Option<ReleaseInfo> {
    let parsed = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let tag = parsed["tag_name"].as_str()?.trim();
    let mut expected = release_assets(tag)?;
    // Allow notifications for incomplete releases, but never install them.
    let assets = parsed["assets"].as_array().and_then(|list| {
        let find = |name: &str, url: &str| {
            let mut matches = list.iter().filter(|a| a["name"] == name);
            let asset = matches.next()?;
            if matches.next().is_some() || asset["browser_download_url"] != url {
                return None;
            }
            asset["size"].as_u64().filter(|&size| size > 0)
        };
        expected.sizes = Some(AssetSizes {
            sums: find(SUMS, &expected.sums_url)?,
            exe: find(EXE, &expected.exe_url)?,
        });
        Some(expected)
    });
    Some(ReleaseInfo {
        tag: tag.into(),
        assets,
    })
}

fn fetch_latest_release_info() -> Result<ReleaseInfo, String> {
    if let Ok(body) = drivers::winhttp_get_text_public(GITHUB_RELEASES_API) {
        return parse_release_api_json(&body).ok_or_else(|| "Invalid release metadata".into());
    }

    logger::warn(
        "GitHub API unavailable (e.g. HTTP 403 rate limit); falling back to releases/latest page",
    );
    let html = drivers::winhttp_get_text_public(GITHUB_RELEASES_PAGE)?;
    let latest_tag = extract_tag_from_releases_html(&html)
        .ok_or_else(|| "Could not determine latest release tag from GitHub".to_string())?;
    let assets = release_assets(&latest_tag).ok_or("Invalid release tag")?;
    Ok(ReleaseInfo {
        tag: latest_tag,
        assets: Some(assets),
    })
}

pub fn check_latest_release() -> Result<ReleaseCheck, String> {
    let latest_tag = fetch_latest_release_info()?.tag;
    let release_url = format!("{RELEASES}/tag/{latest_tag}");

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
    release_assets(&tag)?;
    let url = format!("{RELEASES}/tag/{tag}");
    Some((tag, url))
}

pub fn maybe_check_weekly_in_background() {
    let enabled =
        registry::read_hkcu_flag(registry::H_SUPER_KEY, "App.UpdateCheck").unwrap_or(true);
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
    matches!(
        url,
        GITHUB_RELEASES_API | GITHUB_RELEASES_PAGE | "https://github.com/gregsuper/H-Super"
    ) || url
        .strip_prefix(RELEASES)
        .and_then(|path| path.strip_prefix("/tag/"))
        .and_then(release_assets)
        .is_some()
}

/// Pure-Rust SHA-256 (FIPS 180-4) returning lowercase 64-char hex digest.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

/// Parses a `SHA256SUMS.txt` file and extracts the 64-char hex digest for `target_filename`.
pub fn parse_sha256sums_for(text: &str, target_filename: &str) -> Option<String> {
    let mut found = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?;
        if parts.next().is_some()
            || hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        if name
            .strip_prefix('*')
            .unwrap_or(name)
            .eq_ignore_ascii_case(target_filename)
        {
            if found.is_some() {
                return None;
            }
            found = Some(hash.to_ascii_lowercase());
        }
    }
    found
}

fn verified_download(
    release: &ReleaseInfo,
    mut get: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let invalid =
        || t("Update blocked. The release files or SHA-256 checksum are missing or invalid.");
    let assets = release.assets.as_ref().ok_or_else(invalid)?;
    let sums = get(&assets.sums_url).map_err(|error| {
        logger::warn(&format!("Update checksum download failed: {error}"));
        invalid()
    })?;
    if assets
        .sizes
        .as_ref()
        .is_some_and(|size| size.sums != sums.len() as u64)
    {
        return Err(invalid());
    }
    let text = std::str::from_utf8(&sums).map_err(|_| invalid())?;
    let expected = parse_sha256sums_for(text, EXE).ok_or_else(invalid)?;
    let data = get(&assets.exe_url)?;
    if data.len() < 1024
        || !data.starts_with(b"MZ")
        || assets
            .sizes
            .as_ref()
            .is_some_and(|size| size.exe != data.len() as u64)
        || sha256_hex(&data) != expected
    {
        return Err(invalid());
    }
    logger::info(&format!("Update SHA-256 verified: {expected}"));
    Ok(data)
}

// Re-read the staged file and deny writes and replacement until ShellExecute returns.
fn stage_update(bytes: &[u8]) -> Result<(std::path::PathBuf, std::fs::File), String> {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("HSuper-update-{}-{id}.exe", std::process::id()));
    let mut writer = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let result = (|| -> Result<std::fs::File, std::io::Error> {
        writer.write_all(bytes)?;
        drop(writer);
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(windows::Win32::Storage::FileSystem::FILE_SHARE_READ.0)
            .open(&path)?;
        let mut copy = Vec::with_capacity(bytes.len());
        (&mut file)
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut copy)?;
        if copy != bytes {
            return Err(std::io::Error::other(
                "Staged update differs from the verified download",
            ));
        }
        Ok(file)
    })();
    result.map(|file| (path.clone(), file)).map_err(|e| {
        let _ = std::fs::remove_file(&path);
        e.to_string()
    })
}

pub fn download_and_apply_update() -> Result<String, String> {
    let release = fetch_latest_release_info()?;
    if !is_newer_version(env!("CARGO_PKG_VERSION"), &release.tag) {
        return Err(format!("Already up to date ({}).", release.tag));
    }

    let exe_bytes = verified_download(&release, drivers::winhttp_get_bytes_public)?;
    let (tmp_exe, guard) = stage_update(&exe_bytes)?;
    let latest_tag = release.tag;

    let autostart_flag = if crate::maintenance::autostart::is_enabled() {
        "1"
    } else {
        "0"
    };
    let arg = format!("--install {autostart_flag},0");
    let exe_w: Vec<u16> = tmp_exe
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let arg_w: Vec<u16> = arg.encode_utf16().chain(std::iter::once(0)).collect();
    let verb_w: Vec<u16> = "runas".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let hinst = windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::PCWSTR(verb_w.as_ptr()),
            windows::core::PCWSTR(exe_w.as_ptr()),
            windows::core::PCWSTR(arg_w.as_ptr()),
            windows::core::PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
        drop(guard);
        if (hinst.0 as usize) <= 32 {
            let _ = std::fs::remove_file(&tmp_exe);
            return Err("Could not launch downloaded installer".into());
        }
    }
    Ok(latest_tag)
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
        assert!(is_safe_release_url(
            "https://github.com/gregsuper/H-Super/releases/tag/v1.1.0"
        ));
        assert!(!is_safe_release_url(
            "http://github.com/gregsuper/H-Super/releases/latest"
        ));
        assert!(!is_safe_release_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!is_safe_release_url("javascript:alert(1)"));
        assert!(!is_safe_release_url("https://evil.example.com/HSuper.exe"));
        assert!(!is_safe_release_url(
            "https://github.com/other/H-Super/releases/latest"
        ));
        assert!(!is_safe_release_url(""));
    }

    #[test]
    fn computes_sha256_and_parses_sha256sums() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let sums =
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  *HSuper.exe\n";
        assert_eq!(
            parse_sha256sums_for(sums, "HSuper.exe").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_sha256sums_for(sums, "other.exe"), None);
    }

    #[test]
    fn extracts_latest_tag_from_github_releases_html() {
        let html = r#"<a href="/gregsuper/H-Super/releases/tag/v1.1.0">v1.1.0</a>"#;
        assert_eq!(
            extract_tag_from_releases_html(html).as_deref(),
            Some("v1.1.0")
        );
        let canonical = r#"<link rel="canonical" href="https://github.com/gregsuper/H-Super/releases/tag/v1.0.4">"#;
        assert_eq!(
            extract_tag_from_releases_html(canonical).as_deref(),
            Some("v1.0.4")
        );
        let non_version_first = r#"<a href="/gregsuper/H-Super/releases/tag/latest">x</a><a href="/gregsuper/H-Super/releases/tag/v1.2.3">y</a>"#;
        assert_eq!(
            extract_tag_from_releases_html(non_version_first).as_deref(),
            Some("v1.2.3")
        );
        assert_eq!(extract_tag_from_releases_html("<html>no tag</html>"), None);
    }

    #[test]
    fn parses_github_release_api_json_and_filters_unsafe_assets() {
        for invalid in [
            "",
            "{bad",
            r#"{"tag_name":"  "}"#,
            r#"{"tag_name":"v2/other"}"#,
        ] {
            assert!(parse_release_api_json(invalid).is_none());
        }
        let mut metadata = serde_json::json!({
            "tag_name": "v1.2.0",
            "assets": [
                {"name": EXE, "size": 1024, "browser_download_url": "https://github.com/gregsuper/H-Super/releases/download/v1.2.0/HSuper.exe"},
                {"name": SUMS, "size": 76, "browser_download_url": "https://github.com/gregsuper/H-Super/releases/download/v1.2.0/SHA256SUMS.txt"}
            ]
        });
        let parse = |m: &serde_json::Value| parse_release_api_json(&m.to_string()).unwrap();
        assert_eq!(parse(&metadata).assets.unwrap().sizes.unwrap().exe, 1024);
        for url in [
            "https://evil.example.com/HSuper.exe",
            "https://github.com/other/H-Super/releases/download/v1.2.0/HSuper.exe",
            "https://github.com/gregsuper/H-Super/releases/download/v1.1.0/HSuper.exe",
        ] {
            let mut other = metadata.clone();
            other["assets"][0]["browser_download_url"] = url.into();
            assert!(parse(&other).assets.is_none());
        }
        metadata["assets"].as_array_mut().unwrap().pop();
        assert!(verified_download(&parse(&metadata), |_| panic!("incomplete release")).is_err());
    }

    fn sample_release() -> ReleaseInfo {
        ReleaseInfo {
            tag: "v1.2.0".into(),
            assets: release_assets("v1.2.0"),
        }
    }

    #[test]
    fn rejects_missing_malformed_ambiguous_or_wrong_file_sums_before_downloading_exe() {
        let hash = "a".repeat(64);
        for response in [
            Err("HTTP 404".to_owned()),
            Ok(Vec::new()),
            Ok(format!("{hash}  old-HSuper.exe").into_bytes()),
            Ok(format!("{hash}  dir/HSuper.exe").into_bytes()),
            Ok(format!("{hash}  HSuper.exe extra").into_bytes()),
            Ok(format!("{hash}  HSuper.exe\n{hash}  *HSuper.exe").into_bytes()),
            Ok(b"bad  HSuper.exe".to_vec()),
        ] {
            assert!(verified_download(&sample_release(), |url| {
                assert!(url.ends_with(SUMS));
                response.clone()
            })
            .is_err());
        }
    }

    #[test]
    fn requires_matching_bytes_and_size_for_installation() {
        let mut exe = vec![0u8; 1024];
        exe[..2].copy_from_slice(b"MZ");
        let sums = format!("{}  HSuper.exe", sha256_hex(&exe));
        let download = |url: &str| {
            Ok(if url.ends_with(SUMS) {
                sums.as_bytes().to_vec()
            } else {
                exe.clone()
            })
        };
        let mut release = sample_release();
        assert_eq!(verified_download(&release, download).unwrap(), exe);
        let size = sums.len() as u64;
        release.assets.as_mut().unwrap().sizes = Some(AssetSizes {
            exe: 1024,
            sums: size + 1,
        });
        assert!(verified_download(&release, download).is_err());
        release.assets.as_mut().unwrap().sizes = Some(AssetSizes {
            exe: 1025,
            sums: size,
        });
        assert!(verified_download(&release, download).is_err());
        release.assets.as_mut().unwrap().sizes = Some(AssetSizes {
            exe: 1024,
            sums: size,
        });
        assert!(verified_download(&release, |url| {
            let mut data = download(url)?;
            if url.ends_with(EXE) {
                data[20] ^= 1;
            }
            Ok(data)
        })
        .is_err());
        assert_eq!(verified_download(&release, download).unwrap(), exe);
    }

    #[test]
    fn staged_bytes_cannot_be_overwritten_while_launching() {
        let (path, guard) = stage_update(b"test data").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"test data");
        assert!(std::fs::write(&path, b"other").is_err());
        drop(guard);
        std::fs::remove_file(path).unwrap();
    }
}

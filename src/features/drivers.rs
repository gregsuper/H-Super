use crate::native::registry;
use crate::native::win32;
use serde::Serialize;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

mod component;
use component::Component;
pub use component::{category_name, package_name};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const LAPTOP_BRANCH: &str = "CMCG10000120";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverProfile {
    pub device_name: String,
    pub c_version: String,
    pub product_name: String,
    pub bios_version: String,
    pub identifiers: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverPackage {
    pub title: String,
    pub category: String,
    pub version: String,
    pub action: PackageAction,
    pub release_date: Option<String>,
    pub download_url: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub enum PackageAction {
    Update(String),
    Verify(Option<String>),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPackage {
    pub title: String,
    pub installed_version: String,
    pub catalog_version: String,
    pub newer: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverCatalogResult {
    pub offering_code: Option<String>,
    pub packages: Vec<DriverPackage>,
    pub installed: Vec<InstalledPackage>,
    pub checked_categories: usize,
    pub failed_categories: Vec<String>,
}

pub fn read_profile() -> DriverProfile {
    let vendor = crate::hardware::vendor::LaptopVendor::detect();
    let vendor_keys = if vendor.is_huawei() {
        [r"SOFTWARE\Huawei\BIOS", r"SOFTWARE\HONOR\BIOS"]
    } else {
        [r"SOFTWARE\HONOR\BIOS", r"SOFTWARE\Huawei\BIOS"]
    };
    let bios_key = r"HARDWARE\DESCRIPTION\System\BIOS";

    let device_ex = vendor_keys
        .iter()
        .find_map(|k| registry::read_hklm_string(k, "DeviceTypeEx"))
        .unwrap_or_default();
    let c_version = vendor_keys
        .iter()
        .find_map(|k| registry::read_hklm_string(k, "CVersion"))
        .unwrap_or_default();
    let product = registry::read_hklm_string(bios_key, "SystemProductName").unwrap_or_default();
    let family = registry::read_hklm_string(bios_key, "SystemFamily").unwrap_or_default();
    let sku = registry::read_hklm_string(bios_key, "SystemSKU").unwrap_or_default();
    let bios_version = registry::read_hklm_string(bios_key, "BIOSVersion").unwrap_or_default();

    let mut identifiers = Vec::new();
    for raw in [&device_ex, &c_version, &product, &family, &sku] {
        let s = raw.trim();
        if !s.is_empty()
            && !identifiers
                .iter()
                .any(|x: &String| x.eq_ignore_ascii_case(s))
        {
            identifiers.push(s.to_string());
        }
    }

    let device_name = if !device_ex.trim().is_empty() {
        device_ex.trim().to_string()
    } else if !product.trim().is_empty() {
        product.trim().to_string()
    } else {
        vendor.default_laptop_name().to_string()
    };

    DriverProfile {
        device_name,
        c_version: c_version.trim().to_string(),
        product_name: product.trim().to_string(),
        bios_version: bios_version.trim().to_string(),
        identifiers,
    }
}

pub fn huawei_support_url() -> String {
    match crate::i18n::resolved_lang() {
        "ru" => "https://consumer.huawei.com/ru/support/laptops/".to_string(),
        "zh" => "https://consumer.huawei.com/cn/support/laptops/".to_string(),
        _ => "https://consumer.huawei.com/en/support/laptops/".to_string(),
    }
}

pub fn winhttp_get_text_public(url: &str) -> Result<String, String> {
    winhttp_get_bytes(url).map(|b| String::from_utf8_lossy(&b).to_string())
}

pub fn winhttp_get_bytes_public(url: &str) -> Result<Vec<u8>, String> {
    winhttp_get_bytes(url)
}

fn curl_get(url: &str) -> Result<String, String> {
    winhttp_get_bytes(url).map(|b| String::from_utf8_lossy(&b).to_string())
}

fn winhttp_get_bytes(url: &str) -> Result<Vec<u8>, String> {
    winhttp_get_bytes_with_progress(url, |_, _| {})
}

fn winhttp_get_bytes_with_progress<F>(url: &str, mut on_progress: F) -> Result<Vec<u8>, String>
where
    F: FnMut(u64, Option<u64>),
{
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_CONTENT_LENGTH,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    let wurl = HSTRING::from(url);
    let mut host_buf = [0u16; 256];
    let mut path_buf = [0u16; 2048];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows::core::PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: windows::core::PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        ..Default::default()
    };

    unsafe {
        WinHttpCrackUrl(wurl.as_wide(), 0, &mut comps)
            .map_err(|e| format!("WinHttpCrackUrl failed: {e}"))?;
    }
    let host = String::from_utf16_lossy(&host_buf[..comps.dwHostNameLength as usize]);
    let path = String::from_utf16_lossy(&path_buf[..comps.dwUrlPathLength as usize]);
    let is_https = comps.nScheme.0 == 2; // INTERNET_SCHEME_HTTPS

    unsafe {
        let session = WinHttpOpen(
            windows::core::w!("H-Super"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".into());
        }

        let whost = HSTRING::from(host);
        let conn = WinHttpConnect(session, &whost, comps.nPort, 0);
        if conn.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpConnect failed".into());
        }

        let wpath = HSTRING::from(path);
        let flags = if is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let req = WinHttpOpenRequest(
            conn,
            windows::core::w!("GET"),
            &wpath,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if req.is_null() {
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpOpenRequest failed".into());
        }

        let ok = WinHttpSendRequest(req, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(req, std::ptr::null_mut()).is_ok();
        if !ok {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err("WinHTTP request failed".into());
        }

        let mut status_code = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut _),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .is_ok()
            && !(200..300).contains(&status_code)
        {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("HTTP {status_code}"));
        }

        let mut total_bytes: Option<u64> = None;
        let mut cl_buf = [0u16; 32];
        let mut cl_len = (cl_buf.len() * 2) as u32;
        if WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_CONTENT_LENGTH,
            PCWSTR::null(),
            Some(cl_buf.as_mut_ptr() as *mut _),
            &mut cl_len,
            std::ptr::null_mut(),
        )
        .is_ok()
        {
            let chars = (cl_len as usize) / 2;
            let raw_cl = String::from_utf16_lossy(&cl_buf[..chars.min(cl_buf.len())]);
            if let Ok(len) = raw_cl.trim_matches('\0').trim().parse::<u64>() {
                if len > 0 {
                    total_bytes = Some(len);
                }
            }
        }
        on_progress(0, total_bytes);

        let mut data = match total_bytes {
            Some(len) if len <= 512 * 1024 * 1024 => Vec::with_capacity(len as usize),
            _ => Vec::new(),
        };
        let mut last_reported = 0usize;
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 {
                break;
            }
            let mut chunk = vec![0u8; avail as usize];
            let mut read = 0u32;
            if WinHttpReadData(req, chunk.as_mut_ptr() as *mut _, avail, &mut read).is_err()
                || read == 0
            {
                break;
            }
            data.extend_from_slice(&chunk[..read as usize]);
            if data.len().saturating_sub(last_reported) >= 65_536 {
                last_reported = data.len();
                on_progress(data.len() as u64, total_bytes);
            }
        }
        on_progress(data.len() as u64, total_bytes);

        let _ = WinHttpCloseHandle(req);
        let _ = WinHttpCloseHandle(conn);
        let _ = WinHttpCloseHandle(session);
        Ok(data)
    }
}

fn unwrap_jsonp(text: &str) -> Result<serde_json::Value, String> {
    let open = text
        .find('(')
        .ok_or_else(|| "Invalid JSONP response".to_string())?;
    let close = text
        .rfind(')')
        .ok_or_else(|| "Invalid JSONP response".to_string())?;
    if close <= open {
        return Err("Invalid JSONP bounds".into());
    }
    serde_json::from_str(&text[open + 1..close]).map_err(|e| format!("JSON parse error: {e}"))
}

fn url_enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn support_get(
    host: &str,
    area: &str,
    lang: &str,
    site: &str,
    short: bool,
    path: &str,
    params: &[(&str, &str)],
) -> Result<serde_json::Value, String> {
    let mut query: Vec<(&str, &str)> = params.to_vec();
    query.push(("areaCode", area));
    query.push(("langCode", lang));
    if !short {
        query.push(("channelCode", "HONOR"));
        query.push(("countryCode", area));
        query.push(("country", area));
        query.push(("language", lang));
        query.push(("siteCode", site));
    }
    query.push(("jsonp", "callback"));
    let qs: Vec<String> = query
        .iter()
        .map(|(k, v)| format!("{}={}", url_enc(k), url_enc(v)))
        .collect();
    let url = format!(
        "https://{host}/ccpcmd/services/dispatch/secured/CCPC/EN{path}?{}",
        qs.join("&")
    );
    let body = curl_get(&url)?;
    unwrap_jsonp(&body)
}

fn has_whole_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let idx = start + pos;
        let end = idx + n.len();
        let left_ok = idx == 0 || !h[idx - 1].is_ascii_alphanumeric();
        let right_ok = end == h.len() || !h[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn matches_driver_token(haystack_upper: &str, token_upper: &str) -> bool {
    if token_upper.len() <= 4 && token_upper.bytes().all(|b| b.is_ascii_alphanumeric()) {
        has_whole_word(haystack_upper, token_upper)
    } else {
        haystack_upper.contains(token_upper)
    }
}

fn find_offering(profile: &DriverProfile) -> Option<String> {
    let regions = [
        ("selfservice-ap.honor.com", "UZ", "ru", "ru_UZ_X"),
        ("selfservice-eu.honor.com", "GB", "en", "en_GB_X"),
        ("selfservice-cn.honor.com", "CN", "zh_cn", "zh_CN_X"),
    ];

    let tokens: Vec<String> = profile
        .identifiers
        .iter()
        .flat_map(|s| s.split(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|t| t.len() >= 3)
        .map(|t| t.to_ascii_uppercase())
        .collect();

    for (host, area, lang, site) in regions {
        let Ok(lv3) = support_get(
            host,
            area,
            lang,
            site,
            false,
            "/ccpc/queryNewCommodityList/1000",
            &[("productLevel", "lv3"), ("productId", LAPTOP_BRANCH)],
        ) else {
            continue;
        };

        let Some(series_arr) = lv3
            .get("responseData")
            .and_then(|d| d.get("productList"))
            .and_then(|l| l.as_array())
        else {
            continue;
        };

        let mut best_score = 0usize;
        let mut best_code: Option<String> = None;

        for s in series_arr {
            let Some(sid) = s.get("productId").and_then(|v| v.as_str()) else {
                continue;
            };
            let Ok(lv5) = support_get(
                host,
                area,
                lang,
                site,
                false,
                "/ccpc/queryNewCommodityList/1000",
                &[("productLevel", "lv5"), ("productId", sid)],
            ) else {
                continue;
            };
            let Some(models) = lv5
                .get("responseData")
                .and_then(|d| d.get("productList"))
                .and_then(|l| l.as_array())
            else {
                continue;
            };

            for m in models {
                let code = m
                    .get("offeringCode")
                    .or_else(|| m.get("productId"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if code.is_empty() {
                    continue;
                }
                let hay = ["displayName", "productName", "backName", "keyword"]
                    .iter()
                    .filter_map(|k| m.get(*k).and_then(|v| v.as_str()))
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_ascii_uppercase();

                let score = tokens
                    .iter()
                    .filter(|tok| matches_driver_token(&hay, tok))
                    .count();
                if score > best_score {
                    best_score = score;
                    best_code = Some(code.to_string());
                }
            }
        }

        if best_code.is_some() {
            return best_code;
        }
    }
    None
}

fn parse_version_tuple(raw: &str) -> Vec<u32> {
    let mut best: Vec<u32> = Vec::new();
    let mut cur: Vec<u32> = Vec::new();
    let mut num = String::new();
    let flush_num = |num: &mut String, cur: &mut Vec<u32>| {
        if !num.is_empty() {
            if let Ok(v) = num.parse::<u32>() {
                cur.push(v);
            }
            num.clear();
        }
    };
    for ch in raw.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else if ch == '.' {
            flush_num(&mut num, &mut cur);
        } else {
            flush_num(&mut num, &mut cur);
            if cur.len() > best.len() {
                best = cur.clone();
            }
            cur.clear();
        }
    }
    flush_num(&mut num, &mut cur);
    if cur.len() > best.len() {
        best = cur;
    }
    best
}

fn is_newer_version(remote: &str, installed: &str) -> bool {
    let r = parse_version_tuple(remote);
    let i = parse_version_tuple(installed);
    if r.is_empty() || i.is_empty() {
        return true;
    }
    let len = r.len().max(i.len());
    for idx in 0..len {
        let rv = *r.get(idx).unwrap_or(&0);
        let iv = *i.get(idx).unwrap_or(&0);
        if rv != iv {
            return rv > iv;
        }
    }
    false
}

#[derive(Debug, Clone)]
struct InstalledDriverEntry {
    version: Vec<u32>,
    class_guid: String,
    desc_lower: String,
}

fn parse_remote_yyyymmdd(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.len() != 8 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let y: u32 = trimmed[0..4].parse().ok()?;
    let m: u32 = trimmed[4..6].parse().ok()?;
    let d: u32 = trimmed[6..8].parse().ok()?;
    if (2000..=2099).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
        Some(y * 10_000 + m * 100 + d)
    } else {
        None
    }
}

// PnPUtil without /drivers lists the INF files actually bound to present
// devices, including extensions. A newer package in DriverStore alone is not
// evidence that Windows has selected it.
fn connected_oem_infs() -> Option<std::collections::BTreeSet<String>> {
    let output = std::process::Command::new("pnputil.exe")
        .args(["/enum-devices", "/connected"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let names: std::collections::BTreeSet<_> = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .filter_map(|word| extract_oem_inf(word).map(|(name, _)| name))
        .collect();
    (!names.is_empty()).then_some(names)
}

const EXTENSION_CLASS: &str = "{e2f84ce7-8efa-411c-aa69-97454ca4cb57}";

fn camera_extension(bytes: &[u8]) -> Option<InstalledDriverEntry> {
    let text = if let Some(raw) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let words: Vec<_> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        String::from_utf16_lossy(&words)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    let mut in_version = false;
    let mut extension = false;
    let mut honor_camera = false;
    let mut version = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.split(';').next()?.trim();
        if line.starts_with('[') {
            in_version = line.eq_ignore_ascii_case("[Version]");
            continue;
        }
        if !in_version {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        match key.trim().to_ascii_lowercase().as_str() {
            "class" => extension = value.eq_ignore_ascii_case("Extension"),
            "catalogfile" | "catalogfile.ntamd64" => {
                honor_camera |= value.eq_ignore_ascii_case("honorcamera.cat")
            }
            "driverver" => {
                let (_, number) = value.split_once(',')?;
                version = Some(
                    number
                        .trim()
                        .split('.')
                        .map(str::parse::<u32>)
                        .collect::<Result<Vec<_>, _>>()
                        .ok()?,
                );
            }
            _ => {}
        }
    }
    let version = version?;
    (extension && honor_camera && version.len() == 4).then(|| InstalledDriverEntry {
        version,
        class_guid: EXTENSION_CLASS.into(),
        desc_lower: "honorcamera".into(),
    })
}

fn read_installed_drivers() -> Vec<InstalledDriverEntry> {
    // If enumeration fails, an old registry entry alone cannot establish
    // which version is active. The UI will offer manual verification.
    let Some(connected) = connected_oem_infs() else {
        return Vec::new();
    };
    let mut extensions = connected.clone();
    let mut entries = Vec::new();
    let base = r"SYSTEM\CurrentControlSet\Control\Class";
    for class_guid in registry::list_hklm_subkeys(base) {
        let class_path = format!(r"{base}\{class_guid}");
        let guid_lower = class_guid.to_ascii_lowercase();
        for sub in registry::list_hklm_subkeys(&class_path) {
            if sub.len() == 4 && sub.chars().all(|c| c.is_ascii_digit()) {
                let dev_path = format!(r"{class_path}\{sub}");
                if let Some(inf) = registry::read_hklm_string(&dev_path, "InfPath") {
                    let inf = inf.to_ascii_lowercase();
                    if inf.starts_with("oem") && !connected.contains(&inf) {
                        continue;
                    }
                    extensions.remove(&inf);
                }
                if let Some(ver) = registry::read_hklm_string(&dev_path, "DriverVersion") {
                    let parsed = parse_version_tuple(&ver);
                    if parsed.len() >= 2 {
                        let desc_lower = registry::read_hklm_string(&dev_path, "DriverDesc")
                            .unwrap_or_default()
                            .to_lowercase();
                        entries.push(InstalledDriverEntry {
                            version: parsed,
                            class_guid: guid_lower.clone(),
                            desc_lower,
                        });
                    }
                }
            }
        }
    }
    // Extensions such as HonorCamera have no standalone class driver. Read
    // only bound OEM INFs not already handled above, never scan DriverStore.
    if let Some(windows) = std::env::var_os("SystemRoot") {
        use std::io::Read;
        let inf_dir = PathBuf::from(windows).join("INF");
        for name in extensions {
            let Ok(file) = std::fs::File::open(inf_dir.join(name)) else {
                continue;
            };
            let mut header = Vec::new();
            if file.take(32 * 1024).read_to_end(&mut header).is_ok() {
                if let Some(entry) = camera_extension(&header) {
                    entries.push(entry);
                }
            }
        }
    }
    entries
}

// Compare explicit device models before falling back to class/vendor matching.
// A generic vendor package has no such constraint.
fn matches_device_model(package: &str, description: &str) -> bool {
    let mut parts = package
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .peekable();
    let mut specific = false;
    while let Some(token) = parts.next() {
        let model = if matches!(token, "rtx" | "gtx" | "ax" | "rtl" | "be") {
            let Some(number) = parts
                .peek()
                .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
            else {
                continue;
            };
            format!("{token}{number}")
        } else if ["ax", "be", "rtl", "rtx", "gtx", "mt", "qcnfa"]
            .iter()
            .any(|prefix| {
                token
                    .strip_prefix(prefix)
                    .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
            })
        {
            token.to_owned()
        } else {
            continue;
        };
        specific = true;
        let compact: String = description
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect();
        if compact.contains(&model)
            || model
                .strip_prefix("rtl")
                .is_some_and(|m| compact.contains(m))
        {
            return true;
        }
    }
    !specific
}

fn driver_matches_package(category: &str, title: &str, entry: &InstalledDriverEntry) -> bool {
    let joined = format!("{category} {title}").to_lowercase();
    let desc = &entry.desc_lower;
    let guid = entry.class_guid.as_str();
    if !matches_device_model(&joined, desc) {
        return false;
    }

    let is_graphics_pkg = joined.contains("nvidia")
        || joined.contains("geforce")
        || joined.contains("rtx")
        || joined.contains("gtx")
        || joined.contains("intel arc")
        || joined.contains("iris")
        || joined.contains("radeon")
        || joined.contains("graphics")
        || joined.contains("vga")
        || joined.contains("display")
        || joined.contains("видеокарт")
        || joined.contains("график")
        || joined.contains("экран")
        || joined.contains("显卡")
        || joined.contains("显示");
    if is_graphics_pkg {
        if !guid.is_empty() && guid != "{4d36e968-e325-11ce-bfc1-08002be10318}" {
            return false;
        }
        let is_display_dev = guid == "{4d36e968-e325-11ce-bfc1-08002be10318}"
            || desc.contains("nvidia")
            || desc.contains("geforce")
            || desc.contains("radeon")
            || desc.contains("iris")
            || desc.contains("uhd")
            || desc.contains("arc")
            || desc.contains("graphics")
            || desc.contains("display");
        if !is_display_dev {
            return false;
        }
        if joined.contains("nvidia")
            || joined.contains("geforce")
            || joined.contains("rtx")
            || joined.contains("gtx")
        {
            return desc.contains("nvidia")
                || desc.contains("geforce")
                || desc.contains("rtx")
                || desc.contains("gtx");
        }
        if joined.contains("intel")
            || joined.contains("arc")
            || joined.contains("iris")
            || joined.contains("uhd")
        {
            return desc.contains("intel")
                || desc.contains("arc")
                || desc.contains("iris")
                || desc.contains("uhd");
        }
        if joined.contains("amd") || joined.contains("radeon") {
            return desc.contains("amd") || desc.contains("radeon");
        }
        return true;
    }

    if is_biometric_package(category, title) {
        return Component::Fingerprint.matches(&joined, entry);
    }

    if joined.contains("bluetooth")
        || joined.contains("блютуз")
        || joined.contains("蓝牙")
        || joined
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == "bt")
    {
        return Component::Bluetooth.matches(&joined, entry);
    }

    if joined.contains("wlan")
        || joined.contains("wi-fi")
        || joined.contains("wifi")
        || joined.contains("wireless")
        || joined.contains("беспровод")
        || joined.contains("无线")
    {
        if guid == "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}" || desc.contains("bluetooth") {
            return false;
        }
        let is_wifi_dev = desc.contains("wi-fi")
            || desc.contains("wifi")
            || desc.contains("wireless")
            || desc.contains("wlan")
            || desc.contains("ax2")
            || desc.contains("ax1")
            || desc.contains("be2")
            || desc.contains("8852")
            || desc.contains("7921")
            || desc.contains("7922");
        if !is_wifi_dev || desc.contains("gbe") || desc.contains("ethernet") {
            return false;
        }
        if joined.contains("intel") {
            return desc.contains("intel");
        }
        if joined.contains("realtek") {
            return desc.contains("realtek");
        }
        if joined.contains("mediatek") {
            return desc.contains("mediatek") || desc.contains("mt79");
        }
        if joined.contains("qualcomm") || joined.contains("atheros") {
            return desc.contains("qualcomm") || desc.contains("qcnfa") || desc.contains("atheros");
        }
        if joined.contains("broadcom") {
            return desc.contains("broadcom") || desc.contains("bcm");
        }
        if joined.contains("killer") {
            return desc.contains("killer");
        }
        return true;
    }

    if joined.contains("ethernet")
        || joined.contains("gbe")
        || joined.contains("gigabit")
        || joined.contains("сетев")
        || joined.contains("有线")
        || joined.contains("以太网")
        || joined
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == "lan")
    {
        let is_eth_dev = (desc.contains("ethernet")
            || desc.contains("gbe")
            || desc.contains("gigabit")
            || desc.contains("family controller"))
            && !desc.contains("wi-fi")
            && !desc.contains("wifi")
            && !desc.contains("wireless")
            && !desc.contains("wlan");
        if !is_eth_dev {
            return false;
        }
        if joined.contains("realtek") {
            return desc.contains("realtek");
        }
        if joined.contains("intel") {
            return desc.contains("intel");
        }
        return true;
    }

    if joined.contains("audio")
        || joined.contains("sound")
        || joined.contains("nahimic")
        || joined.contains("dolby")
        || joined.contains("звук")
        || joined.contains("аудио")
        || joined.contains("声卡")
        || joined.contains("音频")
    {
        let is_audio_dev = guid == "{4d36e96c-e325-11ce-bfc1-08002be10318}"
            || guid == "{c166523c-fe0c-4a94-a586-f1a80cfbbf3e}"
            || desc.contains("audio")
            || desc.contains("sound")
            || desc.contains("smart amp")
            || desc.contains("hd audio");
        if !is_audio_dev {
            return false;
        }
        if joined.contains("realtek") {
            return desc.contains("realtek");
        }
        return true;
    }

    if joined.contains("camera")
        || joined.contains("webcam")
        || joined.contains("камер")
        || joined.contains("摄像头")
    {
        return guid == "{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}"
            || guid == "{6bdd1fc6-810f-11d0-bec7-08002be2092f}"
            || desc.contains("camera");
    }

    if joined.contains("touchpad")
        || joined.contains("trackpad")
        || joined.contains("precision")
        || joined.contains("сенсорн")
        || joined.contains("тачпад")
        || joined.contains("触控板")
    {
        return guid == "{745a17a0-74d3-11d0-b6fe-00a0c90f57da}"
            || guid == "{4d36e96f-e325-11ce-bfc1-08002be10318}"
            || desc.contains("touchpad")
            || desc.contains("synaptics")
            || desc.contains("elan")
            || desc.contains("i2c hid");
    }

    if joined.contains("rst")
        || joined.contains("rapid storage")
        || joined.contains("vmd")
        || joined.contains("nvme")
        || joined.contains("ahci")
        || joined.contains("storage")
        || joined.contains("накопител")
        || joined.contains("存储")
    {
        return guid == "{4d36e96a-e325-11ce-bfc1-08002be10318}"
            || guid == "{4d36e97b-e325-11ce-bfc1-08002be10318}"
            || desc.contains("rst")
            || desc.contains("vmd")
            || desc.contains("nvme")
            || desc.contains("ahci")
            || desc.contains("storage");
    }

    if joined.contains("chipset")
        || joined.contains("serial io")
        || joined.contains("mei")
        || joined.contains("management engine")
        || joined.contains("dptf")
        || joined.contains("dynamic tuning")
        || joined.contains("thunderbolt")
        || joined.contains("чипсет")
        || joined.contains("набор микросхем")
        || joined.contains("芯片组")
        || joined.contains("主板")
    {
        return guid == "{4d36e97d-e325-11ce-bfc1-08002be10318}"
            || desc.contains("chipset")
            || desc.contains("serial io")
            || desc.contains("management engine")
            || desc.contains("dynamic tuning")
            || desc.contains("thunderbolt");
    }

    const STOPWORDS: &[&str] = &[
        "driver",
        "drivers",
        "update",
        "firmware",
        "software",
        "win10",
        "win11",
        "windows",
        "x64",
        "for",
        "the",
        "and",
        "honor",
        "intel",
        "amd",
        "realtek",
        "nvidia",
        "qualcomm",
        "mediatek",
        "broadcom",
        "драйвер",
        "драйверы",
        "обновление",
        "прошивка",
        "驱动",
    ];
    for tok in joined
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 3 && !STOPWORDS.contains(t))
    {
        if desc.contains(tok) {
            return true;
        }
    }
    false
}

// Only compare across version branches when the OEM component is identified.
// Broad class/keyword matches (e.g. "Chipset") are too weak to suppress a
// different driver merely because its major version happens to be larger.
fn installed_driver_version(
    category: &str,
    title: &str,
    remote: &str,
    entries: &[InstalledDriverEntry],
) -> Option<String> {
    let offered = parse_version_tuple(remote);
    let joined = format!("{category} {title}").to_lowercase();
    let component = if offered.len() >= 2 {
        Component::from_package(title, remote)
            .or_else(|| has_whole_word(&joined, "npu").then_some(Component::Npu))
    } else if parse_remote_yyyymmdd(remote).is_some() && is_biometric_package(category, title) {
        Some(Component::Fingerprint)
    } else {
        return None;
    };
    let mut matched: Option<&[u32]> = None;
    for entry in entries {
        let local = entry.version.as_slice();
        if let Some(component) = component {
            if !component.matches(&joined, entry)
                || !matches_device_model(&joined, &entry.desc_lower)
            {
                continue;
            }
        } else {
            if local != offered
                && !(local.len() == 4 && offered.len() == 4 && local[..3] == offered[..3])
            {
                continue;
            }
            if !driver_matches_package(category, title, entry) {
                continue;
            }
        }
        // A bundle can have several devices (e.g. GPIO and I2C). Conflicting
        // versions cannot establish a single installed package version.
        if matched.is_some_and(|v| v != local) {
            return None;
        }
        matched = Some(local);
    }
    matched.map(|v| v.iter().map(u32::to_string).collect::<Vec<_>>().join("."))
}

#[cfg(test)]
fn is_already_installed_driver(
    category: &str,
    title: &str,
    remote: &str,
    entries: &[InstalledDriverEntry],
) -> bool {
    installed_driver_version(category, title, remote, entries)
        .is_some_and(|local| !is_newer_version(remote, &local))
}

fn is_biometric_package(category: &str, title: &str) -> bool {
    let joined = format!("{category} {title}").to_lowercase();
    joined.contains("fingerprint")
        || joined.contains("biometric")
        || joined.contains("egis")
        || joined.contains("отпечаток")
        || joined.contains("биометр")
        || joined.contains("指纹")
}

fn normalize_package_family(category: &str, title: &str) -> String {
    let clean = |s: &str| -> String {
        let mapped: String = s
            .to_lowercase()
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect();
        mapped.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    format!("{}|{}", clean(category), clean(title))
}

fn upsert_installed_package_store(
    existing: Option<&str>,
    category: &str,
    title: &str,
    version: &str,
) -> String {
    let family = normalize_package_family(category, title);
    let ver = version.trim().replace(['\t', '\r', '\n'], " ");
    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    if let Some(raw) = existing {
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((k, _)) = trimmed.split_once('\t') {
                if k == family {
                    if !ver.is_empty() && !replaced {
                        lines.push(format!("{family}\t{ver}"));
                        replaced = true;
                    }
                    continue;
                }
            }
            lines.push(trimmed.to_string());
        }
    }
    if !ver.is_empty() && !replaced {
        lines.push(format!("{family}\t{ver}"));
    }
    lines.join("\n")
}

fn is_locally_recorded_package_installed(
    category: &str,
    title: &str,
    remote_ver: &str,
    stored: Option<&str>,
) -> bool {
    let Some(raw) = stored else {
        return false;
    };
    let family = normalize_package_family(category, title);
    let remote = remote_ver.trim();
    for line in raw.lines() {
        if let Some((k, v)) = line.trim().split_once('\t') {
            if k == family {
                if v == remote {
                    return true;
                }
                return !is_newer_version(remote, v);
            }
        }
    }
    false
}

fn record_installed_package(category: &str, title: &str, version: &str) {
    if version.trim().is_empty() {
        return;
    }
    let existing = registry::read_hkcu_string(registry::H_SUPER_KEY, "Drivers.InstalledPackages");
    let updated = upsert_installed_package_store(existing.as_deref(), category, title, version);
    let _ = registry::write_hkcu_string(
        registry::H_SUPER_KEY,
        "Drivers.InstalledPackages",
        Some(&updated),
    );
}

fn prune_recorded_packages_with(catalog: &mut DriverCatalogResult, recorded: Option<&str>) {
    if recorded.is_none() {
        return;
    }
    catalog.packages.retain(|pkg| {
        !is_locally_recorded_package_installed(&pkg.category, &pkg.title, &pkg.version, recorded)
    });
}

pub fn prune_recorded_packages(catalog: &mut DriverCatalogResult) {
    let recorded = registry::read_hkcu_string(registry::H_SUPER_KEY, "Drivers.InstalledPackages");
    prune_recorded_packages_with(catalog, recorded.as_deref());
}

fn is_excluded_driver_entry(category: &str, title: &str) -> bool {
    let cat_l = category.to_ascii_lowercase();
    let title_l = title.to_ascii_lowercase();
    let has_pc_mgr = |s: &str| {
        s.contains("pc manager")
            || s.contains("pcmanager")
            || s.contains("gamemanager")
            || s.contains("huntercamp")
            || s.contains("hunter camp")
            || s.contains("电脑管家")
    };
    let has_osd = |s: &str| {
        s.contains("osdserver")
            || s.contains("osddaemon")
            || s.contains("osdservice")
            || s.contains("osd_daemon")
            || s.split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok == "osd")
    };
    has_pc_mgr(&cat_l) || has_pc_mgr(&title_l) || has_osd(&cat_l) || has_osd(&title_l)
}

pub fn fetch_catalog() -> Result<DriverCatalogResult, String> {
    if crate::hardware::vendor::LaptopVendor::detect().is_huawei() {
        return Ok(DriverCatalogResult {
            offering_code: None,
            packages: Vec::new(),
            installed: Vec::new(),
            checked_categories: 0,
            failed_categories: Vec::new(),
        });
    }
    let profile = read_profile();
    let offering = find_offering(&profile);
    let Some(code) = offering.clone() else {
        return Ok(DriverCatalogResult {
            offering_code: None,
            packages: Vec::new(),
            installed: Vec::new(),
            checked_categories: 0,
            failed_categories: Vec::new(),
        });
    };

    let catalog = support_get(
        "selfservice-ap.honor.com",
        "UZ",
        "ru",
        "ru_UZ_X",
        false,
        "/knowledgeBase/getKnowCatalog/1000",
        &[
            ("knowTypeId", "63"),
            ("orderType", "1"),
            ("page", "1"),
            ("pageSize", "100"),
            ("offeringCode", &code),
            ("cflag", "1"),
        ],
    )?;

    let Some(cats) = catalog
        .get("responseData")
        .and_then(|d| d.get("catalogList"))
        .and_then(|l| l.as_array())
        .cloned()
    else {
        return Err("HONOR driver catalog returned an unexpected response.".into());
    };

    let installed_entries = read_installed_drivers();
    let recorded_packages =
        registry::read_hkcu_string(registry::H_SUPER_KEY, "Drivers.InstalledPackages");
    Ok(collect_catalog_from_policies(
        code.clone(),
        &profile.bios_version,
        &cats,
        &installed_entries,
        recorded_packages.as_deref(),
        |cat_id| {
            support_get(
                "selfservice-cn.honor.com",
                "CN",
                "zh-cn",
                "",
                true,
                "/knowledgeBase/getServicePolicy/1000",
                &[
                    ("knowTypeId", cat_id),
                    ("orderType", "1"),
                    ("page", "1"),
                    ("pageSize", "999"),
                    ("offeringCode", &code),
                    ("driverDown", "true"),
                    ("cflag", "1"),
                ],
            )
        },
    ))
}

fn collect_catalog_from_policies<F>(
    code: String,
    bios_version: &str,
    cats: &[serde_json::Value],
    installed_entries: &[InstalledDriverEntry],
    recorded_packages: Option<&str>,
    mut fetch_policy: F,
) -> DriverCatalogResult
where
    F: FnMut(&str) -> Result<serde_json::Value, String>,
{
    let mut packages = Vec::new();
    let mut installed = Vec::new();
    let mut checked_categories: usize = 0;
    let mut failed_categories: Vec<String> = Vec::new();
    for cat in cats {
        let cat_id = cat.get("knowTypeId").and_then(|v| v.as_str()).unwrap_or("");
        let cat_name = cat
            .get("knowTypeName")
            .and_then(|v| v.as_str())
            .unwrap_or("Driver");
        if is_excluded_driver_entry(cat_name, "") {
            continue;
        }
        if cat_id.trim().is_empty() {
            failed_categories.push(cat_name.to_string());
            continue;
        }
        let Ok(policy) = fetch_policy(cat_id) else {
            failed_categories.push(cat_name.to_string());
            continue;
        };
        let Some(details) = policy
            .get("responseData")
            .and_then(|d| d.get("detailList"))
            .and_then(|l| l.as_array())
        else {
            failed_categories.push(cat_name.to_string());
            continue;
        };
        let mut complete = true;
        for item in details {
            let title = item
                .get("resourceTitle")
                .and_then(|v| v.as_str())
                .unwrap_or(cat_name)
                .trim()
                .to_string();
            let version = item
                .get("versionNumber")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let url = item
                .get("downloadUrl")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if is_excluded_driver_entry(cat_name, &title) {
                continue;
            }
            if title.is_empty() || version.is_empty() || url.is_empty() {
                complete = false;
                continue;
            }
            let release_date = item
                .get("updateTime")
                .and_then(|v| v.as_str())
                .map(|s| s.split(' ').next().unwrap_or(s).to_string());
            let is_bios = cat_name.eq_ignore_ascii_case("BIOS")
                || title.to_ascii_uppercase().starts_with("BIOS");
            let installed_version = if is_bios {
                (!parse_version_tuple(bios_version).is_empty()
                    && !parse_version_tuple(&version).is_empty())
                .then(|| bios_version.to_string())
            } else {
                installed_driver_version(cat_name, &title, &version, installed_entries)
            };
            let action = match installed_version {
                Some(local) if is_bios || parse_remote_yyyymmdd(&version).is_none() => {
                    if !is_newer_version(&version, &local) {
                        installed.push(InstalledPackage {
                            title,
                            newer: is_newer_version(&local, &version),
                            installed_version: local,
                            catalog_version: version,
                        });
                        continue;
                    }
                    PackageAction::Update(local)
                }
                _ if !is_bios
                    && is_locally_recorded_package_installed(
                        cat_name,
                        &title,
                        &version,
                        recorded_packages,
                    ) =>
                {
                    continue
                }
                local => PackageAction::Verify(local),
            };
            packages.push(DriverPackage {
                title,
                category: cat_name.to_string(),
                version,
                action,
                release_date,
                download_url: url,
            });
        }
        if complete {
            checked_categories += 1;
        } else {
            failed_categories.push(cat_name.to_owned());
        }
    }

    DriverCatalogResult {
        offering_code: Some(code),
        packages,
        installed,
        checked_categories,
        failed_categories,
    }
}

fn is_trusted_driver_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    const ALLOWED_SUFFIXES: &[&str] = &[
        ".hihonor.com",
        ".hihonorcloud.com",
        ".honor.com",
        ".huawei.com",
        ".hicloud.com",
        ".dbankcdn.com",
        ".dbankcloud.com",
        ".dbankcloud.cn",
    ];
    !host.is_empty()
        && ALLOWED_SUFFIXES
            .iter()
            .any(|s| host == s[1..] || host.ends_with(s))
}

fn safe_package_filename(title: &str, url: &str) -> String {
    let safe_name: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    let stem = safe_name.trim_matches('_');
    let stem = if stem.is_empty() { "driver" } else { stem };
    let ext = url
        .split('?')
        .next()
        .and_then(|p| p.rsplit('.').next())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "exe" | "zip" | "msi" | "cab"))
        .unwrap_or_else(|| "exe".to_string());
    format!("{stem}.{ext}")
}

/// Verifies Authenticode digital signature on a downloaded executable/MSI/CAB via `wintrust.dll!WinVerifyTrust`.
pub fn verify_authenticode_signature(path: &std::path::Path) -> Result<(), String> {
    use windows::core::GUID;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    #[repr(C)]
    struct WintrustFileInfo {
        cb_struct: u32,
        pcwsz_file_path: *const u16,
        h_file: isize,
        pg_known_subject: *const GUID,
    }

    #[repr(C)]
    struct WintrustData {
        cb_struct: u32,
        p_policy_callback_data: usize,
        p_sip_client_data: usize,
        dw_ui_choice: u32,
        fdw_revocation_checks: u32,
        dw_union_choice: u32,
        p_file: *mut WintrustFileInfo,
        dw_state_action: u32,
        h_wvt_state_data: isize,
        pwsz_url_reference: *const u16,
        dw_prov_flags: u32,
        dw_ui_context: u32,
        p_signature_settings: usize,
    }

    const WTD_UI_NONE: u32 = 2;
    const WTD_REVOKE_NONE: u32 = 0;
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;
    const WINTRUST_ACTION_GENERIC_VERIFY_V2: GUID =
        GUID::from_u128(0x00AAC56B_CD44_11D0_8CC2_00C04FC295EE);

    type WinVerifyTrustFn = unsafe extern "system" fn(HWND, *const GUID, *mut WintrustData) -> i32;

    let path_w: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();

    unsafe {
        let hmod = LoadLibraryW(windows::core::w!("wintrust.dll"))
            .map_err(|e| format!("wintrust.dll unavailable: {e}"))?;
        let proc_addr = GetProcAddress(hmod, windows::core::s!("WinVerifyTrust"))
            .ok_or_else(|| "WinVerifyTrust export missing".to_string())?;
        let win_verify_trust: WinVerifyTrustFn = std::mem::transmute(proc_addr);

        let mut file_info = WintrustFileInfo {
            cb_struct: std::mem::size_of::<WintrustFileInfo>() as u32,
            pcwsz_file_path: path_w.as_ptr(),
            h_file: 0,
            pg_known_subject: std::ptr::null(),
        };
        let mut data = WintrustData {
            cb_struct: std::mem::size_of::<WintrustData>() as u32,
            p_policy_callback_data: 0,
            p_sip_client_data: 0,
            dw_ui_choice: WTD_UI_NONE,
            fdw_revocation_checks: WTD_REVOKE_NONE,
            dw_union_choice: WTD_CHOICE_FILE,
            p_file: &mut file_info,
            dw_state_action: WTD_STATEACTION_VERIFY,
            h_wvt_state_data: 0,
            pwsz_url_reference: std::ptr::null(),
            dw_prov_flags: 0,
            dw_ui_context: 0,
            p_signature_settings: 0,
        };
        let status = win_verify_trust(
            HWND::default(),
            &WINTRUST_ACTION_GENERIC_VERIFY_V2,
            &mut data,
        );
        data.dw_state_action = WTD_STATEACTION_CLOSE;
        let _ = win_verify_trust(
            HWND::default(),
            &WINTRUST_ACTION_GENERIC_VERIFY_V2,
            &mut data,
        );

        if status != 0 {
            return Err(format!(
                "Authenticode signature verification failed (0x{:08X})",
                status as u32
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverInstallKind {
    Executable {
        exe_path: PathBuf,
        signed: bool,
        is_bios: bool,
    },
    InfDrivers {
        dir: PathBuf,
        inf_count: usize,
    },
    FolderOnly {
        dir: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverInstallPlan {
    pub category: String,
    pub version: String,
    pub package_path: PathBuf,
    pub open_dir: PathBuf,
    pub kind: DriverInstallKind,
}

#[derive(Debug, Clone, Default)]
pub enum DriverInstallStatus {
    #[default]
    Idle,
    Downloading {
        title: String,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    Extracting {
        title: String,
    },
    ReadyToInstall {
        title: String,
        plan: DriverInstallPlan,
    },
    Installing {
        title: String,
    },
}

#[derive(Default)]
struct InstallSlot {
    generation: u64,
    status: DriverInstallStatus,
}

fn install_lock() -> &'static Mutex<InstallSlot> {
    static LOCK: OnceLock<Mutex<InstallSlot>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(InstallSlot::default()))
}

pub fn install_status() -> DriverInstallStatus {
    install_lock()
        .lock()
        .map(|s| s.status.clone())
        .unwrap_or_default()
}

pub fn is_install_busy() -> bool {
    matches!(
        install_status(),
        DriverInstallStatus::Downloading { .. }
            | DriverInstallStatus::Extracting { .. }
            | DriverInstallStatus::Installing { .. }
    )
}

pub fn clear_install_status() {
    if let Ok(mut s) = install_lock().lock() {
        s.generation = s.generation.wrapping_add(1);
        s.status = DriverInstallStatus::Idle;
    }
}

fn is_bios_package(title: &str, category: &str) -> bool {
    let joined = format!("{title} {category}").to_ascii_lowercase();
    joined.contains("bios") || joined.contains("uefi") || joined.contains("system firmware")
}

fn collect_extracted_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Ok(meta) = std::fs::symlink_metadata(&p) {
                    if meta.file_type().is_symlink() {
                        continue;
                    }
                    if meta.is_dir() {
                        stack.push(p);
                    } else if meta.is_file() {
                        files.push(p);
                    }
                }
            }
        }
    }
    files
}

fn select_best_installer_from_paths(root: &Path, files: &[PathBuf]) -> (Option<PathBuf>, usize) {
    let mut inf_count = 0usize;
    let mut best_exe: Option<(i32, usize, PathBuf)> = None;

    for path in files {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "inf" {
            inf_count += 1;
            continue;
        }
        if ext != "exe" && ext != "msi" {
            continue;
        }
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_ascii_lowercase())
            .unwrap_or_default();
        if fname.starts_with("unins")
            || fname.contains("vcredist")
            || fname.contains("vc_redist")
            || fname.contains("dxsetup")
        {
            continue;
        }
        let depth = path
            .strip_prefix(root)
            .map(|rel| rel.components().count())
            .unwrap_or(99);
        let rank = if matches!(
            fname.as_str(),
            "setup.exe" | "install.exe" | "installer.exe" | "driverinstaller.exe"
        ) {
            0
        } else if fname.contains("setup")
            || fname.contains("install")
            || fname.starts_with("dpinst")
        {
            1
        } else if ext == "msi" {
            2
        } else {
            3
        };
        let replace = match &best_exe {
            None => true,
            Some((br, bd, _)) => (rank, depth) < (*br, *bd),
        };
        if replace {
            best_exe = Some((rank, depth, path.clone()));
        }
    }

    (best_exe.map(|(_, _, p)| p), inf_count)
}

fn extract_single_zip_archive(zip_path: &Path, dest_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let _ = std::fs::remove_dir_all(dest_dir);
    std::fs::create_dir_all(dest_dir).map_err(|e| format!("Failed to create extract dir: {e}"))?;

    let z_esc = zip_path.to_string_lossy().replace('\'', "''");
    let d_esc = dest_dir.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference='Stop'; \
         Add-Type -AssemblyName System.IO.Compression.FileSystem; \
         $zp = '{z_esc}'; $dp = '{d_esc}'; \
         $root = [System.IO.Path]::GetFullPath($dp); \
         if (-not $root.EndsWith([System.IO.Path]::DirectorySeparatorChar)) {{ $root += [System.IO.Path]::DirectorySeparatorChar }}; \
         $zip = [System.IO.Compression.ZipFile]::OpenRead($zp); \
         try {{ \
           foreach ($entry in $zip.Entries) {{ \
             if ([string]::IsNullOrEmpty($entry.Name)) {{ continue }}; \
             $target = [System.IO.Path]::GetFullPath([System.IO.Path]::Combine($dp, $entry.FullName)); \
             if (-not $target.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase)) {{ throw 'Zip-Slip path traversal refused' }}; \
             $parent = [System.IO.Path]::GetDirectoryName($target); \
             if ($parent -and -not [System.IO.Directory]::Exists($parent)) {{ [void][System.IO.Directory]::CreateDirectory($parent) }}; \
             [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true); \
           }} \
         }} finally {{ $zip.Dispose() }}"
    );
    let out = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to extract zip archive: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let _ = std::fs::remove_dir_all(dest_dir);
        return Err(if err.is_empty() {
            format!("Archive extraction failed (code {:?})", out.status.code())
        } else {
            err
        });
    }

    // Verify all extracted entries stay cleanly inside dest_dir (Zip Slip safety).
    let canon_root = std::fs::canonicalize(dest_dir)
        .map_err(|e| format!("Failed to verify extracted folder: {e}"))?;
    let files = collect_extracted_files(dest_dir);
    if files.is_empty() {
        let _ = std::fs::remove_dir_all(dest_dir);
        return Err("Downloaded archive is empty.".to_string());
    }
    for f in &files {
        let Ok(cf) = std::fs::canonicalize(f) else {
            let _ = std::fs::remove_dir_all(dest_dir);
            return Err("Invalid extracted file path.".to_string());
        };
        if !cf.starts_with(&canon_root) {
            let _ = std::fs::remove_dir_all(dest_dir);
            return Err("Refused archive with path traversal outside destination.".to_string());
        }
    }
    Ok(files)
}

fn nested_zip_dest_dir(inner_zip: &Path) -> PathBuf {
    let direct = inner_zip.with_extension("");
    if !direct.exists() {
        return direct;
    }
    let stem = inner_zip
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("archive");
    let parent = inner_zip.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!("{stem}_extracted"))
}

/// Extracts a `.zip` archive (and up to 2 nested `.zip` layers, common in HONOR packages)
/// while enforcing Zip-Slip canonical path containment inside `dest_dir`.
fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = extract_single_zip_archive(zip_path, dest_dir)?;
    let canon_root = std::fs::canonicalize(dest_dir)
        .map_err(|e| format!("Failed to verify extracted folder: {e}"))?;
    let mut visited_zips = std::collections::HashSet::new();

    const MAX_NESTED_DEPTH: usize = 2;
    for _ in 0..MAX_NESTED_DEPTH {
        let nested_zips: Vec<PathBuf> = files
            .iter()
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
            })
            .filter_map(|p| {
                let canon = std::fs::canonicalize(p).ok()?;
                if visited_zips.insert(canon) {
                    Some(p.clone())
                } else {
                    None
                }
            })
            .collect();
        if nested_zips.is_empty() {
            break;
        }
        for inner_zip in nested_zips {
            let sub_dest = nested_zip_dest_dir(&inner_zip);
            let nested_files = match extract_single_zip_archive(&inner_zip, &sub_dest) {
                Ok(nf) => nf,
                Err(e) => {
                    let _ = std::fs::remove_dir_all(dest_dir);
                    return Err(e);
                }
            };
            for f in &nested_files {
                let Ok(cf) = std::fs::canonicalize(f) else {
                    let _ = std::fs::remove_dir_all(dest_dir);
                    return Err("Invalid extracted file path.".to_string());
                };
                if !cf.starts_with(&canon_root) {
                    let _ = std::fs::remove_dir_all(dest_dir);
                    return Err(
                        "Refused archive with path traversal outside destination.".to_string()
                    );
                }
            }
        }
        files = collect_extracted_files(dest_dir);
    }

    Ok(files)
}

fn prepare_downloaded_package(
    url: &str,
    title: &str,
    category: &str,
    version: &str,
    gen: u64,
) -> Result<(String, DriverInstallPlan), String> {
    if !is_trusted_driver_url(url) {
        return Err("Refused untrusted driver download URL.".to_string());
    }
    let dir = std::env::temp_dir().join("HSuperDrivers");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create temp dir: {e}"))?;
    let filename = safe_package_filename(title, url);
    let target = dir.join(&filename);

    let bytes = winhttp_get_bytes_with_progress(url, |downloaded, total| {
        if let Ok(mut slot) = install_lock().lock() {
            if slot.generation == gen {
                slot.status = DriverInstallStatus::Downloading {
                    title: title.to_string(),
                    downloaded_bytes: downloaded,
                    total_bytes: total,
                };
            }
        }
    })?;
    if bytes.is_empty() {
        return Err("Downloaded driver file is empty.".to_string());
    }
    std::fs::write(&target, &bytes).map_err(|e| format!("Failed to save driver: {e}"))?;

    let is_bios = is_bios_package(title, category);
    let is_zip = filename.to_ascii_lowercase().ends_with(".zip");
    let plan = if is_zip {
        if let Ok(mut slot) = install_lock().lock() {
            if slot.generation == gen {
                slot.status = DriverInstallStatus::Extracting {
                    title: title.to_string(),
                };
            }
        }
        let stem = target
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("driver");
        let extract_dir = dir.join(format!("{stem}_extracted"));
        let files = extract_zip_archive(&target, &extract_dir)?;
        let (best_exe, inf_count) = select_best_installer_from_paths(&extract_dir, &files);
        let (open_dir, kind) = if let Some(exe) = best_exe {
            let signed = verify_authenticode_signature(&exe).is_ok();
            let exe_parent = exe.parent().unwrap_or(&extract_dir).to_path_buf();
            (
                exe_parent,
                DriverInstallKind::Executable {
                    exe_path: exe,
                    signed,
                    is_bios,
                },
            )
        } else if inf_count > 0 {
            (
                extract_dir.clone(),
                DriverInstallKind::InfDrivers {
                    dir: extract_dir.clone(),
                    inf_count,
                },
            )
        } else {
            (
                extract_dir.clone(),
                DriverInstallKind::FolderOnly {
                    dir: extract_dir.clone(),
                },
            )
        };
        DriverInstallPlan {
            category: category.to_string(),
            version: version.to_string(),
            package_path: target,
            open_dir,
            kind,
        }
    } else {
        if let Err(err) = verify_authenticode_signature(&target) {
            let _ = std::fs::remove_file(&target);
            return Err(err);
        }
        DriverInstallPlan {
            category: category.to_string(),
            version: version.to_string(),
            package_path: target.clone(),
            open_dir: dir,
            kind: DriverInstallKind::Executable {
                exe_path: target,
                signed: true,
                is_bios,
            },
        }
    };

    Ok((title.to_string(), plan))
}

pub fn start_download_async<F>(
    url: String,
    title: String,
    category: String,
    version: String,
    on_done: F,
) -> bool
where
    F: FnOnce(Result<(), String>) + Send + 'static,
{
    let gen = {
        let mut slot = match install_lock().lock() {
            Ok(s) => s,
            Err(_) => return false,
        };
        if matches!(
            slot.status,
            DriverInstallStatus::Downloading { .. }
                | DriverInstallStatus::Extracting { .. }
                | DriverInstallStatus::Installing { .. }
        ) {
            return false;
        }
        slot.generation = slot.generation.wrapping_add(1);
        slot.status = DriverInstallStatus::Downloading {
            title: title.clone(),
            downloaded_bytes: 0,
            total_bytes: None,
        };
        slot.generation
    };

    std::thread::spawn(move || {
        let res = prepare_downloaded_package(&url, &title, &category, &version, gen);
        match res {
            Ok((ready_title, plan)) => {
                if let Ok(mut slot) = install_lock().lock() {
                    if slot.generation == gen {
                        slot.status = DriverInstallStatus::ReadyToInstall {
                            title: ready_title,
                            plan,
                        };
                    }
                }
                on_done(Ok(()));
            }
            Err(e) => {
                if let Ok(mut slot) = install_lock().lock() {
                    if slot.generation == gen {
                        slot.status = DriverInstallStatus::Idle;
                    }
                }
                on_done(Err(e));
            }
        }
    });
    true
}

#[derive(Debug, Clone)]
pub enum InstallOutcome {
    LaunchedInstaller(String),
    InstalledInf { count: usize, reboot_required: bool },
    OpenedFolder,
}

pub fn start_confirmed_install_async<F>(on_done: F) -> bool
where
    F: FnOnce(Result<InstallOutcome, String>) + Send + 'static,
{
    let (gen, title, plan) = {
        let mut slot = match install_lock().lock() {
            Ok(s) => s,
            Err(_) => return false,
        };
        let DriverInstallStatus::ReadyToInstall { title, plan } = slot.status.clone() else {
            return false;
        };
        slot.generation = slot.generation.wrapping_add(1);
        slot.status = DriverInstallStatus::Installing {
            title: title.clone(),
        };
        (slot.generation, title, plan)
    };

    std::thread::spawn(move || {
        let res = match &plan.kind {
            DriverInstallKind::Executable { exe_path, .. } => {
                let fname = exe_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "setup.exe".into());
                win32::open_shell_target(&exe_path.to_string_lossy())
                    .map(|_| InstallOutcome::LaunchedInstaller(fname))
            }
            DriverInstallKind::InfDrivers { dir, inf_count } => {
                if win32::is_elevated() {
                    restore_drivers_from_dir(dir).map(|(count, reboot_required)| {
                        InstallOutcome::InstalledInf {
                            count,
                            reboot_required,
                        }
                    })
                } else {
                    crate::hardware::privileged::run_action(
                        "install-drivers-dir",
                        &dir.to_string_lossy(),
                        true,
                    )
                    .map(|()| InstallOutcome::InstalledInf {
                        count: *inf_count,
                        reboot_required: false,
                    })
                }
            }
            DriverInstallKind::FolderOnly { dir } => {
                win32::open_shell_target(&dir.to_string_lossy())
                    .map(|_| InstallOutcome::OpenedFolder)
            }
        };

        if let Ok(mut slot) = install_lock().lock() {
            if slot.generation == gen {
                match &res {
                    Ok(InstallOutcome::OpenedFolder) => {
                        slot.status = DriverInstallStatus::Idle;
                    }
                    Ok(_) => {
                        record_installed_package(&plan.category, &title, &plan.version);
                        slot.status = DriverInstallStatus::Idle;
                    }
                    Err(_) => {
                        slot.status = DriverInstallStatus::ReadyToInstall { title, plan };
                    }
                }
            }
        }
        on_done(res);
    });
    true
}

/// Restores backed-up drivers from `backup_dir` using `pnputil.exe /add-driver <dir>\*.inf /subdirs /install`.
/// Returns `(inf_count, reboot_required)`.
pub fn restore_drivers_from_dir(backup_dir: &std::path::Path) -> Result<(usize, bool), String> {
    if !backup_dir.is_dir() {
        return Err("Selected folder does not exist.".to_string());
    }
    let mut inf_count = 0usize;
    let mut stack = vec![backup_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("inf"))
                {
                    inf_count += 1;
                }
            }
        }
    }
    if inf_count == 0 {
        return Err("No .inf driver packages found in the selected folder.".to_string());
    }
    let pattern = backup_dir.join("*.inf");
    let out = std::process::Command::new("pnputil.exe")
        .args([
            "/add-driver",
            &pattern.to_string_lossy(),
            "/subdirs",
            "/install",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("pnputil failed: {e}"))?;
    let code = out.status.code().unwrap_or(-1);
    // 0 = success, 3010 (ERROR_SUCCESS_REBOOT_REQUIRED) = success, reboot needed
    if code == 0 || code == 3010 {
        Ok((inf_count, code == 3010))
    } else {
        let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if msg.is_empty() {
            format!("pnputil exited with code {code}")
        } else {
            msg
        })
    }
}

pub fn run_backup_local(dest_dir: &str) -> Result<(), String> {
    std::fs::create_dir_all(dest_dir).map_err(|e| format!("Create dir failed: {e}"))?;
    let status = std::process::Command::new("pnputil.exe")
        .args(["/export-driver", "*", dest_dir])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("pnputil failed: {e}"))?;
    if !status.success() {
        return Err(format!("pnputil exited with code {:?}", status.code()));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub enum DriverBackupStatus {
    Idle,
    Running {
        exported: usize,
        total: usize,
        current_name: String,
        eta_seconds: Option<u64>,
    },
    Done {
        dir: String,
        exported: usize,
    },
    Error(String),
}

static BACKUP_STATUS: std::sync::Mutex<DriverBackupStatus> =
    std::sync::Mutex::new(DriverBackupStatus::Idle);

pub fn backup_status() -> DriverBackupStatus {
    BACKUP_STATUS
        .lock()
        .map(|g| g.clone())
        .unwrap_or(DriverBackupStatus::Idle)
}

pub fn is_backup_running() -> bool {
    matches!(backup_status(), DriverBackupStatus::Running { .. })
}

/// Extracts `(oem_inf_lower, optional_original_inf)` from a pnputil output line,
/// e.g. `"Exporting driver package:   oem120.inf (applekis.inf)"` -> `("oem120.inf", Some("applekis.inf"))`.
/// Works regardless of Windows UI language or console codepage.
fn extract_oem_inf(line: &str) -> Option<(String, Option<String>)> {
    let mut oem_token: Option<String> = None;
    let mut orig_token: Option<String> = None;
    for raw in line.split_whitespace() {
        let cleaned = raw.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | ':' | '"'));
        let lower = cleaned.to_ascii_lowercase();
        if oem_token.is_none()
            && lower.starts_with("oem")
            && lower.ends_with(".inf")
            && lower.len() > 7
            && lower[3..lower.len() - 4]
                .bytes()
                .all(|b| b.is_ascii_digit())
        {
            oem_token = Some(lower);
        } else if oem_token.is_some()
            && orig_token.is_none()
            && lower.ends_with(".inf")
            && cleaned.len() > 4
        {
            orig_token = Some(cleaned.to_string());
        }
    }
    oem_token.map(|o| (o, orig_token))
}

fn count_oem_drivers() -> usize {
    let Ok(out) = std::process::Command::new("pnputil.exe")
        .args(["/enum-drivers"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return 0;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut seen = std::collections::HashSet::new();
    for line in text.lines() {
        if let Some((oem, _)) = extract_oem_inf(line) {
            seen.insert(oem);
        }
    }
    seen.len()
}

fn ensure_writable_backup_dir(preferred: std::path::PathBuf) -> Result<std::path::PathBuf, String> {
    let try_dir = |dir: &std::path::Path| -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let probe = dir.join(".honor_super_write_test");
        std::fs::write(&probe, b"ok")?;
        let _ = std::fs::remove_file(&probe);
        Ok(())
    };
    if try_dir(&preferred).is_ok() {
        return Ok(preferred);
    }
    let fallback = std::env::var("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("HSuper")
        .join("Backups")
        .join("Drivers");
    try_dir(&fallback).map_err(|e| format!("Failed to prepare backup folder: {e}"))?;
    Ok(fallback)
}

/// Starts driver backup asynchronously with live per-driver progress and ETA.
/// Returns `true` if a new backup was started, `false` if one is already running.
pub fn start_backup_async(preferred_dir: std::path::PathBuf) -> bool {
    {
        let mut guard = BACKUP_STATUS.lock().unwrap();
        if matches!(*guard, DriverBackupStatus::Running { .. }) {
            return false;
        }
        *guard = DriverBackupStatus::Running {
            exported: 0,
            total: 0,
            current_name: String::new(),
            eta_seconds: None,
        };
    }

    std::thread::spawn(move || {
        let result = run_backup_streaming(preferred_dir);
        {
            let mut guard = BACKUP_STATUS.lock().unwrap();
            *guard = match result {
                Ok((dir, exported)) => DriverBackupStatus::Done { dir, exported },
                Err(e) => DriverBackupStatus::Error(e),
            };
        }
        crate::reactor::notify_refresh();
    });
    true
}

fn run_backup_streaming(preferred_dir: std::path::PathBuf) -> Result<(String, usize), String> {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    let total = count_oem_drivers();
    {
        let mut guard = BACKUP_STATUS.lock().unwrap();
        if let DriverBackupStatus::Running {
            total: ref mut t, ..
        } = *guard
        {
            *t = total;
        }
    }

    let dest = ensure_writable_backup_dir(preferred_dir)?;
    let dest_str = dest.to_string_lossy().to_string();

    let mut child = std::process::Command::new("pnputil.exe")
        .args(["/export-driver", "*", &dest_str])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("pnputil failed: {e}"))?;

    let start = std::time::Instant::now();
    let mut seen = std::collections::HashSet::new();
    let mut exported = 0usize;

    if let Some(stdout) = child.stdout.take() {
        let mut reader = BufReader::new(stdout);
        let mut buf = Vec::new();
        while reader.read_until(b'\n', &mut buf).unwrap_or(0) > 0 {
            let line = String::from_utf8_lossy(&buf);
            if let Some((oem, orig)) = extract_oem_inf(&line) {
                if seen.insert(oem.clone()) {
                    exported += 1;
                    let eff_total = total.max(exported);
                    let elapsed = start.elapsed().as_secs_f64();
                    let eta_seconds = if exported >= 2 && eff_total > exported && elapsed >= 0.8 {
                        let rate = exported as f64 / elapsed;
                        Some(((eff_total - exported) as f64 / rate).ceil() as u64)
                    } else {
                        None
                    };
                    let display_name = orig.unwrap_or(oem);
                    if let Ok(mut guard) = BACKUP_STATUS.lock() {
                        *guard = DriverBackupStatus::Running {
                            exported,
                            total: eff_total,
                            current_name: display_name,
                            eta_seconds,
                        };
                    }
                }
            }
            buf.clear();
        }
    }

    let status = child
        .wait()
        .map_err(|e| format!("pnputil wait failed: {e}"))?;
    if !status.success() {
        return Err(format!("pnputil exited with code {:?}", status.code()));
    }
    Ok((dest_str, exported.max(total)))
}

#[cfg(test)]
mod backup_tests {
    use super::*;

    #[test]
    fn parses_oem_and_original_inf() {
        assert_eq!(
            extract_oem_inf("Exporting driver package:   oem120.inf (applekis.inf)"),
            Some(("oem120.inf".into(), Some("applekis.inf".into())))
        );
        assert_eq!(
            extract_oem_inf("Опубликованное имя:     oem83.inf"),
            Some(("oem83.inf".into(), None))
        );
        assert_eq!(
            extract_oem_inf("Driver package exported successfully."),
            None
        );
    }

    #[test]
    fn unwraps_jsonp_and_rejects_invalid_payloads() {
        let v = unwrap_jsonp("callback123({\"ok\":true,\"n\":42});").unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["n"], 42);

        assert!(unwrap_jsonp("{\"a\":\"b\"}").is_err());
        assert!(unwrap_jsonp("not json at all").is_err());
    }

    #[test]
    fn encodes_url_query_parameters() {
        assert_eq!(url_enc("DRB-P 16"), "DRB-P%2016");
        assert_eq!(url_enc("a&b=c"), "a%26b%3Dc");
        assert_eq!(url_enc("abc_123-x.y"), "abc_123-x.y");
    }

    // Real HONOR feed labels. Class, Windows description, installed version,
    // support category, package title and version supplied by HONOR.
    const DISPLAY: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
    const NET: &str = "{4d36e972-e325-11ce-bfc1-08002be10318}";
    const SYSTEM: &str = "{4d36e97d-e325-11ce-bfc1-08002be10318}";
    const SOFTWARE: &str = "{5c4c3332-344d-483c-8739-259e934c9cc8}";
    const MAGICBOOK: [(&str, &str, &str, &str, &str, &str); 9] = [
        (
            DISPLAY,
            "NVIDIA GeForce RTX 5070 Laptop GPU",
            "32.0.16.1742",
            "Графическая плата",
            "NvGraphics 32.0.15.9174_Firmware",
            "32.0.15.9174",
        ),
        (
            NET,
            "Intel(R) Wi-Fi 6E AX211 160MHz",
            "24.50.0.4",
            "Беспроводная сеть",
            "IntelWLAN 23.140.0.3_Firmware",
            "23.140.0.3",
        ),
        (
            SYSTEM,
            "Intel(R) Platform Monitoring Technology (PMT) Driver",
            "3.1.2.6",
            "Прочее",
            "iPMT 3.1.2.6_Firmware AGWY",
            "3.1.2.6",
        ),
        (
            "{f01a9d53-3ff6-48d2-9f97-c8a7004be10c}",
            "Intel(R) AI Boost",
            "32.0.100.3103",
            "Прочее",
            "iVPU 32.0.100.3103_Firmware",
            "32.0.100.3103",
        ),
        (
            SYSTEM,
            "Intel(R) Serial IO GPIO Host Controller - INTC105E",
            "30.100.2418.12",
            "Прочее",
            "IntelSerialIO 30.100.2418.12_Firmware AGWP",
            "30.100.2418.12",
        ),
        (
            SYSTEM,
            "Intel(R) Management Engine Interface #1",
            "2433.6.3.0",
            "Прочее",
            "IntelME 2433.6.3.0_Firmware AHDE",
            "2433.6.3.0",
        ),
        (
            EXTENSION_CLASS,
            "honorcamera",
            "1.0.0.36",
            "Прочее",
            "HonorCamera 1.0.0.36_Firmware",
            "1.0.0.36",
        ),
        (
            "{ce10200c-3d93-4995-8b32-ba53ec716f73}",
            "Virtual HID driver Device",
            "1.0.24.14",
            "Прочее",
            "VHID 1.0.24.14_Firmware AGXG",
            "1.0.24.14",
        ),
        (
            SOFTWARE,
            "Windows Studio Effects Driver",
            "1.0.41.0",
            "Прочее",
            "MSFTMEP 1.0.41.0_Firmware AGXF",
            "1.0.41.0",
        ),
    ];

    fn device(class: &str, name: &str, version: &str) -> InstalledDriverEntry {
        InstalledDriverEntry {
            version: parse_version_tuple(version),
            class_guid: class.into(),
            desc_lower: name.to_lowercase(),
        }
    }

    #[test]
    fn abbreviated_catalog_matches_connected_components_not_neighboring_devices() {
        let bt = "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}";
        let npu = "{f01a9d53-3ff6-48d2-9f97-c8a7004be10c}";
        let audio = "{4d36e96c-e325-11ce-bfc1-08002be10318}";
        for (class, desc, local, name, offered) in [
            (
                bt,
                "英特尔(R) 无线 Bluetooth(R)",
                "24.90.0.3",
                "Bluetooth",
                "23.140.0.5",
            ),
            (
                npu,
                "Intel(R) AI Boost",
                "32.0.100.5600",
                "NPU",
                "32.0.100.3159",
            ),
            (npu, "AMD NPU Device", "32.0.1.2", "NPU", "32.0.1.2"),
            (
                SYSTEM,
                "Intel(R) Serial IO I2C Host Controller",
                "30.100.2418.12",
                "SerialIO",
                "30.100.2418.12",
            ),
            (
                SOFTWARE,
                "Windows Studio Effects Driver",
                "1.0.41.0",
                "MEP",
                "1.0.41.0",
            ),
            (
                audio,
                "适用于 USB 音频的英特尔® 智音技术",
                "20.40.11988.3",
                "ISST",
                "20.40.11988.3",
            ),
            (
                SYSTEM,
                "Intel(R) Integrated Sensor Solution",
                "5.8.36.0",
                "ISH",
                "5.8.36.0",
            ),
            (
                SYSTEM,
                "Intel(R) Management Engine Interface #1",
                "2505.7.2.0",
                "CSME",
                "2505.7.2.0",
            ),
        ] {
            let title = format!("{name} {offered}_Firmware");
            let version = |entries: &[InstalledDriverEntry]| {
                installed_driver_version("Прочие", &title, offered, entries)
            };
            assert_eq!(
                version(&[
                    device(class, desc, local),
                    device(SYSTEM, "Intel(R) ISS HID Bus", "5.8.36.4")
                ])
                .as_deref(),
                Some(local),
                "{title}"
            );
            assert_eq!(version(&[device(DISPLAY, desc, local)]), None);
            assert_eq!(
                version(&[device(class, desc, local), device(class, desc, "9.0.0.0")]),
                None
            );
            let label = package_name(&title, offered);
            assert!(!label.contains("Firmware") && !label.contains(offered) && !label.is_empty());
        }
        assert_eq!(
            package_name("Adapter AX211 1.2_Firmware AGWP", "1.2"),
            "Adapter AX211 AGWP"
        );
        assert_eq!(
            package_name("FingerPrint 20250721_Firmware", "20250721"),
            crate::i18n::t("Fingerprint reader")
        );
        assert_eq!(category_name("Прочие"), crate::i18n::t("Other drivers"));
        assert_eq!(
            package_name("MEP 1.0.41.0_ Firmware", "1.0.41.0"),
            crate::i18n::t("Windows Studio Effects")
        );
    }

    #[test]
    fn vendor_qualifiers_distinguish_packages() {
        let amd = device(
            "{f01a9d53-3ff6-48d2-9f97-c8a7004be10c}",
            "AMD NPU Device",
            "32.0.1.2",
        );
        for title in [
            "Intel NPU",
            "iVPU",
            "NPU_Intel",
            "Intel_NPU",
            "Qualcomm NPU",
        ] {
            assert_eq!(
                installed_driver_version("Other", title, "32.0.1.2", std::slice::from_ref(&amd)),
                None
            );
        }
        for title in ["AMD NPU", "AMD_NPU"] {
            assert_eq!(
                installed_driver_version(
                    "Other",
                    title,
                    "31.0.1.2",
                    &[amd.clone(), device(SYSTEM, "Unrelated", "31.0.1.2")]
                )
                .as_deref(),
                Some("32.0.1.2")
            );
        }
        for title in ["FingerPrint_Goodix", "Bluetooth_Realtek"] {
            let label = package_name(&format!("{title} 1.2_Firmware"), "1.2");
            assert!(label.ends_with(title.split_once('_').unwrap().1), "{label}");
        }
    }

    #[test]
    fn generic_bluetooth_requires_a_unique_radio_version() {
        let class = "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}";
        let mut devices = vec![
            device(class, "Microsoft Bluetooth Enumerator", "10.0.1.0"),
            device(class, "Realtek Bluetooth Adapter", "1.2.3.4"),
        ];
        let check = |title: &str, devices: &[InstalledDriverEntry]| {
            installed_driver_version("Bluetooth", title, "1.2.3.4", devices)
        };
        assert_eq!(check("Bluetooth", &devices).as_deref(), Some("1.2.3.4"));
        assert_eq!(check("Intel Bluetooth", &devices), None);
        devices.push(device(class, "Intel Wireless Bluetooth", "24.90.0.3"));
        assert_eq!(check("Bluetooth", &devices), None);
        assert_eq!(
            check("Intel Bluetooth", &devices).as_deref(),
            Some("24.90.0.3")
        );
    }

    #[test]
    fn a_package_date_does_not_establish_an_update() {
        use serde_json::json;
        let cats = [json!({"knowTypeId":"1","knowTypeName":"Отпечаток пальца"})];
        let entry = device(
            "{53d29ef7-377c-4d14-864b-eb3a85769359}",
            "Goodix Moc Fingerprint",
            "3.4.151.130",
        );
        let catalog = collect_catalog_from_policies(
            "test".into(),
            "",
            &cats,
            &[entry],
            None,
            |_| {
                Ok(json!({"responseData":{"detailList":[{
                    "resourceTitle":"FingerPrint 20250721_Firmware","versionNumber":"20250721","downloadUrl":"https://update.platform.hihonorcloud.com/test.zip"
                }]}}))
            },
        );
        assert!(catalog.installed.is_empty());
        assert_eq!(
            catalog.packages[0].action,
            PackageAction::Verify(Some("3.4.151.130".into()))
        );
    }

    #[test]
    #[ignore = "queries the HONOR catalog and reads the local Windows driver inventory"]
    fn read_local_catalog() {
        let catalog = fetch_catalog().unwrap();
        assert!(catalog.checked_categories > 0);
        for item in catalog.installed {
            println!(
                "{}: {} / {} (newer={})",
                package_name(&item.title, &item.catalog_version),
                item.installed_version,
                item.catalog_version,
                item.newer
            );
        }
        for pkg in catalog.packages {
            println!(
                "{}: {:?} / {}",
                package_name(&pkg.title, &pkg.version),
                pkg.action,
                pkg.version
            );
        }
    }

    fn magicbook_catalog(entries: &[InstalledDriverEntry]) -> DriverCatalogResult {
        use serde_json::json;
        let cats = ["Графическая плата", "Беспроводная сеть", "Прочее"]
            .map(|name| json!({"knowTypeId":name, "knowTypeName":name}));
        collect_catalog_from_policies("test".into(), "3.04", &cats, entries, None, |id| {
            let rows: Vec<_> = MAGICBOOK
                .iter()
                .filter(|row| row.3 == id)
                .map(|row| {
                    json!({"resourceTitle":row.4, "versionNumber":row.5,
                    "downloadUrl":"https://update.platform.hihonorcloud.com/example.zip"})
                })
                .collect();
            Ok(json!({"responseData":{"detailList":rows}}))
        })
    }

    #[test]
    fn magicbook_catalog_separates_equal_newer_and_actual_updates() {
        let mut entries = MAGICBOOK.map(|(class, name, local, ..)| device(class, name, local));
        let result = magicbook_catalog(&entries);
        assert!(result.packages.is_empty());
        assert_eq!(result.installed.len(), 9);
        assert_eq!(result.installed.iter().filter(|item| item.newer).count(), 2);
        for (item, expected) in result.installed.iter().zip(MAGICBOOK) {
            assert_eq!(item.installed_version, expected.2);
            assert_eq!(item.catalog_version, expected.5);
        }
        entries[0].version = parse_version_tuple("31.0.101.5590");
        entries[1].version = parse_version_tuple("23.90.0.5");
        let result = magicbook_catalog(&entries);
        assert_eq!(result.packages.len(), 2);
        assert_eq!(
            result.packages[0].action,
            PackageAction::Update("31.0.101.5590".into())
        );
        assert_eq!(
            result.packages[1].action,
            PackageAction::Update("23.90.0.5".into())
        );
    }

    #[test]
    fn unverified_or_conflicting_devices_cannot_hide_honor_updates() {
        let entries = [
            device(DISPLAY, "Intel Arc Graphics", "32.0.101.9901"),
            device(NET, "Intel Ethernet Controller", "30.1.1.1"),
            device(
                SOFTWARE,
                "Intel Management Engine WMI Provider",
                "2436.6.5.0",
            ),
            device(SYSTEM, "Intel Serial IO I2C Host", "30.100.2418.12"),
            device(SYSTEM, "Intel Serial IO GPIO Host", "30.100.2418.11"),
            device(SOFTWARE, "Windows Camera Effects", "1.0.41.0"),
            device(
                "{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}",
                "FHD Camera",
                "10.0.26100.1",
            ),
        ];
        let result = magicbook_catalog(&entries);
        assert!(result.installed.is_empty());
        assert_eq!(result.packages.len(), 9);
        assert!(result
            .packages
            .iter()
            .all(|package| package.action == PackageAction::Verify(None)));
    }

    #[test]
    fn localizes_catalog_aliases_and_partial_load_categories() {
        for (raw, key) in [
            ("Горячая кнопка", "Hotkeys"),
            ("Звуковая плата", "Audio"),
            ("Отпечаток пальца", "Fingerprint reader"),
        ] {
            assert_eq!(category_name(&format!("{raw}\u{a0}")), crate::i18n::t(key));
        }
        for (alias, full) in [
            ("BT", "Bluetooth"),
            ("IntelBT", "Bluetooth"),
            ("IntelISST", "ISST"),
            ("InteliPMT", "iPMT"),
        ] {
            assert_eq!(package_name(alias, "1.0"), package_name(full, "1.0"));
        }
    }

    #[test]
    fn camera_driver_and_extension_use_distinct_version_branches() {
        let class = "{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}";
        let camera = device(class, "Realtek PC Camera Driver", "10.0.22000.20371");
        let extension = device(EXTENSION_CLASS, "HonorCamera", "1.0.0.36");
        let version = |remote: &str, devices: &[InstalledDriverEntry]| {
            installed_driver_version("Other", "HonorCamera", remote, devices)
        };
        let active = [camera, extension];
        for remote in ["10.0.22000.20371", "1.0.0.36"] {
            assert_eq!(version(remote, &active).as_deref(), Some(remote));
        }
        assert_eq!(version("10.0.22000.20371", &active[1..]), None);
        for (index, offered, installed) in [
            (0, "10.0.26100.1", "10.0.22000.20371"),
            (1, "1.1.0.0", "1.0.0.36"),
        ] {
            let current = &active[index];
            assert_eq!(version(offered, &active).as_deref(), Some(installed));
            let other = device(&current.class_guid, &current.desc_lower, offered);
            assert_eq!(version(offered, &[current.clone(), other]), None);
        }
        assert_eq!(
            version(
                "10.0.22000.20371",
                &[device(class, "USB Camera", "10.0.22000.20371")]
            ),
            None
        );
    }

    #[test]
    fn camera_extension_requires_vendor_catalog_and_version_section() {
        let inf = "[Version]\r\nClass = Extension\r\nCatalogFile = HonorCamera.cat ; comment\r\nDriverVer=12/13/2024,1.0.0.36\r\n[Other]\r\nDriverVer=1/1/2025,2.0.0.1";
        let wide: Vec<_> = format!("\u{feff}{inf}")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for bytes in [inf.as_bytes(), wide.as_slice()] {
            let entry = camera_extension(bytes).unwrap();
            assert_eq!(entry.version, [1, 0, 0, 36]);
            assert!(is_already_installed_driver(
                "Other",
                "HonorCamera",
                "1.0.0.36",
                &[entry]
            ));
        }
        for bad in [
            inf.replace("HonorCamera", "Other"),
            inf.replace("Extension", "Camera"),
            inf.replace("1.0.0.36", "broken"),
            inf.replace("[Version]", "[Other]"),
        ] {
            assert!(camera_extension(bad.as_bytes()).is_none());
        }
    }

    #[test]
    fn compares_driver_and_bios_versions_accurately() {
        assert_eq!(parse_version_tuple("V3.04"), vec![3, 4]);
        assert_eq!(parse_version_tuple("31.0.101.5590"), vec![31, 0, 101, 5590]);
        assert!(is_newer_version("3.05", "3.04"));
        assert!(is_newer_version("31.0.101.5600", "31.0.101.5590"));
        assert!(!is_newer_version("3.04", "3.04"));
        assert!(!is_newer_version("3.03", "3.04"));

        let installed = vec![
            InstalledDriverEntry {
                version: vec![31, 0, 101, 5590],
                class_guid: "{4d36e968-e325-11ce-bfc1-08002be10318}".into(),
                desc_lower: "intel(r) arc(tm) graphics".into(),
            },
            InstalledDriverEntry {
                version: vec![23, 40, 0, 4],
                class_guid: "{4d36e972-e325-11ce-bfc1-08002be10318}".into(),
                desc_lower: "intel(r) wi-fi 6e ax211 160mhz".into(),
            },
        ];
        assert!(is_already_installed_driver(
            "Graphics",
            "Intel Arc Graphics Driver",
            "31.0.101.5590",
            &installed
        ));
        assert!(!is_already_installed_driver(
            "Graphics",
            "Intel Arc Graphics Driver",
            "31.0.101.5600",
            &installed
        ));
    }

    #[test]
    fn binds_installed_version_check_to_matching_component_and_class() {
        let installed = vec![
            InstalledDriverEntry {
                version: vec![10, 0, 2200, 1],
                class_guid: "{4d36e96c-e325-11ce-bfc1-08002be10318}".into(),
                desc_lower: "realtek(r) audio".into(),
            },
            InstalledDriverEntry {
                version: vec![32, 0, 15, 9174],
                class_guid: "{4d36e968-e325-11ce-bfc1-08002be10318}".into(),
                desc_lower: "nvidia geforce rtx 5070 laptop gpu".into(),
            },
        ];
        // Unrelated audio device with identical version must not mark Graphics update installed.
        assert!(!is_already_installed_driver(
            "Graphics",
            "Intel Arc Graphics Driver",
            "10.0.2200.1",
            &installed
        ));
        // Installed NVIDIA driver must not satisfy an Intel Graphics package of same version.
        assert!(!is_already_installed_driver(
            "Graphics",
            "Intel Arc Graphics Driver",
            "32.0.15.9174",
            &installed
        ));
        // Matching NVIDIA Graphics package is detected as installed.
        assert!(is_already_installed_driver(
            "Graphics",
            "NVIDIA GeForce VGA Driver",
            "32.0.15.9174",
            &installed
        ));
        // Short "BT" token routes to Bluetooth class, not unrelated Intel/other devices.
        let intel_only = vec![InstalledDriverEntry {
            version: vec![23, 60, 0, 1],
            class_guid: "{4d36e972-e325-11ce-bfc1-08002be10318}".into(),
            desc_lower: "intel(r) wi-fi 6e ax211".into(),
        }];
        assert!(!is_already_installed_driver(
            "BT",
            "Intel BT Driver",
            "23.60.0.1",
            &intel_only
        ));
        assert!(!is_already_installed_driver(
            "Misc",
            "Intel Sensor Hub",
            "23.60.0.1",
            &intel_only
        ));
    }

    #[test]
    fn excludes_oem_pc_manager_bloatware_entries() {
        assert!(is_excluded_driver_entry("Software", "HONOR PC Manager"));
        assert!(is_excluded_driver_entry("OSD", "Honor OSD Service"));
        assert!(!is_excluded_driver_entry("BIOS", "BIOS Update 3.05"));
        assert!(!is_excluded_driver_entry(
            "Graphics",
            "Intel Arc Graphics Driver"
        ));
    }

    #[test]
    fn validates_trusted_driver_download_domains_only() {
        assert!(is_trusted_driver_url(
            "https://update.platform.hihonorcloud.com/pkg/bios.exe"
        ));
        assert!(is_trusted_driver_url(
            "https://consumer-tkbdownload.huawei.com/driver.zip"
        ));
        assert!(is_trusted_driver_url(
            "https://update.dbankcdn.com/download/chipset.exe"
        ));
        assert!(!is_trusted_driver_url(
            "http://update.platform.hihonorcloud.com/pkg/bios.exe"
        ));
        assert!(!is_trusted_driver_url(
            "https://evil-hihonor.com/malware.exe"
        ));
        assert!(!is_trusted_driver_url(
            "file:///C:/Windows/System32/cmd.exe"
        ));
        assert!(!is_trusted_driver_url(""));
    }

    #[test]
    fn sanitizes_driver_package_filenames_against_path_traversal() {
        let f = safe_package_filename(
            r"..\..\Windows\System32\evil",
            "https://update.dbankcdn.com/pkg/bios.ZIP?token=1",
        );
        assert!(!f.contains(".."));
        assert!(!f.contains('\\'));
        assert!(!f.contains('/'));
        assert!(f.ends_with(".zip"));

        assert_eq!(
            safe_package_filename("///", "https://update.dbankcdn.com/a.bat"),
            "driver.exe"
        );
    }

    #[test]
    fn matches_short_driver_tokens_only_as_whole_words() {
        assert!(matches_driver_token("INTEL AI BOOST NPU DRIVER", "NPU"));
        assert!(!matches_driver_token(
            "MICROSOFT INPUT CONFIGURATION DEVICE",
            "NPU"
        ));
        assert!(matches_driver_token("MAGICBOOK PRO 16", "MAGICBOOK"));
    }

    #[test]
    fn restore_drivers_rejects_missing_and_empty_folders() {
        let missing = std::env::temp_dir().join("hsuper_missing_drivers_dir_12345");
        assert!(restore_drivers_from_dir(&missing).is_err());

        let empty = std::env::temp_dir().join(format!("hsuper_empty_drv_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&empty);
        assert!(restore_drivers_from_dir(&empty).is_err());
        let _ = std::fs::remove_dir_all(&empty);
    }

    #[test]
    fn verify_authenticode_rejects_unsigned_temp_file() {
        let tmp = std::env::temp_dir().join(format!("hsuper_unsigned_{}.exe", std::process::id()));
        std::fs::write(&tmp, b"MZnot-signed").unwrap();
        assert!(verify_authenticode_signature(&tmp).is_err());
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn selects_best_installer_and_detects_bios_packages() {
        let root = Path::new(r"C:\Temp\pkg");
        let files = vec![
            root.join("unins000.exe"),
            root.join("vcredist_x64.exe"),
            root.join("sub").join("helper.exe"),
            root.join("driver").join("drv.inf"),
            root.join("Setup.exe"),
        ];
        let (exe, infs) = select_best_installer_from_paths(root, &files);
        assert_eq!(exe, Some(root.join("Setup.exe")));
        assert_eq!(infs, 1);

        let inf_only = vec![root.join("a.inf"), root.join("sub").join("b.inf")];
        let (exe2, infs2) = select_best_installer_from_paths(root, &inf_only);
        assert_eq!(exe2, None);
        assert_eq!(infs2, 2);

        assert!(is_bios_package("MagicBook Pro 16 BIOS 1.12", "Drivers"));
        assert!(is_bios_package("System Update", "BIOS Firmware"));
        assert!(!is_bios_package(
            "FingerPrint_20250522_Firmware",
            "Firmware"
        ));
        assert!(!is_bios_package("Intel Wireless Bluetooth", "Bluetooth"));
    }

    fn zip_crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn build_test_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for &(name, data) in entries {
            let name_b = name.as_bytes();
            let crc = zip_crc32(data);
            let sz = data.len() as u32;
            let nl = name_b.len() as u16;
            let lfh_offset = out.len() as u32;

            out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // stored
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&sz.to_le_bytes());
            out.extend_from_slice(&sz.to_le_bytes());
            out.extend_from_slice(&nl.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_b);
            out.extend_from_slice(data);

            cd.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&sz.to_le_bytes());
            cd.extend_from_slice(&sz.to_le_bytes());
            cd.extend_from_slice(&nl.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&lfh_offset.to_le_bytes());
            cd.extend_from_slice(name_b);
        }
        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn extracts_nested_zip_packages_and_finds_installer() {
        let base = std::env::temp_dir().join(format!("hsuper_nested_zip_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let inner_bytes = build_test_zip(&[("FingerPrint_20250523.exe", b"MZdummy")]);
        let outer_bytes = build_test_zip(&[
            ("ReleaseDoc/FingerPrint_Changelog.docx", b"doc"),
            (
                "Software/HONOR MagicBook Pro 16 2025_FingerPrint_20250522.zip",
                &inner_bytes,
            ),
        ]);
        let outer_zip = base.join("FingerPrint_20250522_Firmware.zip");
        let extract_dir = base.join("FingerPrint_20250522_Firmware_extracted");
        std::fs::write(&outer_zip, &outer_bytes).unwrap();

        let files = extract_zip_archive(&outer_zip, &extract_dir).unwrap();
        let (exe, infs) = select_best_installer_from_paths(&extract_dir, &files);
        assert_eq!(infs, 0);
        assert_eq!(
            exe.as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some("FingerPrint_20250523.exe")
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn dated_fingerprint_package_is_not_a_numeric_driver_version() {
        let entry = device(
            "{53d29ef7-377c-4d14-864b-eb3a85769359}",
            "Goodix Moc Fingerprint",
            "3.4.151.130",
        );
        assert_eq!(
            installed_driver_version(
                "Отпечаток пальца",
                "FingerPrint 20250721_Firmware",
                "20250721",
                &[entry]
            ),
            Some("3.4.151.130".into())
        );
        assert_eq!(
            installed_driver_version(
                "Fingerprint",
                "FingerPrint 20250721_Firmware",
                "20250721",
                &[device(DISPLAY, "Fingerprint", "1.0.0.0")]
            ),
            None
        );
    }

    #[test]
    fn distinct_device_models_and_audio_do_not_hide_updates() {
        for (old, new) in [
            ("Intel Wi-Fi AX201", "Intel Wi-Fi AX211"),
            ("NVIDIA GeForce RTX 4050", "NVIDIA GeForce RTX 4060"),
            ("Realtek RTL8852BE", "Realtek RTL8822BE"),
        ] {
            let store = upsert_installed_package_store(None, "Driver", old, "1.2.3.4");
            assert!(!is_locally_recorded_package_installed(
                "Driver",
                new,
                "1.2.3.4",
                Some(&store)
            ));
            assert!(!matches_device_model(
                &new.to_lowercase(),
                &old.to_lowercase()
            ));
            assert!(matches_device_model(
                &new.to_lowercase(),
                &new.to_lowercase()
            ));
        }
        let audio = InstalledDriverEntry {
            version: vec![1, 2, 3, 4],
            class_guid: "{4d36e96c-e325-11ce-bfc1-08002be10318}".into(),
            desc_lower: "nvidia high definition audio".into(),
        };
        assert!(!is_already_installed_driver(
            "Graphics",
            "NVIDIA Graphics Driver",
            "1.2.3.4",
            &[audio]
        ));
    }

    #[test]
    fn malformed_catalog_rows_keep_valid_packages_but_prevent_all_clear() {
        use serde_json::json;
        let cats = [
            json!({"knowTypeId":"ok","knowTypeName":"WLAN"}),
            json!({"knowTypeId":7,"knowTypeName":"Graphics"}),
            json!({"knowTypeId":"empty","knowTypeName":"Audio"}),
        ];
        for bad in [json!(null), json!({"versionNumber":"1.0"})] {
            let result =
                collect_catalog_from_policies("code".into(), "1", &cats, &[], None, |id| {
                    let rows = if id == "empty" {
                        json!([])
                    } else {
                        json!([bad, {"resourceTitle":"Wi-Fi","versionNumber":"1.2.3.4",
                        "downloadUrl":"https://update.platform.hihonorcloud.com/w.exe"}])
                    };
                    Ok(json!({"responseData":{"detailList":rows}}))
                });
            assert_eq!(result.checked_categories, 1);
            assert_eq!(result.failed_categories, ["WLAN", "Graphics"]);
            assert_eq!(result.packages.len(), 1);
        }
    }

    #[test]
    fn tracks_confirmed_firmware_packages_without_hiding_newer_versions() {
        let store = upsert_installed_package_store(
            None,
            "Отпечаток пальца",
            "FingerPrint 20250522_Firmware",
            "20250522",
        );
        assert!(is_locally_recorded_package_installed(
            "Отпечаток пальца",
            "FingerPrint 20250522_Firmware",
            "20250522",
            Some(&store),
        ));
        assert!(!is_locally_recorded_package_installed(
            "Отпечаток пальца",
            "FingerPrint 20260601_Firmware",
            "20260601",
            Some(&store),
        ));
    }

    #[test]
    fn tracks_partial_category_failures_and_filters_oem_and_bios_in_catalog() {
        let cats = vec![
            serde_json::json!({"knowTypeId": "1", "knowTypeName": "BIOS"}),
            serde_json::json!({"knowTypeId": "2", "knowTypeName": "Audio"}),
            serde_json::json!({"knowTypeId": "3", "knowTypeName": "Graphics"}),
            serde_json::json!({"knowTypeId": "4", "knowTypeName": "HONOR PC Manager"}),
        ];
        let installed = vec![InstalledDriverEntry {
            version: vec![32, 0, 15, 9174],
            class_guid: "{4d36e968-e325-11ce-bfc1-08002be10318}".into(),
            desc_lower: "nvidia geforce rtx 5070 laptop gpu".into(),
        }];
        let res = collect_catalog_from_policies(
            "OFFER1".into(),
            "3.04",
            &cats,
            &installed,
            None,
            |cat_id| match cat_id {
                "1" => Ok(serde_json::json!({
                    "responseData": {
                        "detailList": [
                            {"resourceTitle": "BIOS 3.04", "versionNumber": "3.04", "downloadUrl": "https://update.platform.hihonorcloud.com/b304.exe"},
                            {"resourceTitle": "BIOS 3.05", "versionNumber": "3.05", "downloadUrl": "https://update.platform.hihonorcloud.com/b305.exe", "updateTime": "2026-05-01 12:00:00"}
                        ]
                    }
                })),
                "2" => Err("timeout".into()),
                "3" => Ok(serde_json::json!({
                    "responseData": {
                        "detailList": [
                            {"resourceTitle": "NVIDIA GeForce VGA Driver", "versionNumber": "32.0.15.9174", "downloadUrl": "https://update.platform.hihonorcloud.com/nv.exe"},
                            {"resourceTitle": "Intel Arc Graphics Driver", "versionNumber": "32.0.101.6651", "downloadUrl": "https://update.platform.hihonorcloud.com/arc.exe"}
                        ]
                    }
                })),
                _ => Err("unexpected".into()),
            },
        );
        assert_eq!(res.checked_categories, 2);
        assert_eq!(res.failed_categories, vec!["Audio".to_string()]);
        assert_eq!(res.packages.len(), 2);
        assert_eq!(res.packages[0].title, "BIOS 3.05");
        assert_eq!(res.packages[0].release_date.as_deref(), Some("2026-05-01"));
        assert_eq!(res.packages[1].title, "Intel Arc Graphics Driver");

        // Category returning JSON without detailList must be counted as failed, NOT checked
        let malformed = collect_catalog_from_policies(
            "OFFER1".into(),
            "3.04",
            &[serde_json::json!({"knowTypeId": "9", "knowTypeName": "Chipset"})],
            &[],
            None,
            |_| Ok(serde_json::json!({"responseData": {}})),
        );
        assert_eq!(malformed.checked_categories, 0);
        assert_eq!(malformed.failed_categories, vec!["Chipset".to_string()]);
    }

    #[test]
    fn matches_multilingual_driver_domains_without_cross_contaminating_vendors() {
        let entries = vec![
            InstalledDriverEntry {
                version: vec![6, 0, 9600, 1],
                class_guid: "{4d36e96c-e325-11ce-bfc1-08002be10318}".into(),
                desc_lower: "realtek(r) audio".into(),
            },
            InstalledDriverEntry {
                version: vec![2024, 0, 10, 220],
                class_guid: "{4d36e972-e325-11ce-bfc1-08002be10318}".into(),
                desc_lower: "realtek 8852be wireless lan wi-fi 6".into(),
            },
            InstalledDriverEntry {
                version: vec![23, 80, 0, 3],
                class_guid: "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}".into(),
                desc_lower: "intel(r) wireless bluetooth(r)".into(),
            },
            InstalledDriverEntry {
                version: vec![10, 0, 26100, 1],
                class_guid: "{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}".into(),
                desc_lower: "integrated ir camera".into(),
            },
            InstalledDriverEntry {
                version: vec![20, 1, 0, 1012],
                class_guid: "{4d36e97b-e325-11ce-bfc1-08002be10318}".into(),
                desc_lower: "intel rst vmd controller".into(),
            },
        ];
        // Realtek Audio version must not satisfy Realtek WLAN package and vice versa
        assert!(!is_already_installed_driver(
            "Беспроводная сеть",
            "Realtek WLAN Driver",
            "6.0.9600.1",
            &entries
        ));
        assert!(is_already_installed_driver(
            "Беспроводная сеть",
            "Realtek WLAN Driver",
            "2024.0.10.220",
            &entries
        ));
        assert!(is_already_installed_driver(
            "声卡",
            "Realtek Audio",
            "6.0.9600.1",
            &entries
        ));
        // Short "BT" matches Bluetooth class
        assert!(is_already_installed_driver(
            "BT",
            "Intel BT Driver",
            "23.80.0.3",
            &entries
        ));
        // Camera and RST/Storage in Russian/English
        assert!(is_already_installed_driver(
            "Камера",
            "Webcam Driver",
            "10.0.26100.1",
            &entries
        ));
        assert!(is_already_installed_driver(
            "Накопитель",
            "Intel RST VMD Driver",
            "20.1.0.1012",
            &entries
        ));

        // Realtek PCIe GbE Ethernet with version 1.2.3.4 must hide NEITHER Intel Wi-Fi NOR Realtek Audio
        let gbe_only = vec![InstalledDriverEntry {
            version: vec![1, 2, 3, 4],
            class_guid: "{4d36e972-e325-11ce-bfc1-08002be10318}".into(),
            desc_lower: "realtek pcie gbe family controller".into(),
        }];
        assert!(!is_already_installed_driver(
            "WLAN",
            "Intel Wi-Fi Driver",
            "1.2.3.4",
            &gbe_only
        ));
        assert!(!is_already_installed_driver(
            "Audio",
            "Realtek Audio Driver",
            "1.2.3.4",
            &gbe_only
        ));
        assert!(is_already_installed_driver(
            "LAN",
            "Realtek Ethernet Driver",
            "1.2.3.4",
            &gbe_only
        ));

        // Realtek Bluetooth adapter v1.2.3.4 must NOT hide Intel Wireless Bluetooth v1.2.3.4
        let realtek_bt = vec![InstalledDriverEntry {
            version: vec![1, 2, 3, 4],
            class_guid: "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}".into(),
            desc_lower: "realtek bluetooth adapter".into(),
        }];
        assert!(!is_already_installed_driver(
            "Bluetooth",
            "Intel Wireless Bluetooth",
            "1.2.3.4",
            &realtek_bt
        ));
        assert!(is_already_installed_driver(
            "Bluetooth",
            "Realtek Bluetooth Driver",
            "1.2.3.4",
            &realtek_bt
        ));

        // Intel Wi-Fi 6 AX201 v1.2.3.4 must NOT hide Broadcom / MediaTek / Qualcomm Wi-Fi packages
        let intel_wifi = vec![InstalledDriverEntry {
            version: vec![1, 2, 3, 4],
            class_guid: "{4d36e972-e325-11ce-bfc1-08002be10318}".into(),
            desc_lower: "intel(r) wi-fi 6 ax201 160mhz".into(),
        }];
        assert!(!is_already_installed_driver(
            "WLAN",
            "Broadcom Wi-Fi Driver",
            "1.2.3.4",
            &intel_wifi
        ));
        assert!(!is_already_installed_driver(
            "WLAN",
            "MediaTek Wi-Fi Driver",
            "1.2.3.4",
            &intel_wifi
        ));
        assert!(is_already_installed_driver(
            "WLAN",
            "Intel Wi-Fi Driver",
            "1.2.3.4",
            &intel_wifi
        ));

        // Intel Wireless Bluetooth must NOT hide Intel Wi-Fi due to word "wireless"
        let intel_bt = vec![InstalledDriverEntry {
            version: vec![1, 2, 3, 4],
            class_guid: "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}".into(),
            desc_lower: "intel(r) wireless bluetooth(r)".into(),
        }];
        assert!(!is_already_installed_driver(
            "WLAN",
            "Intel Wi-Fi Driver",
            "1.2.3.4",
            &intel_bt
        ));

        // Intel Iris Xe Graphics must NOT hide AMD Radeon Graphics of same version
        let iris_only = vec![InstalledDriverEntry {
            version: vec![1, 2, 3, 4],
            class_guid: "{4d36e968-e325-11ce-bfc1-08002be10318}".into(),
            desc_lower: "intel(r) iris(r) xe graphics".into(),
        }];
        assert!(!is_already_installed_driver(
            "Graphics",
            "AMD Radeon Graphics",
            "1.2.3.4",
            &iris_only
        ));
        assert!(is_already_installed_driver(
            "Graphics",
            "Intel Iris Xe Graphics",
            "1.2.3.4",
            &iris_only
        ));
    }

    #[test]
    fn prunes_only_matching_recorded_packages_from_catalog() {
        let store = upsert_installed_package_store(
            None,
            "Отпечаток пальца",
            "FingerPrint 20250522_Firmware",
            "20250522",
        );
        let mut catalog = DriverCatalogResult {
            offering_code: Some("OFFER1".into()),
            installed: Vec::new(),
            packages: vec![
                DriverPackage {
                    title: "FingerPrint 20250522_Firmware".into(),
                    category: "Отпечаток пальца".into(),
                    version: "20250522".into(),
                    action: PackageAction::Verify(None),
                    release_date: None,
                    download_url: "https://update.platform.hihonorcloud.com/fp1.zip".into(),
                },
                DriverPackage {
                    title: "FingerPrint 20260601_Firmware".into(),
                    category: "Отпечаток пальца".into(),
                    version: "20260601".into(),
                    action: PackageAction::Verify(None),
                    release_date: None,
                    download_url: "https://update.platform.hihonorcloud.com/fp2.zip".into(),
                },
            ],
            checked_categories: 1,
            failed_categories: Vec::new(),
        };
        prune_recorded_packages_with(&mut catalog, Some(&store));
        assert_eq!(catalog.packages.len(), 1);
        assert_eq!(catalog.packages[0].version, "20260601");
    }
}

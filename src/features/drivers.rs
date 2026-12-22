use crate::native::registry;
use crate::native::win32;
use serde::Serialize;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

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
    pub release_date: Option<String>,
    pub download_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverCatalogResult {
    pub offering_code: Option<String>,
    pub packages: Vec<DriverPackage>,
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
        if !s.is_empty() && !identifiers.iter().any(|x: &String| x.eq_ignore_ascii_case(s)) {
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
    let open = text.find('(').ok_or_else(|| "Invalid JSONP response".to_string())?;
    let close = text.rfind(')').ok_or_else(|| "Invalid JSONP response".to_string())?;
    if close <= open {
        return Err("Invalid JSONP bounds".into());
    }
    serde_json::from_str(&text[open + 1..close]).map_err(|e| format!("JSON parse error: {e}"))
}

fn url_enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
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
    date_yyyymmdd: Option<u32>,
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

fn parse_windows_driver_date(raw: &str) -> Option<u32> {
    let parts: Vec<u32> = raw
        .trim()
        .split(['-', '/', '.'])
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.trim().parse::<u32>().ok())
        .collect();
    if parts.len() != 3 {
        return None;
    }
    let (y, m, d) = if parts[0] >= 1990 {
        (parts[0], parts[1], parts[2])
    } else if parts[2] >= 1990 {
        (parts[2], parts[0], parts[1])
    } else {
        return None;
    };
    if (1990..=2099).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
        Some(y * 10_000 + m * 100 + d)
    } else {
        None
    }
}

fn read_installed_drivers() -> Vec<InstalledDriverEntry> {
    let mut entries = Vec::new();
    let base = r"SYSTEM\CurrentControlSet\Control\Class";
    for class_guid in registry::list_hklm_subkeys(base) {
        let class_path = format!(r"{base}\{class_guid}");
        let guid_lower = class_guid.to_ascii_lowercase();
        for sub in registry::list_hklm_subkeys(&class_path) {
            if sub.len() == 4 && sub.chars().all(|c| c.is_ascii_digit()) {
                let dev_path = format!(r"{class_path}\{sub}");
                if let Some(ver) = registry::read_hklm_string(&dev_path, "DriverVersion") {
                    let parsed = parse_version_tuple(&ver);
                    if parsed.len() >= 2 {
                        let date_yyyymmdd = registry::read_hklm_string(&dev_path, "DriverDate")
                            .and_then(|d| parse_windows_driver_date(&d));
                        let desc_lower = registry::read_hklm_string(&dev_path, "DriverDesc")
                            .unwrap_or_default()
                            .to_lowercase();
                        entries.push(InstalledDriverEntry {
                            version: parsed,
                            date_yyyymmdd,
                            class_guid: guid_lower.clone(),
                            desc_lower,
                        });
                    }
                }
            }
        }
    }
    entries
}

fn is_already_installed_driver(remote: &str, installed_versions: &[Vec<u32>]) -> bool {
    let r = parse_version_tuple(remote);
    if r.len() < 2 {
        return false;
    }
    installed_versions.iter().any(|inst| {
        if *inst == r {
            return true;
        }
        // Same major.minor.build family with installed >= remote (typical for 4-part Windows driver versions)
        if r.len() >= 4 && inst.len() >= 4 && inst[0] == r[0] && inst[1] == r[1] && inst[2] == r[2] {
            return inst[3] >= r[3];
        }
        false
    })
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

fn is_date_firmware_covered(
    category: &str,
    title: &str,
    remote_ver: &str,
    entries: &[InstalledDriverEntry],
) -> bool {
    let Some(remote_ymd) = parse_remote_yyyymmdd(remote_ver) else {
        return false;
    };
    if is_biometric_package(category, title) {
        return entries.iter().any(|e| {
            let is_bio = e.class_guid == "{53d29ef7-377c-4d14-864b-eb3a85769359}"
                || e.desc_lower.contains("finger")
                || e.desc_lower.contains("biometric")
                || e.desc_lower.contains("egis");
            is_bio && e.date_yyyymmdd.is_some_and(|d| d >= remote_ymd)
        });
    }
    false
}

fn normalize_package_family(category: &str, title: &str) -> String {
    let clean = |s: &str| -> String {
        let mapped: String = s
            .to_lowercase()
            .chars()
            .map(|c| {
                if c.is_alphabetic() {
                    c
                } else {
                    ' '
                }
            })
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
    let existing = registry::read_hkcu_string(
        registry::H_SUPER_KEY,
        "Drivers.InstalledPackages",
    );
    let updated = upsert_installed_package_store(existing.as_deref(), category, title, version);
    let _ = registry::write_hkcu_string(
        registry::H_SUPER_KEY,
        "Drivers.InstalledPackages",
        Some(&updated),
    );
}

pub fn prune_recorded_packages(catalog: &mut DriverCatalogResult) {
    let recorded = registry::read_hkcu_string(
        registry::H_SUPER_KEY,
        "Drivers.InstalledPackages",
    );
    if recorded.is_none() {
        return;
    }
    catalog.packages.retain(|pkg| {
        !is_locally_recorded_package_installed(
            &pkg.category,
            &pkg.title,
            &pkg.version,
            recorded.as_deref(),
        )
    });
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
        });
    }
    let profile = read_profile();
    let offering = find_offering(&profile);
    let Some(code) = offering.clone() else {
        return Ok(DriverCatalogResult {
            offering_code: None,
            packages: Vec::new(),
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

    let cats = catalog
        .get("responseData")
        .and_then(|d| d.get("catalogList"))
        .and_then(|l| l.as_array())
        .cloned()
        .unwrap_or_default();

    let installed_entries = read_installed_drivers();
    let installed_versions: Vec<Vec<u32>> = installed_entries
        .iter()
        .map(|e| e.version.clone())
        .collect();
    let recorded_packages = registry::read_hkcu_string(
        registry::H_SUPER_KEY,
        "Drivers.InstalledPackages",
    );
    let mut packages = Vec::new();
    for cat in cats {
        let cat_id = cat.get("knowTypeId").and_then(|v| v.as_str()).unwrap_or("");
        let cat_name = cat
            .get("knowTypeName")
            .and_then(|v| v.as_str())
            .unwrap_or("Driver");
        if cat_id.is_empty() || is_excluded_driver_entry(cat_name, "") {
            continue;
        }
        let Ok(policy) = support_get(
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
        ) else {
            continue;
        };

        if let Some(details) = policy
            .get("responseData")
            .and_then(|d| d.get("detailList"))
            .and_then(|l| l.as_array())
        {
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
                let release_date = item
                    .get("updateTime")
                    .and_then(|v| v.as_str())
                    .map(|s| s.split(' ').next().unwrap_or(s).to_string());
                let is_bios = cat_name.eq_ignore_ascii_case("BIOS")
                    || title.to_ascii_uppercase().starts_with("BIOS");
                let already_up_to_date = if is_bios {
                    !is_newer_version(&version, &profile.bios_version)
                } else {
                    is_already_installed_driver(&version, &installed_versions)
                        || is_date_firmware_covered(cat_name, &title, &version, &installed_entries)
                        || is_locally_recorded_package_installed(
                            cat_name,
                            &title,
                            &version,
                            recorded_packages.as_deref(),
                        )
                };
                if !version.is_empty()
                    && !url.is_empty()
                    && !is_excluded_driver_entry(cat_name, &title)
                    && !already_up_to_date
                {
                    packages.push(DriverPackage {
                        title,
                        category: cat_name.to_string(),
                        version,
                        release_date,
                        download_url: url,
                    });
                }
            }
        }
    }

    Ok(DriverCatalogResult {
        offering_code: Some(code),
        packages,
    })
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
        && ALLOWED_SUFFIXES.iter().any(|s| {
            host == s[1..] || host.ends_with(s)
        })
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
        let status = win_verify_trust(HWND::default(), &WINTRUST_ACTION_GENERIC_VERIFY_V2, &mut data);
        data.dw_state_action = WTD_STATEACTION_CLOSE;
        let _ = win_verify_trust(HWND::default(), &WINTRUST_ACTION_GENERIC_VERIFY_V2, &mut data);

        if status != 0 {
            return Err(format!("Authenticode signature verification failed (0x{:08X})", status as u32));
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
        } else if fname.contains("setup") || fname.contains("install") || fname.starts_with("dpinst")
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
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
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
                    return Err("Refused archive with path traversal outside destination.".to_string());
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
                    restore_drivers_from_dir(dir)
                        .map(|(count, reboot_required)| InstallOutcome::InstalledInf {
                            count,
                            reboot_required,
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
                win32::open_shell_target(&dir.to_string_lossy()).map(|_| InstallOutcome::OpenedFolder)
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
                        slot.status = DriverInstallStatus::ReadyToInstall {
                            title,
                            plan,
                        };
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
        if let DriverBackupStatus::Running { total: ref mut t, .. } = *guard {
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

    let status = child.wait().map_err(|e| format!("pnputil wait failed: {e}"))?;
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
        assert_eq!(extract_oem_inf("Driver package exported successfully."), None);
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

    #[test]
    fn compares_driver_and_bios_versions_accurately() {
        assert_eq!(parse_version_tuple("V3.04"), vec![3, 4]);
        assert_eq!(parse_version_tuple("31.0.101.5590"), vec![31, 0, 101, 5590]);
        assert!(is_newer_version("3.05", "3.04"));
        assert!(is_newer_version("31.0.101.5600", "31.0.101.5590"));
        assert!(!is_newer_version("3.04", "3.04"));
        assert!(!is_newer_version("3.03", "3.04"));

        let installed = vec![vec![31, 0, 101, 5590], vec![23, 40, 0, 4]];
        assert!(is_already_installed_driver("31.0.101.5590", &installed));
        assert!(!is_already_installed_driver("31.0.101.5600", &installed));
    }

    #[test]
    fn excludes_oem_pc_manager_bloatware_entries() {
        assert!(is_excluded_driver_entry("Software", "HONOR PC Manager"));
        assert!(is_excluded_driver_entry("OSD", "Honor OSD Service"));
        assert!(!is_excluded_driver_entry("BIOS", "BIOS Update 3.05"));
        assert!(!is_excluded_driver_entry("Graphics", "Intel Arc Graphics Driver"));
    }

    #[test]
    fn validates_trusted_driver_download_domains_only() {
        assert!(is_trusted_driver_url("https://update.platform.hihonorcloud.com/pkg/bios.exe"));
        assert!(is_trusted_driver_url("https://consumer-tkbdownload.huawei.com/driver.zip"));
        assert!(is_trusted_driver_url("https://update.dbankcdn.com/download/chipset.exe"));
        assert!(!is_trusted_driver_url("http://update.platform.hihonorcloud.com/pkg/bios.exe"));
        assert!(!is_trusted_driver_url("https://evil-hihonor.com/malware.exe"));
        assert!(!is_trusted_driver_url("file:///C:/Windows/System32/cmd.exe"));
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
        assert!(!matches_driver_token("MICROSOFT INPUT CONFIGURATION DEVICE", "NPU"));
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
        assert!(!is_bios_package("FingerPrint_20250522_Firmware", "Firmware"));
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
            exe.as_ref().and_then(|p| p.file_name()).and_then(|n| n.to_str()),
            Some("FingerPrint_20250523.exe")
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn matches_fingerprint_yyyymmdd_date_against_newer_biometric_driver_date() {
        let newer_bio = vec![InstalledDriverEntry {
            version: vec![1, 10, 52, 0],
            date_yyyymmdd: parse_windows_driver_date("1-13-2026"),
            class_guid: "{53d29ef7-377c-4d14-864b-eb3a85769359}".into(),
            desc_lower: "egistec touch fingerprint sensor".into(),
        }];
        assert!(is_date_firmware_covered(
            "Отпечаток пальца",
            "FingerPrint 20250522_Firmware",
            "20250522",
            &newer_bio
        ));

        let older_bio = vec![InstalledDriverEntry {
            version: vec![1, 9, 0, 0],
            date_yyyymmdd: parse_windows_driver_date("4-1-2025"),
            class_guid: "{53d29ef7-377c-4d14-864b-eb3a85769359}".into(),
            desc_lower: "egistec touch fingerprint sensor".into(),
        }];
        assert!(!is_date_firmware_covered(
            "Fingerprint",
            "FingerPrint 20250522_Firmware",
            "20250522",
            &older_bio
        ));

        // Unrelated newer class (e.g. Display/Chipset) must never suppress biometric firmware.
        let newer_gpu_only = vec![InstalledDriverEntry {
            version: vec![32, 0, 15, 9174],
            date_yyyymmdd: parse_windows_driver_date("4-27-2026"),
            class_guid: "{4d36e968-e325-11ce-bfc1-08002be10318}".into(),
            desc_lower: "nvidia geforce rtx 5070 laptop gpu".into(),
        }];
        assert!(!is_date_firmware_covered(
            "Отпечаток пальца",
            "FingerPrint 20250522_Firmware",
            "20250522",
            &newer_gpu_only
        ));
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
}

//! Windows Registry settings persistence in `HKCU\Software\HSuper`
//! plus `HKLM` hardware/system queries and driver switches.

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};

const APP_KEY: &str = r"Software\HSuper";
pub const H_SUPER_KEY: &str = APP_KEY;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_key(root: HKEY, subkey: &str, write: bool) -> Result<HKEY, String> {
    open_key_raw(root, subkey, write)
        .map_err(|e| format!("Registry open failed for {subkey}: {e:?}"))
}

fn open_key_raw(
    root: HKEY,
    subkey: &str,
    write: bool,
) -> Result<HKEY, windows::Win32::Foundation::WIN32_ERROR> {
    let wide = to_wide(subkey);
    let mut hkey = HKEY::default();
    let res = unsafe {
        if write {
            RegCreateKeyExW(
                root,
                PCWSTR(wide.as_ptr()),
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
        } else {
            RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), 0, KEY_READ, &mut hkey)
        }
    };
    if res.is_err() {
        return Err(res);
    }
    Ok(hkey)
}

pub fn get_hkcu_string(name: &str) -> Option<String> {
    get_string(HKEY_CURRENT_USER, APP_KEY, name)
}

pub fn set_hkcu_string(name: &str, value: Option<&str>) {
    let _ = set_string(HKEY_CURRENT_USER, APP_KEY, name, value);
}

pub fn get_hkcu_dword(name: &str) -> Option<u32> {
    get_dword(HKEY_CURRENT_USER, APP_KEY, name)
}

pub fn set_hkcu_dword(name: &str, value: Option<u32>) {
    let _ = set_dword(HKEY_CURRENT_USER, APP_KEY, name, value);
}

pub fn get_hkcu_bool(name: &str) -> Option<bool> {
    get_hkcu_dword(name).map(|v| v != 0)
}

pub fn set_hkcu_bool(name: &str, value: Option<bool>) {
    set_hkcu_dword(name, value.map(|b| if b { 1 } else { 0 }));
}

pub fn get_hklm_string(subkey: &str, name: &str) -> Option<String> {
    get_string(HKEY_LOCAL_MACHINE, subkey, name)
}

pub fn get_hklm_dword(subkey: &str, name: &str) -> Option<u32> {
    get_dword(HKEY_LOCAL_MACHINE, subkey, name)
}

pub fn hklm_key_exists(subkey: &str) -> bool {
    if let Ok(k) = open_key(HKEY_LOCAL_MACHINE, subkey, false) {
        unsafe {
            let _ = RegCloseKey(k);
        }
        true
    } else {
        false
    }
}

pub fn set_hklm_dword(subkey: &str, name: &str, value: u32) -> Result<(), String> {
    set_dword(HKEY_LOCAL_MACHINE, subkey, name, Some(value))
}

pub fn read_hkcu_string(subkey: &str, name: &str) -> Option<String> {
    get_string(HKEY_CURRENT_USER, subkey, name)
}

pub fn write_hkcu_string(subkey: &str, name: &str, value: Option<&str>) -> Result<(), String> {
    set_string(HKEY_CURRENT_USER, subkey, name, value)
}

pub fn read_hkcu_dword(subkey: &str, name: &str) -> Option<u32> {
    get_dword(HKEY_CURRENT_USER, subkey, name)
}

pub fn write_hkcu_dword(subkey: &str, name: &str, value: Option<u32>) -> Result<(), String> {
    set_dword(HKEY_CURRENT_USER, subkey, name, value)
}

pub fn read_hkcu_flag(subkey: &str, name: &str) -> Option<bool> {
    get_dword(HKEY_CURRENT_USER, subkey, name).map(|v| v != 0)
}

pub fn write_hkcu_flag(subkey: &str, name: &str, value: Option<bool>) -> Result<(), String> {
    set_dword(
        HKEY_CURRENT_USER,
        subkey,
        name,
        value.map(|b| if b { 1 } else { 0 }),
    )
}

pub fn delete_hkcu_tree(subkey: &str) {
    let _ = try_delete_hkcu_tree(subkey);
}

pub fn try_delete_hkcu_tree(subkey: &str) -> Result<(), String> {
    let wide = to_wide(subkey);
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr())) };
    if status.is_ok() || status == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("Cannot delete {subkey}: {status:?}"))
    }
}

pub fn has_hklm_key(subkey: &str) -> bool {
    hklm_key_exists(subkey)
}

pub fn read_hklm_string(subkey: &str, name: &str) -> Option<String> {
    get_hklm_string(subkey, name)
}

pub fn read_hklm_dword(subkey: &str, name: &str) -> Option<u32> {
    get_hklm_dword(subkey, name)
}

pub fn write_hklm_dword(subkey: &str, name: &str, value: u32) -> Result<(), String> {
    set_hklm_dword(subkey, name, value)
}

pub fn list_hklm_subkeys(subkey: &str) -> Vec<String> {
    enum_hklm_subkeys(subkey)
}

pub fn read_hklm_qword_or_bytes(subkey: &str, name: &str) -> Option<u64> {
    get_hklm_qword_or_binary(subkey, name)
}

pub fn export_hkcu_json() -> Result<String, String> {
    export_hkcu_json_for(APP_KEY)
}

pub fn export_hkcu_json_for(subkey: &str) -> Result<String, String> {
    use windows::Win32::System::Registry::RegEnumValueW;
    let hkey = open_key(HKEY_CURRENT_USER, subkey, true)?;
    let mut map = serde_json::Map::new();
    let mut index = 0u32;
    let mut cap = 4096usize;
    loop {
        let mut name_buf = [0u16; 256];
        let mut name_len = name_buf.len() as u32;
        let mut ty = 0u32;
        let mut data = vec![0u8; cap];
        let mut data_len = data.len() as u32;
        let res = unsafe {
            RegEnumValueW(
                hkey,
                index,
                PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                Some(&mut ty),
                Some(data.as_mut_ptr()),
                Some(&mut data_len),
            )
        };
        if res == windows::Win32::Foundation::ERROR_MORE_DATA {
            let needed = (data_len as usize).max(cap.saturating_mul(2));
            if needed <= 1024 * 1024 {
                cap = needed;
                continue;
            }
            index += 1;
            continue;
        }
        if res.is_err() {
            break;
        }
        cap = 4096;
        let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let reg_ty = REG_VALUE_TYPE(ty);
        if reg_ty == REG_SZ && data_len >= 2 {
            let u16_slice = unsafe {
                std::slice::from_raw_parts(data.as_ptr() as *const u16, (data_len as usize) / 2)
            };
            let end = u16_slice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(u16_slice.len());
            map.insert(
                name,
                serde_json::Value::String(String::from_utf16_lossy(&u16_slice[..end])),
            );
        } else if reg_ty == REG_DWORD && data_len == 4 {
            let val = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
            map.insert(name, serde_json::Value::Number(val.into()));
        }
        index += 1;
    }
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(map))
        .map_err(|e| format!("JSON serialize failed: {e}"))
}

pub fn import_hkcu_json(json: &str) -> Result<(), String> {
    let val: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid settings JSON: {e}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| "Settings JSON must be an object".to_string())?;
    for (k, v) in obj {
        if let Some(s) = v.as_str() {
            set_string(HKEY_CURRENT_USER, APP_KEY, k, Some(s))?;
        } else if let Some(n) = v.as_u64() {
            if let Ok(dw) = u32::try_from(n) {
                set_dword(HKEY_CURRENT_USER, APP_KEY, k, Some(dw))?;
            }
        } else if let Some(b) = v.as_bool() {
            set_dword(HKEY_CURRENT_USER, APP_KEY, k, Some(if b { 1 } else { 0 }))?;
        }
    }
    Ok(())
}

// Recovery data must distinguish a missing value from an unreadable one.
fn open_for_query(root: HKEY, subkey: &str) -> Result<Option<HKEY>, String> {
    match open_key_raw(root, subkey, false) {
        Ok(key) => Ok(Some(key)),
        Err(windows::Win32::Foundation::ERROR_FILE_NOT_FOUND) => Ok(None),
        Err(e) => Err(format!("Cannot open {subkey}: {e:?}")),
    }
}

pub fn get_string(root: HKEY, subkey: &str, name: &str) -> Option<String> {
    query_string(root, subkey, name).ok().flatten()
}

pub fn try_read_hkcu_string(subkey: &str, name: &str) -> Result<Option<String>, String> {
    query_string(HKEY_CURRENT_USER, subkey, name)
}

pub(crate) fn query_string(root: HKEY, subkey: &str, name: &str) -> Result<Option<String>, String> {
    let Some(hkey) = open_for_query(root, subkey)? else {
        return Ok(None);
    };
    let wname = to_wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    let ok = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut ty),
            None,
            Some(&mut size),
        )
    };
    if ok.is_err() || size < 2 || !size.is_multiple_of(2) || ty != REG_SZ {
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if ok == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        return Err(format!("Cannot read REG_SZ {name}: {ok:?}"));
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let ok2 = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if ok2.is_err() || ty != REG_SZ || size < 2 || !size.is_multiple_of(2) {
        return Err(format!("Cannot read REG_SZ {name}: {ok2:?}"));
    }
    buf.truncate(size as usize / 2);
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16(&buf[..end])
        .map(Some)
        .map_err(|e| format!("Invalid UTF-16 in {name}: {e}"))
}

pub fn set_string(root: HKEY, subkey: &str, name: &str, value: Option<&str>) -> Result<(), String> {
    let hkey = open_key(root, subkey, true)?;
    let wname = to_wide(name);
    let res = unsafe {
        match value {
            Some(v) => {
                let wval = to_wide(v);
                let bytes = std::slice::from_raw_parts(wval.as_ptr() as *const u8, wval.len() * 2);
                RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), 0, REG_SZ, Some(bytes))
            }
            None => RegDeleteValueW(hkey, PCWSTR(wname.as_ptr())),
        }
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if res.is_err() && (value.is_some() || res != windows::Win32::Foundation::ERROR_FILE_NOT_FOUND)
    {
        return Err(format!("Failed to write registry string {name}: {res:?}"));
    }
    Ok(())
}

pub fn get_dword(root: HKEY, subkey: &str, name: &str) -> Option<u32> {
    query_dword(root, subkey, name).ok().flatten()
}

pub fn try_read_hkcu_dword(subkey: &str, name: &str) -> Result<Option<u32>, String> {
    query_dword(HKEY_CURRENT_USER, subkey, name)
}

fn query_dword(root: HKEY, subkey: &str, name: &str) -> Result<Option<u32>, String> {
    let Some(hkey) = open_for_query(root, subkey)? else {
        return Ok(None);
    };
    let wname = to_wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut val = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut ty),
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if ok.is_ok() && ty == REG_DWORD && size == 4 {
        Ok(Some(val))
    } else if ok == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
        Ok(None)
    } else {
        Err(format!("Cannot read REG_DWORD {name}: {ok:?}"))
    }
}

pub fn set_dword(root: HKEY, subkey: &str, name: &str, value: Option<u32>) -> Result<(), String> {
    let hkey = open_key(root, subkey, true)?;
    let wname = to_wide(name);
    let res = unsafe {
        match value {
            Some(v) => {
                let bytes = v.to_le_bytes();
                RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), 0, REG_DWORD, Some(&bytes))
            }
            None => RegDeleteValueW(hkey, PCWSTR(wname.as_ptr())),
        }
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if res.is_err() && (value.is_some() || res != windows::Win32::Foundation::ERROR_FILE_NOT_FOUND)
    {
        return Err(format!("Failed to write registry DWORD {name}: {res:?}"));
    }
    Ok(())
}

/// Enumerates subkeys under an HKLM registry key (used for Display adapter inventory).
pub fn enum_hklm_subkeys(subkey: &str) -> Vec<String> {
    use windows::Win32::System::Registry::RegEnumKeyExW;
    let Ok(hkey) = open_key(HKEY_LOCAL_MACHINE, subkey, false) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let res = unsafe {
            RegEnumKeyExW(
                hkey,
                index,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
                None,
                PWSTR::null(),
                None,
                None,
            )
        };
        if res.is_err() {
            break;
        }
        names.push(String::from_utf16_lossy(&buf[..len as usize]));
        index += 1;
    }
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    names
}

pub fn get_hklm_qword_or_binary(subkey: &str, name: &str) -> Option<u64> {
    use windows::Win32::System::Registry::{REG_BINARY, REG_QWORD};
    let hkey = open_key(HKEY_LOCAL_MACHINE, subkey, false).ok()?;
    let wname = to_wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut buf = [0u8; 8];
    let mut size = buf.len() as u32;
    let ok = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if ok.is_err() {
        return None;
    }
    if (ty == REG_QWORD || ty == REG_BINARY) && size == 8 {
        Some(u64::from_le_bytes(buf))
    } else if ty == REG_DWORD && size == 4 {
        Some(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as u64)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestKeyGuard(String);

    impl Drop for TestKeyGuard {
        fn drop(&mut self) {
            delete_hkcu_tree(&self.0);
        }
    }

    fn unique_test_subkey(tag: &str) -> TestKeyGuard {
        let subkey = format!(
            r"{APP_KEY}\__UnitTest_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        delete_hkcu_tree(&subkey);
        TestKeyGuard(subkey)
    }

    #[test]
    fn roundtrips_hkcu_string_dword_flag_and_delete() {
        let guard = unique_test_subkey("rt");
        let key = &guard.0;
        assert_eq!(try_read_hkcu_string(key, "Missing").unwrap(), None);

        write_hkcu_string(key, "StrVal", Some("Привет · 你好")).unwrap();
        assert_eq!(
            read_hkcu_string(key, "StrVal").as_deref(),
            Some("Привет · 你好")
        );

        write_hkcu_string(key, "StrVal", None).unwrap();
        assert_eq!(read_hkcu_string(key, "StrVal"), None);

        write_hkcu_dword(key, "NumVal", Some(165)).unwrap();
        assert!(try_read_hkcu_string(key, "NumVal").is_err());
        assert_eq!(try_read_hkcu_dword(key, "NumVal").unwrap(), Some(165));
        assert_eq!(read_hkcu_dword(key, "NumVal"), Some(165));

        write_hkcu_flag(key, "FlagVal", Some(true)).unwrap();
        assert_eq!(read_hkcu_flag(key, "FlagVal"), Some(true));
        write_hkcu_flag(key, "FlagVal", Some(false)).unwrap();
        assert_eq!(read_hkcu_flag(key, "FlagVal"), Some(false));
    }

    #[test]
    fn exports_hkcu_json_with_strings_larger_than_4096_bytes() {
        let guard = unique_test_subkey("bigjson");
        let key = &guard.0;
        let large = "AБ中".repeat(3000); // 9000 chars (~18 KB UTF-16LE, forces ERROR_MORE_DATA)
        write_hkcu_string(key, "LargeRules", Some(&large)).unwrap();
        write_hkcu_dword(key, "Interval", Some(5)).unwrap();

        let json = export_hkcu_json_for(key).expect("export json");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(parsed["LargeRules"].as_str(), Some(large.as_str()));
        assert_eq!(parsed["Interval"].as_u64(), Some(5));
    }
}

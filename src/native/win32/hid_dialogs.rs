use super::to_wide;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_Status, CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    CM_Locate_DevNodeW, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_LOCATE_DEVNODE_NORMAL,
    CR_BUFFER_SMALL, CR_SUCCESS,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData,
    HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS,
};
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
// ---- Device interfaces & HID ----

pub fn device_interface_paths(class_guid: &GUID) -> Vec<String> {
    for _ in 0..3 {
        let mut len: u32 = 0;
        let cr = unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut len,
                class_guid,
                PCWSTR::null(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if cr != CR_SUCCESS || len == 0 {
            break;
        }
        let mut buf = vec![0u16; len as usize];
        let cr = unsafe {
            CM_Get_Device_Interface_ListW(
                class_guid,
                PCWSTR::null(),
                &mut buf,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if cr == CR_SUCCESS {
            return split_multi_wide(&buf);
        }
        if cr != CR_BUFFER_SMALL {
            break;
        }
    }
    Vec::new()
}

pub(crate) fn split_multi_wide(buf: &[u16]) -> Vec<String> {
    let mut items = Vec::new();
    let mut i = 0;
    while i < buf.len() && buf[i] != 0 {
        let start = i;
        while i < buf.len() && buf[i] != 0 {
            i += 1;
        }
        items.push(String::from_utf16_lossy(&buf[start..i]));
        i += 1;
    }
    items
}

#[derive(Clone, Debug)]
pub struct HidDeviceInfo {
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub input_report_len: u16,
    pub output_report_len: u16,
}

pub fn list_present_hid() -> Vec<HidDeviceInfo> {
    let hid_guid = unsafe { HidD_GetHidGuid() };
    let mut out = Vec::new();
    for path in device_interface_paths(&hid_guid) {
        let wpath = to_wide(&path);
        let Ok(handle) = (unsafe {
            CreateFileW(
                PCWSTR(wpath.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }) else {
            continue;
        };
        if handle == INVALID_HANDLE_VALUE {
            continue;
        }
        let mut attrs = HIDD_ATTRIBUTES {
            Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
            ..Default::default()
        };
        let ok = unsafe { HidD_GetAttributes(handle, &mut attrs).as_bool() };
        let mut caps = HIDP_CAPS::default();
        let mut has_caps = false;
        if ok {
            let mut preparsed = Default::default();
            if unsafe { HidD_GetPreparsedData(handle, &mut preparsed).as_bool() } {
                if unsafe { HidP_GetCaps(preparsed, &mut caps) } == HIDP_STATUS_SUCCESS {
                    has_caps = true;
                }
                unsafe {
                    let _ = HidD_FreePreparsedData(preparsed);
                }
            }
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
        if ok && has_caps {
            out.push(HidDeviceInfo {
                path,
                vendor_id: attrs.VendorID,
                product_id: attrs.ProductID,
                usage_page: caps.UsagePage,
                usage: caps.Usage,
                input_report_len: caps.InputReportByteLength,
                output_report_len: caps.OutputReportByteLength,
            });
        }
    }
    out
}

pub fn write_hid_output_report(path: &str, report: &[u8]) -> Result<(), String> {
    let wpath = to_wide(path);
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wpath.as_ptr()),
            0x40000000, // GENERIC_WRITE
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(|e| format!("Failed to open HID device: {e}"))?;
    if handle == INVALID_HANDLE_VALUE {
        return Err("Failed to open HID device".into());
    }
    let mut written = 0u32;
    let res = unsafe { WriteFile(handle, Some(report), Some(&mut written), None) };
    unsafe {
        let _ = CloseHandle(handle);
    }
    res.map_err(|e| format!("HID write failed: {e}"))?;
    if written as usize != report.len() {
        return Err(format!("Short HID write: {written} / {}", report.len()));
    }
    Ok(())
}

pub fn devnode_problem_of(instance_id: &str) -> Option<u32> {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{CM_DEVNODE_STATUS_FLAGS, CM_PROB};
    let wid = to_wide(instance_id);
    let mut devinst = 0u32;
    if unsafe { CM_Locate_DevNodeW(&mut devinst, PCWSTR(wid.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) }
        != CR_SUCCESS
    {
        return None;
    }
    let mut status = CM_DEVNODE_STATUS_FLAGS(0);
    let mut problem = CM_PROB(0);
    if unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, devinst, 0) } != CR_SUCCESS {
        return None;
    }
    Some(problem.0)
}

pub type HidDevice = HidDeviceInfo;

pub fn list_hid_devices() -> Vec<HidDevice> {
    list_present_hid()
}

pub fn write_hid_report(path: &str, report: &[u8]) -> Result<(), String> {
    write_hid_output_report(path, report)
}

pub fn pick_folder(title: &str) -> Option<String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let should_uninit = hr.is_ok();

    let result = (|| -> Option<String> {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()? };
        let title_w = to_wide(title);
        unsafe {
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            if let Ok(opts) = dialog.GetOptions() {
                let _ = dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
            }
            dialog.Show(None).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            path
        }
    })();

    if should_uninit {
        unsafe { CoUninitialize() };
    }
    result
}

/// Opens a native Windows file picker dialog to select an executable/shortcut for F10-F12.
pub fn pick_program_file(title: &str) -> Option<String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};

    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let should_uninit = hr.is_ok();

    let result = (|| -> Option<String> {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()? };
        let title_w = to_wide(title);
        unsafe {
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            let name1 = to_wide("Programs (*.exe;*.lnk;*.bat;*.cmd)");
            let spec1 = to_wide("*.exe;*.lnk;*.bat;*.cmd");
            let name2 = to_wide("All files (*.*)");
            let spec2 = to_wide("*.*");
            let filters = [
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name1.as_ptr()),
                    pszSpec: PCWSTR(spec1.as_ptr()),
                },
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name2.as_ptr()),
                    pszSpec: PCWSTR(spec2.as_ptr()),
                },
            ];
            let _ = dialog.SetFileTypes(&filters);
            dialog.Show(None).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            path
        }
    })();

    if should_uninit {
        unsafe { CoUninitialize() };
    }
    result
}

/// Opens a native Windows Save dialog for exporting H-Super settings.
pub fn pick_save_settings_file(title: &str, default_name: &str) -> Option<String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileSaveDialog, IFileSaveDialog, SIGDN_FILESYSPATH};

    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let should_uninit = hr.is_ok();
    let result = (|| -> Option<String> {
        let dialog: IFileSaveDialog =
            unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()? };
        let title_w = to_wide(title);
        let def_w = to_wide(default_name);
        let ext_w = to_wide("txt");
        let name1 = to_wide("H-Super settings (*.txt)");
        let spec1 = to_wide("*.txt");
        let name2 = to_wide("All files (*.*)");
        let spec2 = to_wide("*.*");
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(name1.as_ptr()),
                pszSpec: PCWSTR(spec1.as_ptr()),
            },
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(name2.as_ptr()),
                pszSpec: PCWSTR(spec2.as_ptr()),
            },
        ];
        unsafe {
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            let _ = dialog.SetFileName(PCWSTR(def_w.as_ptr()));
            let _ = dialog.SetDefaultExtension(PCWSTR(ext_w.as_ptr()));
            let _ = dialog.SetFileTypes(&filters);
            dialog.Show(None).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            path
        }
    })();
    if should_uninit {
        unsafe { CoUninitialize() };
    }
    result
}

/// Opens a native Windows Open dialog for importing H-Super settings.
pub fn pick_open_settings_file(title: &str) -> Option<String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};

    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let should_uninit = hr.is_ok();
    let result = (|| -> Option<String> {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()? };
        let title_w = to_wide(title);
        let name1 = to_wide("H-Super settings (*.txt)");
        let spec1 = to_wide("*.txt");
        let name2 = to_wide("All files (*.*)");
        let spec2 = to_wide("*.*");
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(name1.as_ptr()),
                pszSpec: PCWSTR(spec1.as_ptr()),
            },
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(name2.as_ptr()),
                pszSpec: PCWSTR(spec2.as_ptr()),
            },
        ];
        unsafe {
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            let _ = dialog.SetFileTypes(&filters);
            dialog.Show(None).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            path
        }
    })();
    if should_uninit {
        unsafe { CoUninitialize() };
    }
    result
}

/// Opens a file dialog to choose an `.icc` or `.icm` display color profile.
pub fn pick_icc_file(title: &str) -> Option<String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};

    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let should_uninit = hr.is_ok();
    let result = (|| -> Option<String> {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()? };
        let title_w = to_wide(title);
        let name1 = to_wide("Color profiles (*.icc; *.icm)");
        let spec1 = to_wide("*.icc;*.icm");
        let filters = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(name1.as_ptr()),
            pszSpec: PCWSTR(spec1.as_ptr()),
        }];
        unsafe {
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            let _ = dialog.SetFileTypes(&filters);
            dialog.Show(None).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            path
        }
    })();
    if should_uninit {
        unsafe { CoUninitialize() };
    }
    result
}

use windows::core::{w, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;

fn is_screen(ids: &[u16]) -> bool {
    ids.split(|&c| c == 0)
        .any(|s| String::from_utf16_lossy(s).eq_ignore_ascii_case("HID_DEVICE_UP:000D_U:0004"))
}

fn screen() -> Option<u32> {
    const FILTER: u32 = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut len = 0;
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut len, w!("HID"), FILTER) != CR_SUCCESS {
            return None;
        }
        let mut list = vec![0; len as usize];
        if CM_Get_Device_ID_ListW(w!("HID"), &mut list, FILTER) != CR_SUCCESS {
            return None;
        }
        let mut screen = None;
        for id in list.split(|&c| c == 0).take_while(|s| !s.is_empty()) {
            let mut node = 0;
            if CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
                != CR_SUCCESS
            {
                continue;
            }
            let mut ids = [0u16; 1024];
            let mut bytes = std::mem::size_of_val(&ids) as u32;
            if CM_Get_DevNode_Registry_PropertyW(
                node,
                CM_DRP_HARDWAREID,
                None,
                Some(ids.as_mut_ptr().cast()),
                &mut bytes,
                0,
            ) != CR_SUCCESS
                || !is_screen(&ids[..bytes as usize / 2])
            {
                continue;
            }
            if screen.replace(node).is_some() {
                return None;
            }
        }
        screen
    }
}

pub fn enabled() -> Option<bool> {
    let mut status = CM_DEVNODE_STATUS_FLAGS(0);
    let mut problem = CM_PROB(0);
    if unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, screen()?, 0) } != CR_SUCCESS {
        return None;
    }
    if status.contains(DN_HAS_PROBLEM) {
        (problem == CM_PROB_DISABLED).then_some(false)
    } else {
        status.contains(DN_STARTED).then_some(true)
    }
}

pub fn set_disabled(disabled: bool) -> Result<(), String> {
    let node = screen().ok_or("Touchscreen device not found.")?;
    let rc = unsafe {
        if disabled {
            CM_Disable_DevNode(node, CM_DISABLE_PERSIST)
        } else {
            CM_Enable_DevNode(node, 0)
        }
    };
    if rc != CR_SUCCESS {
        return Err(format!("Touchscreen: configuration manager error {}", rc.0));
    }
    Ok(())
}

#[test]
#[ignore = "reads present touchscreen status without changing it"]
fn read_local_screen() {
    let enabled = enabled().expect("Expected one touchscreen");
    println!("Touchscreen enabled: {enabled}");
}

#[test]
fn identifies_touchscreen_not_touchpad_or_pen() {
    let ids = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    assert!(is_screen(&ids(
        "HID\\FTSC1000&Col01\0HID_DEVICE_UP:000D_U:0004\0\0"
    )));
    assert!(!is_screen(&ids(
        "HID_DEVICE_UP:000D_U:0005\0HID_DEVICE_UP:000D_U:0002\0"
    )));
}

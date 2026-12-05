use crate::features::clipboard::{self, ClipboardEntry};
use crate::i18n::{t, tf};
use crate::state::read_appearance;
use crate::ui::d2d::{monitor_dpi_scale, Canvas, D2dContext};
use crate::ui::osd_window::{self, work_area_rect, PopupIcon};
use crate::ui::theme::{palette, Rgba};
use std::cell::RefCell;
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U;
use windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget;
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, UpdateWindow, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, GetWindowRect, KillTimer, LoadCursorW,
    RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, HWND_TOPMOST,
    IDC_ARROW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, WM_ACTIVATE,
    WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const LOGICAL_WIDTH: f32 = 340.0;
const LOGICAL_MARGIN: f32 = 10.0;
const HEADER_HEIGHT: f32 = 60.0;
const TEXT_ROW_HEIGHT: f32 = 60.0;
const IMAGE_ROW_HEIGHT: f32 = 176.0;
const SLIDE_DURATION_MS: f64 = 180.0;
const TIMER_SLIDE: usize = 1;
const TIMER_OUTSIDE: usize = 2;

struct SidebarState {
    hwnd: HWND,
    visible: bool,
    sliding_in: bool,
    sliding_out: bool,
    slide_start: Instant,
    target_x: i32,
    hidden_x: i32,
    top_y: i32,
    panel_w: i32,
    panel_h: i32,
    scale: f32,
    scroll_y: f32,
    hover_row: Option<usize>,
    hover_clear: bool,
    prev_mouse_down: bool,
    items: Vec<ClipboardEntry>,
    d2d: Option<D2dContext>,
    rt: Option<ID2D1HwndRenderTarget>,
}

thread_local! {
    static SIDEBAR: RefCell<Option<SidebarState>> = const { RefCell::new(None) };
    static REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

pub fn toggle() {
    let is_vis = SIDEBAR.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|s| s.visible && !s.sliding_out)
    });
    if is_vis {
        slide_out();
    } else {
        show();
    }
}

fn apply_dwm_style(hwnd: HWND, allow_backdrop: bool) {
    let (_, backdrop, dark) = read_appearance();
    let use_backdrop = allow_backdrop && backdrop != "none";
    let backdrop_val: i32 = if !use_backdrop {
        1 // DWMSBT_NONE
    } else if backdrop == "mica" {
        2 // DWMSBT_MAINWINDOW
    } else {
        3 // DWMSBT_TRANSIENTWINDOW (Acrylic)
    };
    let dark_val: i32 = if dark { 1 } else { 0 };
    let disable_trans: i32 = 1;
    let pref = DWMWCP_ROUND;
    let margins = if use_backdrop {
        MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        }
    } else {
        MARGINS::default()
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop_val as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &disable_trans as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const _,
            std::mem::size_of_val(&pref) as u32,
        );
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

pub fn refresh_if_open() {
    SIDEBAR.with(|c| {
        if let Some(st) = c.borrow_mut().as_mut() {
            if st.visible {
                st.items = clipboard::snapshot();
                apply_dwm_style(st.hwnd, !st.sliding_in && !st.sliding_out);
                unsafe {
                    let _ = InvalidateRect(st.hwnd, None, false);
                }
            }
        }
    });
}

pub fn show() {
    let hwnd = ensure_window();
    if hwnd.0.is_null() {
        return;
    }

    let (wx, wy, ww, wh) = work_area_rect();
    let scale = monitor_dpi_scale(wx + ww / 2, wy + wh / 2);
    let margin = (LOGICAL_MARGIN * scale).round() as i32;
    let panel_w = (LOGICAL_WIDTH * scale).round() as i32;
    let panel_h = (wh - 2 * margin).max((240.0 * scale).round() as i32);
    let top_y = wy + margin;
    let target_x = wx + ww - panel_w - margin;
    let hidden_x = wx + ww;

    // Keep DWM backdrop disabled while sliding so Windows never draws a lagging gray trail;
    // the configured Acrylic/Mica backdrop is enabled right after the slide completes.
    apply_dwm_style(hwnd, false);

    SIDEBAR.with(|c| {
        if let Some(st) = c.borrow_mut().as_mut() {
            if st.panel_w != panel_w || st.panel_h != panel_h || (st.scale - scale).abs() > 0.01 {
                st.rt = None;
            }
            st.items = clipboard::snapshot();
            st.scale = scale;
            st.target_x = target_x;
            st.hidden_x = hidden_x;
            st.top_y = top_y;
            st.panel_w = panel_w;
            st.panel_h = panel_h;
            st.scroll_y = 0.0;
            st.hover_row = None;
            st.hover_clear = false;
            st.prev_mouse_down = true;
            st.visible = true;
            st.sliding_in = true;
            st.sliding_out = false;
            if st.d2d.is_none() {
                st.d2d = D2dContext::new().ok();
            }
        }
    });

    // Place off-screen at right edge and paint ONCE BEFORE starting slide timer
    // so D2D init time never eats into the 180ms slide-in animation!
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            hidden_x,
            top_y,
            panel_w,
            panel_h,
            SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(hwnd, None, false);
        let _ = UpdateWindow(hwnd);
        let _ = SetForegroundWindow(hwnd);
    }

    SIDEBAR.with(|c| {
        if let Some(st) = c.borrow_mut().as_mut() {
            st.slide_start = Instant::now();
        }
    });

    unsafe {
        let _ = SetTimer(hwnd, TIMER_SLIDE, 10, None);
        let _ = SetTimer(hwnd, TIMER_OUTSIDE, 50, None);
    }
}

pub fn reposition_if_open() {
    let (wx, wy, ww, wh) = work_area_rect();
    let scale = monitor_dpi_scale(wx + ww / 2, wy + wh / 2);
    let margin = (LOGICAL_MARGIN * scale).round() as i32;
    let panel_w = (LOGICAL_WIDTH * scale).round() as i32;
    let panel_h = (wh - 2 * margin).max((240.0 * scale).round() as i32);
    let top_y = wy + margin;
    let target_x = wx + ww - panel_w - margin;
    let hidden_x = wx + ww;

    let mut hwnd_to_move = None;
    SIDEBAR.with(|c| {
        if let Some(st) = c.borrow_mut().as_mut() {
            if st.panel_w != panel_w || st.panel_h != panel_h || (st.scale - scale).abs() > 0.01 {
                st.rt = None;
            }
            st.scale = scale;
            st.target_x = target_x;
            st.hidden_x = hidden_x;
            st.top_y = top_y;
            st.panel_w = panel_w;
            st.panel_h = panel_h;
            if st.visible && !st.sliding_out {
                hwnd_to_move = Some(st.hwnd);
            }
        }
    });
    if let Some(hwnd) = hwnd_to_move {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                target_x,
                top_y,
                panel_w,
                panel_h,
                windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

pub fn slide_out() {
    let hwnd = SIDEBAR.with(|c| {
        let mut guard = c.borrow_mut();
        let st = guard.as_mut()?;
        if !st.visible || st.sliding_out {
            return None;
        }
        st.sliding_in = false;
        st.sliding_out = true;
        st.slide_start = Instant::now();
        Some(st.hwnd)
    });
    if let Some(h) = hwnd {
        apply_dwm_style(h, false);
        unsafe {
            let _ = InvalidateRect(h, None, false);
            let _ = SetTimer(h, TIMER_SLIDE, 10, None);
        }
    }
}

fn ensure_window() -> HWND {
    let existing = SIDEBAR.with(|c| c.borrow().as_ref().map(|s| s.hwnd));
    if let Some(h) = existing {
        if !h.0.is_null() {
            return h;
        }
    }

    let cls = w!("HSuperClipboardSidebar");
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    REGISTERED.with(|r| {
        if !*r.borrow() {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
                lpszClassName: cls,
                ..Default::default()
            };
            unsafe {
                RegisterClassW(&wc);
            }
            *r.borrow_mut() = true;
        }
    });

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls,
            w!("HSuperClipboard"),
            WS_POPUP,
            0,
            0,
            340,
            600,
            None,
            None,
            hinst,
            None,
        )
    }
    .unwrap_or_default();

    SIDEBAR.with(|c| {
        *c.borrow_mut() = Some(SidebarState {
            hwnd,
            visible: false,
            sliding_in: false,
            sliding_out: false,
            slide_start: Instant::now(),
            target_x: 0,
            hidden_x: 0,
            top_y: 0,
            panel_w: 340,
            panel_h: 600,
            scale: 1.0,
            scroll_y: 0.0,
            hover_row: None,
            hover_clear: false,
            prev_mouse_down: true,
            items: Vec::new(),
            d2d: None,
            rt: None,
        });
    });
    hwnd
}

fn clear_button_rect(w_dip: f32) -> (f32, f32, f32, f32) {
    (w_dip - 16.0 - 88.0, 14.0, 88.0, 32.0)
}

fn hit_test_clear(x_dip: f32, y_dip: f32, w_dip: f32) -> bool {
    let (bx, by, bw, bh) = clear_button_rect(w_dip);
    x_dip >= bx && x_dip <= bx + bw && y_dip >= by && y_dip <= by + bh
}

fn entry_height(entry: &ClipboardEntry) -> f32 {
    if entry.image.is_some() {
        IMAGE_ROW_HEIGHT
    } else {
        TEXT_ROW_HEIGHT
    }
}

fn total_list_height(items: &[ClipboardEntry]) -> f32 {
    items.iter().map(entry_height).sum()
}

fn hit_test_row(
    x_dip: f32,
    y_dip: f32,
    w_dip: f32,
    scroll_y: f32,
    items: &[ClipboardEntry],
) -> Option<usize> {
    if y_dip < HEADER_HEIGHT || x_dip < 16.0 || x_dip > w_dip - 16.0 {
        return None;
    }
    let rel_y = y_dip - HEADER_HEIGHT - 4.0 + scroll_y;
    if rel_y < 0.0 {
        return None;
    }
    let mut acc = 0.0;
    for (idx, item) in items.iter().enumerate() {
        let h = entry_height(item);
        if rel_y >= acc && rel_y < acc + h {
            return Some(idx);
        }
        acc += h;
    }
    None
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SIZE => {
            let nw = (lparam.0 & 0xFFFF) as u32;
            let nh = ((lparam.0 >> 16) & 0xFFFF) as u32;
            SIDEBAR.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    if let Some(rt) = &st.rt {
                        let _ = rt.Resize(&D2D_SIZE_U {
                            width: nw.max(1),
                            height: nh.max(1),
                        });
                    }
                }
            });
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) == 0 {
                slide_out();
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == 0x1B {
                slide_out();
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_SLIDE => {
            let action = SIDEBAR.with(|c| {
                let mut guard = c.borrow_mut();
                let st = guard.as_mut()?;
                let elapsed = st.slide_start.elapsed().as_secs_f64() * 1000.0;
                let progress = (elapsed / SLIDE_DURATION_MS).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - progress).powi(3);
                let x = if st.sliding_out {
                    (st.target_x as f64 + (st.hidden_x - st.target_x) as f64 * eased).round() as i32
                } else {
                    (st.hidden_x as f64 + (st.target_x - st.hidden_x) as f64 * eased).round() as i32
                };
                let finished = progress >= 1.0;
                let was_out = st.sliding_out;
                if finished {
                    st.sliding_in = false;
                    st.sliding_out = false;
                    if was_out {
                        st.visible = false;
                    }
                }
                Some((x, st.top_y, finished, was_out))
            });
            if let Some((x, y, finished, was_out)) = action {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                if finished {
                    let _ = KillTimer(hwnd, TIMER_SLIDE);
                    if was_out {
                        let _ = KillTimer(hwnd, TIMER_OUTSIDE);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    } else {
                        apply_dwm_style(hwnd, true);
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_OUTSIDE => {
            let should_close = SIDEBAR.with(|c| {
                let mut guard = c.borrow_mut();
                let Some(st) = guard.as_mut() else {
                    return false;
                };
                if !st.visible || st.sliding_out || st.sliding_in {
                    return false;
                }
                let lmb = (GetAsyncKeyState(0x01) as u16 & 0x8000) != 0;
                let rmb = (GetAsyncKeyState(0x02) as u16 & 0x8000) != 0;
                let mouse_down = lmb || rmb;
                let fresh_click = mouse_down && !st.prev_mouse_down;
                st.prev_mouse_down = mouse_down;
                if fresh_click {
                    let mut pt = POINT::default();
                    let mut rc = RECT::default();
                    let _ = GetCursorPos(&mut pt);
                    let _ = GetWindowRect(hwnd, &mut rc);
                    let inside =
                        pt.x >= rc.left && pt.x <= rc.right && pt.y >= rc.top && pt.y <= rc.bottom;
                    return !inside;
                }
                false
            });
            if should_close {
                slide_out();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            SIDEBAR.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    let h_dip = st.panel_h as f32 / st.scale;
                    let content_h = total_list_height(&st.items) + 24.0;
                    let max_scroll = (content_h - (h_dip - HEADER_HEIGHT)).max(0.0);
                    st.scroll_y = (st.scroll_y - delta * 0.4).clamp(0.0, max_scroll);
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x_px = (lparam.0 & 0xFFFF) as i16 as f32;
            let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let changed = SIDEBAR.with(|c| {
                let mut guard = c.borrow_mut();
                let Some(st) = guard.as_mut() else {
                    return false;
                };
                let x_dip = x_px / st.scale;
                let y_dip = y_px / st.scale;
                let w_dip = st.panel_w as f32 / st.scale;
                let new_clear = !st.items.is_empty() && hit_test_clear(x_dip, y_dip, w_dip);
                let new_row = hit_test_row(x_dip, y_dip, w_dip, st.scroll_y, &st.items);
                if new_clear != st.hover_clear || new_row != st.hover_row {
                    st.hover_clear = new_clear;
                    st.hover_row = new_row;
                    true
                } else {
                    false
                }
            });
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x_px = (lparam.0 & 0xFFFF) as i16 as f32;
            let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let click_result = SIDEBAR.with(|c| {
                let mut guard = c.borrow_mut();
                let st = guard.as_mut()?;
                let x_dip = x_px / st.scale;
                let y_dip = y_px / st.scale;
                let w_dip = st.panel_w as f32 / st.scale;
                if !st.items.is_empty() && hit_test_clear(x_dip, y_dip, w_dip) {
                    clipboard::clear();
                    st.items.clear();
                    st.scroll_y = 0.0;
                    st.hover_clear = false;
                    return Some((false, None));
                }
                if let Some(idx) = hit_test_row(x_dip, y_dip, w_dip, st.scroll_y, &st.items) {
                    if let Some(entry) = st.items.get(idx) {
                        let detail = if let Some(text) = &entry.text {
                            single_line_preview(text, 48)
                        } else if let Some(img) = &entry.image {
                            let ws = img.width.to_string();
                            let hs = img.height.to_string();
                            tf("Image · {0}×{1}", &[&ws, &hs])
                        } else {
                            String::new()
                        };
                        return Some((true, Some((entry.id, detail))));
                    }
                }
                None
            });
            if let Some((is_item, entry)) = click_result {
                if is_item {
                    if let Some((id, detail)) = entry {
                        if clipboard::copy_entry(id).is_ok() {
                            osd_window::show_popup_on_ui(
                                PopupIcon::Copied,
                                &t("Copied"),
                                Some(&detail),
                                None,
                                None,
                            );
                        } else {
                            osd_window::show_popup_on_ui(
                                PopupIcon::Warning,
                                &t("Clipboard busy"),
                                None,
                                None,
                                None,
                            );
                        }
                    }
                    slide_out();
                } else {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            SIDEBAR.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    if st.d2d.is_none() {
                        st.d2d = D2dContext::new().ok();
                    }
                    if st.rt.is_none() {
                        if let Some(d2d) = &st.d2d {
                            st.rt = d2d.create_target(hwnd).ok();
                        }
                    }
                    if let (Some(d2d), Some(rt)) = (&st.d2d, &st.rt) {
                        let (_, backdrop, dark) = read_appearance();
                        let pal = palette(dark, &backdrop);
                        let w_dip = st.panel_w as f32 / st.scale;
                        let h_dip = st.panel_h as f32 / st.scale;
                        let use_backdrop = !st.sliding_in && !st.sliding_out && backdrop != "none";
                        let solid_bg = if dark {
                            Rgba::new(0x20, 0x20, 0x20, 1.0)
                        } else {
                            Rgba::new(0xF3, 0xF3, 0xF3, 1.0)
                        };
                        let bg = if use_backdrop {
                            if dark {
                                Rgba::new(0x1E, 0x1E, 0x1E, 0.78)
                            } else {
                                Rgba::new(0xF6, 0xF6, 0xF6, 0.80)
                            }
                        } else {
                            solid_bg
                        };
                        let card_bg = if use_backdrop {
                            if dark {
                                Rgba::new(0x2D, 0x2D, 0x30, 0.82)
                            } else {
                                Rgba::new(0xFF, 0xFF, 0xFF, 0.86)
                            }
                        } else if dark {
                            Rgba::new(0x2B, 0x2B, 0x2B, 1.0)
                        } else {
                            Rgba::new(0xFB, 0xFB, 0xFB, 1.0)
                        };
                        let hover_bg = if use_backdrop {
                            if dark {
                                Rgba::new(0x3A, 0x3A, 0x3F, 0.88)
                            } else {
                                Rgba::new(0xF0, 0xF0, 0xF2, 0.92)
                            }
                        } else if dark {
                            Rgba::new(0x34, 0x34, 0x34, 1.0)
                        } else {
                            Rgba::new(0xF0, 0xF0, 0xF0, 1.0)
                        };
                        let btn_bg = if st.hover_clear {
                            hover_bg
                        } else if use_backdrop {
                            card_bg
                        } else if dark {
                            Rgba::new(0x37, 0x37, 0x37, 1.0)
                        } else {
                            Rgba::new(0xFD, 0xFD, 0xFD, 1.0)
                        };
                        let divider = if dark {
                            Rgba::new(0x3A, 0x3A, 0x3A, 1.0)
                        } else {
                            Rgba::new(0xE0, 0xE0, 0xE0, 1.0)
                        };

                        rt.BeginDraw();
                        rt.Clear(Some(&bg.to_d2d()));
                        if let Ok(canvas) = Canvas::new(d2d, rt) {
                            canvas.stroke_round_rect(
                                0.5,
                                0.5,
                                w_dip - 1.0,
                                h_dip - 1.0,
                                8.0,
                                1.0,
                                pal.card_border,
                            );

                            let (bx, by, bw, bh) = clear_button_rect(w_dip);
                            let clear_txt_col = if st.items.is_empty() {
                                Rgba::new(0x78, 0x78, 0x78, 1.0)
                            } else {
                                pal.text
                            };

                            if st.items.is_empty() {
                                canvas.draw_text(
                                    &t("Clipboard history is empty. Copy text or an image to save it here."),
                                    16.0,
                                    HEADER_HEIGHT + 8.0,
                                    w_dip - 32.0,
                                    80.0,
                                    13.0,
                                    false,
                                    pal.text_secondary,
                                );
                            } else {
                                let card_x = 16.0;
                                let card_w = w_dip - 32.0;
                                let list_top = HEADER_HEIGHT + 4.0 - st.scroll_y;
                                let total_h = total_list_height(&st.items);
                                canvas.fill_round_rect(card_x, list_top, card_w, total_h, 8.0, card_bg);
                                canvas.stroke_round_rect(
                                    card_x,
                                    list_top,
                                    card_w,
                                    total_h,
                                    8.0,
                                    1.0,
                                    pal.card_border,
                                );

                                let mut ry = list_top;
                                for (idx, entry) in st.items.iter().enumerate() {
                                    let rh = entry_height(entry);
                                    if ry + rh >= HEADER_HEIGHT && ry <= h_dip {
                                        if st.hover_row == Some(idx) {
                                            canvas.fill_round_rect(
                                                card_x + 2.0,
                                                ry + 2.0,
                                                card_w - 4.0,
                                                rh - 4.0,
                                                6.0,
                                                hover_bg,
                                            );
                                        }
                                        if idx > 0 {
                                            canvas.draw_line(
                                                card_x + 12.0,
                                                ry,
                                                card_x + card_w - 12.0,
                                                ry,
                                                1.0,
                                                divider,
                                            );
                                        }

                                        if let Some(img) = &entry.image {
                                            // Large full-width preview on top, size + timestamp below
                                            let pad = 12.0;
                                            let thumb_x = card_x + pad;
                                            let thumb_y = ry + 10.0;
                                            let thumb_w = card_w - pad * 2.0;
                                            let thumb_h = 128.0;
                                            canvas.fill_round_rect(
                                                thumb_x, thumb_y, thumb_w, thumb_h, 6.0, bg,
                                            );
                                            canvas.draw_bgra_bitmap(
                                                &img.thumb_bgra,
                                                img.thumb_w,
                                                img.thumb_h,
                                                thumb_x + 2.0,
                                                thumb_y + 2.0,
                                                thumb_w - 4.0,
                                                thumb_h - 4.0,
                                            );
                                            canvas.stroke_round_rect(
                                                thumb_x, thumb_y, thumb_w, thumb_h, 6.0, 1.0,
                                                divider,
                                            );
                                            let ws = img.width.to_string();
                                            let hs = img.height.to_string();
                                            let size_label = tf("Image · {0}×{1}", &[&ws, &hs]);
                                            let footer_y = thumb_y + thumb_h + 9.0;
                                            canvas.draw_text_ellipsis(
                                                &size_label,
                                                thumb_x + 2.0,
                                                footer_y,
                                                thumb_w - 74.0,
                                                18.0,
                                                12.5,
                                                false,
                                                pal.text,
                                                false,
                                                false,
                                            );
                                            canvas.draw_text_ellipsis(
                                                &entry.copied_at,
                                                thumb_x + thumb_w - 70.0,
                                                footer_y + 1.0,
                                                68.0,
                                                18.0,
                                                12.0,
                                                false,
                                                pal.text_secondary,
                                                true,
                                                false,
                                            );
                                        } else if let Some(text) = &entry.text {
                                            let title_line = single_line_preview(text, 120);
                                            canvas.draw_text_ellipsis(
                                                &title_line,
                                                card_x + 14.0,
                                                ry + 11.0,
                                                card_w - 44.0,
                                                20.0,
                                                13.5,
                                                false,
                                                pal.text,
                                                false,
                                                false,
                                            );
                                            canvas.draw_text_ellipsis(
                                                &entry.copied_at,
                                                card_x + 14.0,
                                                ry + 35.0,
                                                card_w - 44.0,
                                                16.0,
                                                12.0,
                                                false,
                                                pal.text_secondary,
                                                false,
                                                false,
                                            );
                                            canvas.draw_icon(
                                                "\u{E76C}",
                                                card_x + card_w - 28.0,
                                                ry,
                                                20.0,
                                                rh,
                                                11.0,
                                                pal.text_secondary,
                                            );
                                        }
                                    }
                                    ry += rh;
                                }
                            }

                            // Paint header last so scrolled rows never overlap title/button
                            canvas.fill_rect(1.0, 1.0, w_dip - 2.0, HEADER_HEIGHT - 2.0, bg);
                            canvas.draw_text(
                                &t("Clipboard"),
                                16.0,
                                18.0,
                                w_dip - 128.0,
                                28.0,
                                18.0,
                                true,
                                pal.text,
                            );
                            canvas.fill_round_rect(bx, by, bw, bh, 5.0, btn_bg);
                            canvas.stroke_round_rect(bx, by, bw, bh, 5.0, 1.0, divider);
                            canvas.draw_text_center(
                                &t("Clear"),
                                bx,
                                by,
                                bw,
                                bh,
                                13.0,
                                false,
                                clear_txt_col,
                            );
                        }
                        let _ = rt.EndDraw(None, None);
                    }
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        0x007E /* WM_DISPLAYCHANGE */ | 0x02E0 /* WM_DPICHANGED */ => {
            reposition_if_open();
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn single_line_preview(text: &str, max_chars: usize) -> String {
    let clean: String = text
        .replace('\r', " ")
        .replace('\n', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = clean.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

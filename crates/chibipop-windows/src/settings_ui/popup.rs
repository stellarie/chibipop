//! Win32 non-focus-stealing host helpers for the Tauri popup window.

use super::ipc::{PhysRectDto, PopupShowPayload};
use chibipop::geom::{place_popup, popup_height_outside, PhysRect};
use tauri::WebviewWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWL_EXSTYLE, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

const POPUP_ANCHOR_GAP: i32 = 40;
const FALLBACK_POPUP_W: i32 = 420;
const FALLBACK_POPUP_H: i32 = 260;

/// Tracks pending popup show payload and placement state.
#[derive(Default)]
pub struct PopupSyncState {
    pub pending: Option<PopupShowPayload>,
    pub generation: u64,
    pub placed: bool,
}

/// Computes a fallback popup size clamped to monitor limits.
pub fn fallback_popup_size(payload: &PopupShowPayload) -> (i32, i32) {
    let max_w = (payload.monitor.w * i32::from(payload.max_width_pct.clamp(10, 100)) / 100).max(1);
    let max_h =
        (payload.monitor.h * i32::from(payload.max_height_pct.clamp(10, 100)) / 100).max(1);
    (FALLBACK_POPUP_W.min(max_w).max(1), FALLBACK_POPUP_H.min(max_h).max(1))
}

fn popup_hwnd(win: &WebviewWindow) -> Result<HWND, String> {
    let raw = win.hwnd().map_err(|e| format!("reading popup HWND: {e}"))?.0;
    Ok(HWND(raw))
}

/// Applies non-focus-stealing extended styles and capture affinity.
pub fn configure_popup_hwnd(win: &WebviewWindow, exclude_from_capture: bool) -> Result<(), String> {
    let hwnd = popup_hwnd(win)?;
    // SAFETY: `hwnd` is a live Win32 window owned by Tauri on this process.
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let patched = ex
            | (WS_EX_NOACTIVATE.0 as isize)
            | (WS_EX_TOOLWINDOW.0 as isize)
            | (WS_EX_TOPMOST.0 as isize);
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, patched);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    let _ = set_popup_capture_affinity(win, exclude_from_capture);
    Ok(())
}

/// Moves the hidden popup onto `monitor` so DPI matches before measurement.
pub fn move_hidden_to_monitor(win: &WebviewWindow, monitor: PhysRectDto) -> Result<(), String> {
    let hwnd = popup_hwnd(win)?;
    // SAFETY: `hwnd` is a live Win32 window; flags keep it hidden and inactive.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            monitor.x,
            monitor.y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER | SWP_HIDEWINDOW,
        );
    }
    Ok(())
}

/// Places and shows the popup without activating or stealing focus.
pub fn place_and_show_popup(
    win: &WebviewWindow,
    anchor: PhysRectDto,
    monitor: PhysRectDto,
    avoid_anchor: bool,
    w: i32,
    view_h: i32,
) -> Result<PhysRectDto, String> {
    let hwnd = popup_hwnd(win)?;
    let anchor_rect: PhysRect = anchor.into();
    let monitor_rect: PhysRect = monitor.into();
    let mut h = view_h.max(1);
    if avoid_anchor {
        let outside_h = popup_height_outside(anchor_rect, monitor_rect, POPUP_ANCHOR_GAP);
        if outside_h > 0 {
            h = h.min(outside_h);
        }
    }
    let placed = place_popup(anchor_rect, (w.max(1), h), monitor_rect, POPUP_ANCHOR_GAP);
    // SAFETY: `hwnd` is a live Win32 window; SWP_NOACTIVATE prevents focus theft.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            placed.x,
            placed.y,
            placed.w,
            placed.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .map_err(|e| format!("SetWindowPos for popup: {e}"))?;
    }
    Ok(placed.into())
}

/// Hides the popup window without activating or destroying it.
pub fn hide_popup_hwnd(win: &WebviewWindow) -> Result<(), String> {
    let hwnd = popup_hwnd(win)?;
    // SAFETY: `hwnd` is a live Win32 window owned by Tauri.
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    Ok(())
}

/// Updates capture exclusion affinity on the popup window.
pub fn set_popup_capture_affinity(win: &WebviewWindow, exclude: bool) -> Result<(), String> {
    let hwnd = popup_hwnd(win)?;
    let affinity = if exclude { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    // SAFETY: `hwnd` is a live Win32 window owned by Tauri.
    unsafe {
        SetWindowDisplayAffinity(hwnd, affinity)
            .map_err(|e| format!("SetWindowDisplayAffinity for popup: {e}"))?;
    }
    Ok(())
}

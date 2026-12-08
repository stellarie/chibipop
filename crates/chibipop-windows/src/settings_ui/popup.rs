//! Win32 non-focus-stealing host helpers for the Tauri popup window.

use super::commands::{AppState, PopupPlacedRequest};
use super::ipc::{ClientToDaemon, PhysRectDto, PopupShowPayload};
use crate::settings_ipc::PopupUpdatePayload;
use chibipop::geom::{place_popup, popup_height_outside, PhysRect};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    GWL_EXSTYLE, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

const POPUP_ANCHOR_GAP: i32 = 40;

fn popup_hwnd(win: &WebviewWindow) -> Result<HWND, String> {
    let raw = win.hwnd().map_err(|e| format!("reading popup HWND: {e}"))?.0;
    Ok(HWND(raw))
}

/// Applies non-focus-stealing extended styles.
pub fn configure_popup_hwnd(win: &WebviewWindow) -> Result<(), String> {
    let hwnd = popup_hwnd(win)?;
    // SAFETY: `hwnd` is a live Win32 window owned by Tauri on this process.
    unsafe {
        SetLastError(ERROR_SUCCESS);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ex == 0 {
            GetLastError().ok().map_err(|e| format!("reading popup styles: {e}"))?;
        }
        let patched = ex
            | (WS_EX_NOACTIVATE.0 as isize)
            | (WS_EX_TOOLWINDOW.0 as isize)
            | (WS_EX_TOPMOST.0 as isize);
        SetLastError(ERROR_SUCCESS);
        if SetWindowLongPtrW(hwnd, GWL_EXSTYLE, patched) == 0 {
            GetLastError().ok().map_err(|e| format!("setting popup styles: {e}"))?;
        }
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        ).map_err(|e| format!("configuring popup window: {e}"))?;
    }
    Ok(())
}

/// Moves the hidden popup onto `monitor` so DPI matches before measurement.
pub fn move_hidden_to_monitor(win: &WebviewWindow, monitor: PhysRectDto) -> Result<(), String> {
    let hwnd = popup_hwnd(win)?;
    // SAFETY: `hwnd` is a live Win32 window; flags keep it hidden and inactive.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            monitor.x,
            monitor.y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER | SWP_HIDEWINDOW,
        ).map_err(|e| format!("moving hidden popup: {e}"))?;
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
        SetWindowPos(hwnd, None, 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW)
            .map_err(|e| format!("hiding popup: {e}"))?;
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

fn window(app: &AppHandle) -> Result<WebviewWindow, String> {
    app.get_webview_window("popup").ok_or_else(|| "popup window unavailable".into())
}

pub fn show(app: &AppHandle, payload: PopupShowPayload) -> Result<(), String> {
    let win = window(app)?;
    let state = app.state::<AppState>();
    let visible = {
        let mut inner = state.inner.lock().map_err(|_| "popup state lock poisoned")?;
        if inner.popup_show.as_ref().is_some_and(|show| show.placement_id == payload.placement_id) {
            return Ok(());
        }
        inner.popup_show = Some(payload.clone());
        inner.popup_visible
    };
    set_popup_capture_affinity(&win, payload.exclude_from_capture)?;
    if !visible {
        move_hidden_to_monitor(&win, payload.monitor)?;
    }
    win.emit_to("popup", "popup://show", payload).map_err(|e| e.to_string())
}

pub fn update(app: &AppHandle, payload: PopupUpdatePayload) -> Result<(), String> {
    let state = app.state::<AppState>();
    {
        let mut inner = state.inner.lock().map_err(|_| "popup state lock poisoned")?;
        let Some(show) = inner.popup_show.as_mut().filter(|s| s.placement_id == payload.placement_id)
            else { return Ok(()) };
        payload.apply(show);
    }
    app.emit_to("popup", "popup://update", payload).map_err(|e| e.to_string())
}

pub fn hide(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    {
        let mut inner = state.inner.lock().map_err(|_| "popup state lock poisoned")?;
        inner.popup_visible = false;
        inner.popup_show = None;
    }
    hide_popup_hwnd(&window(app)?)?;
    app.emit_to("popup", "popup://hide", ()).map_err(|e| e.to_string())
}

pub fn failed(app: &AppHandle, id: u32, reason: String) {
    eprintln!("chibipop: popup placement {id} failed: {reason}");
    if let Err(e) = hide(app) {
        eprintln!("chibipop: hiding failed placement {id}: {e}");
    }
    let state = app.state::<AppState>();
    if let Some(ipc) = &state.ipc {
        if let Err(e) = ipc.send(&ClientToDaemon::PopupPlaceFailed { placement_id: id, reason }) {
            eprintln!("chibipop: reporting failed placement {id}: {e:#}");
        }
    }
}

pub fn place(app: &AppHandle, request: PopupPlacedRequest) -> Result<(), String> {
    let state = app.state::<AppState>();
    let geometry = {
        let inner = state.inner.lock().map_err(|_| "popup state lock poisoned")?;
        inner.popup_show.as_ref().filter(|s| s.placement_id == request.placement_id)
            .map(|s| (s.anchor, s.monitor, s.avoid_anchor))
    };
    let Some((anchor, monitor, avoid_anchor)) = geometry else { return Ok(()) };
    let ipc = state.ipc.as_ref().ok_or("popup IPC unavailable")?;
    if request.w <= 0 || request.view_h <= 0 || request.content_h < request.view_h {
        return Err("invalid popup measurements".into());
    }
    let placed = place_and_show_popup(&window(app)?, anchor, monitor, avoid_anchor, request.w, request.view_h)?;
    ipc.send(&ClientToDaemon::PopupPlaced {
        placement_id: request.placement_id,
        x: placed.x, y: placed.y, w: placed.w, h: placed.h,
        content_h: request.content_h, view_h: placed.h,
    }).map_err(|e| format!("acknowledging placement: {e:#}"))?;
    state.inner.lock().map_err(|_| "popup state lock poisoned")?.popup_visible = true;
    Ok(())
}

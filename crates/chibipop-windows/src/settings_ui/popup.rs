//! Win32 non-focus-stealing host helpers for the Tauri popup windows.

use super::commands::{AppState, PopupPlacedRequest};
use super::ipc::{ClientToDaemon, PhysRectDto, PopupShowPayload};
use crate::settings_ipc::PopupUpdatePayload;
use chibipop::geom::{place_child_popup, place_popup, popup_height_outside, PhysRect};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE,
    HWND_TOPMOST, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

pub const MAX_POPUP_DEPTH: usize = chibipop::config::MAX_POPUP_DEPTH_RANGE.1;
const POPUP_ANCHOR_GAP: i32 = 40;
const CHILD_POPUP_OFFSET: i32 = 14;

/// Returns the Tauri window label for a popup depth.
pub fn popup_label(depth: usize) -> String {
    if depth == 0 {
        "popup".to_string()
    } else {
        format!("popup-{depth}")
    }
}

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
            GetLastError()
                .ok()
                .map_err(|e| format!("reading popup styles: {e}"))?;
        }
        let patched = ex
            | (WS_EX_NOACTIVATE.0 as isize)
            | (WS_EX_TOOLWINDOW.0 as isize)
            | (WS_EX_TOPMOST.0 as isize);
        SetLastError(ERROR_SUCCESS);
        if SetWindowLongPtrW(hwnd, GWL_EXSTYLE, patched) == 0 {
            GetLastError()
                .ok()
                .map_err(|e| format!("setting popup styles: {e}"))?;
        }
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
        .map_err(|e| format!("configuring popup window: {e}"))?;
    }
    Ok(())
}

/// Returns or creates the popup window for `depth` on the main thread.
pub fn ensure_popup_window(app: &AppHandle, depth: usize) -> Result<WebviewWindow, String> {
    if depth > MAX_POPUP_DEPTH {
        return Err(format!("popup depth {depth} exceeds max {MAX_POPUP_DEPTH}"));
    }
    let label = popup_label(depth);
    if let Some(win) = app.get_webview_window(&label) {
        return Ok(win);
    }
    let url = if depth == 0 {
        "popup.html".to_string()
    } else {
        format!("popup.html?depth={depth}")
    };
    let win = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title("Chibipop Popup")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .build()
        .map_err(|e| format!("creating popup window {label}: {e}"))?;
    configure_popup_hwnd(&win)?;
    Ok(win)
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
        )
        .map_err(|e| format!("moving hidden popup: {e}"))?;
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
    depth: usize,
) -> Result<PhysRectDto, String> {
    let hwnd = popup_hwnd(win)?;
    let anchor_rect: PhysRect = anchor.into();
    let monitor_rect: PhysRect = monitor.into();
    let mut h = view_h.max(1);
    if depth == 0 && avoid_anchor {
        let outside_h = popup_height_outside(anchor_rect, monitor_rect, POPUP_ANCHOR_GAP);
        if outside_h > 0 {
            h = h.min(outside_h);
        }
    }
    let placed = if depth == 0 {
        place_popup(anchor_rect, (w.max(1), h), monitor_rect, POPUP_ANCHOR_GAP)
    } else {
        place_child_popup(
            anchor_rect,
            (w.max(1), h),
            monitor_rect,
            CHILD_POPUP_OFFSET,
            CHILD_POPUP_OFFSET,
        )
    };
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
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW,
        )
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

#[derive(Clone, serde::Serialize)]
struct PopupHideEvent {
    depth: Option<usize>,
    min_depth: Option<usize>,
}

/// Shows or updates a popup window on the main thread.
pub fn show(app: &AppHandle, depth: usize, payload: PopupShowPayload) -> Result<(), String> {
    let win = ensure_popup_window(app, depth)?;
    let label = popup_label(depth);
    let state = app.state::<AppState>();
    let visible = {
        let mut inner = state.inner.lock().map_err(|_| "popup state lock poisoned")?;
        if inner
            .popup_shows
            .get(&depth)
            .is_some_and(|s| s.placement_id != 0 && s.placement_id == payload.placement_id)
        {
            return Ok(());
        }
        inner.popup_shows.insert(depth, payload.clone());
        inner.popup_visible.contains(&depth)
    };
    if let Err(e) = set_popup_capture_affinity(&win, payload.exclude_from_capture) {
        eprintln!("chibipop: setting popup capture affinity: {e}");
    }
    if !visible {
        move_hidden_to_monitor(&win, payload.monitor)?;
    }
    app.emit_to(label.as_str(), "popup://show", payload)
        .map_err(|e| e.to_string())
}

/// Applies an incremental popup update on the main thread.
pub fn update(app: &AppHandle, depth: usize, payload: PopupUpdatePayload) -> Result<(), String> {
    let state = app.state::<AppState>();
    {
        let mut inner = state.inner.lock().map_err(|_| "popup state lock poisoned")?;
        let Some(show) = inner
            .popup_shows
            .get_mut(&depth)
            .filter(|s| payload.placement_id == 0 || s.placement_id == payload.placement_id)
        else {
            return Ok(());
        };
        payload.apply(show);
    }
    let label = popup_label(depth);
    if app.get_webview_window(&label).is_some() {
        app.emit_to(label.as_str(), "popup://update", payload)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Hides all popup windows on the main thread.
pub fn hide_all(app: &AppHandle) -> Result<(), String> {
    hide_from(app, 0)
}

/// Hides popup windows at `min_depth..=MAX_POPUP_DEPTH` on the main thread.
pub fn hide_from(app: &AppHandle, min_depth: usize) -> Result<(), String> {
    let state = app.state::<AppState>();
    {
        let mut inner = state.inner.lock().map_err(|_| "popup state lock poisoned")?;
        inner.popup_visible.retain(|&d| d < min_depth);
        inner.popup_shows.retain(|&d, _| d < min_depth);
    }
    let mut hide_error = None;
    for d in min_depth..=MAX_POPUP_DEPTH {
        let label = popup_label(d);
        if let Some(win) = app.get_webview_window(&label) {
            if let Err(e) = hide_popup_hwnd(&win) {
                let error = format!("hiding popup depth {d}: {e}");
                eprintln!("chibipop: {error}");
                hide_error.get_or_insert(error);
            }
            let _ = app.emit_to(
                label.as_str(),
                "popup://hide",
                PopupHideEvent {
                    depth: None,
                    min_depth: Some(min_depth),
                },
            );
        }
    }
    hide_error.map_or(Ok(()), Err)
}

/// Hides one popup depth on the main thread.
pub fn hide_depth(app: &AppHandle, depth: usize) -> Result<(), String> {
    let state = app.state::<AppState>();
    {
        let mut inner = state.inner.lock().map_err(|_| "popup state lock poisoned")?;
        inner.popup_visible.remove(&depth);
        inner.popup_shows.remove(&depth);
    }
    let label = popup_label(depth);
    if let Some(win) = app.get_webview_window(&label) {
        hide_popup_hwnd(&win)?;
        let _ = app.emit_to(
            label.as_str(),
            "popup://hide",
            PopupHideEvent {
                depth: Some(depth),
                min_depth: None,
            },
        );
    }
    Ok(())
}

/// Handles a failed placement and reports it to the daemon.
pub fn failed(app: &AppHandle, depth: usize, id: u32, reason: String) {
    eprintln!("chibipop: popup placement {id} (depth {depth}) failed: {reason}");
    let state = app.state::<AppState>();
    let still_current = state
        .inner
        .lock()
        .map(|inner| {
            inner
                .popup_shows
                .get(&depth)
                .is_some_and(|s| s.placement_id == id)
        })
        .unwrap_or(false);
    if still_current {
        if let Err(e) = hide_depth(app, depth) {
            eprintln!("chibipop: hiding failed placement {id}: {e}");
        }
    }
    if let Some(ipc) = &state.ipc {
        if let Err(e) = ipc.send(&ClientToDaemon::PopupPlaceFailed {
            depth,
            placement_id: id,
            reason,
        }) {
            eprintln!("chibipop: reporting failed placement {id}: {e:#}");
        }
    }
}

/// Places a measured popup using stored host geometry and notifies the daemon.
pub fn place(app: &AppHandle, request: PopupPlacedRequest) -> Result<(), String> {
    let depth = request.depth;
    let state = app.state::<AppState>();
    let geometry = {
        let inner = state.inner.lock().map_err(|_| "popup state lock poisoned")?;
        inner
            .popup_shows
            .get(&depth)
            .filter(|s| s.placement_id == request.placement_id)
            .map(|s| (s.anchor, s.monitor, s.avoid_anchor))
    };
    let Some((anchor, monitor, avoid_anchor)) = geometry else {
        return Ok(());
    };
    let ipc = state.ipc.as_ref().ok_or("popup IPC unavailable")?;
    if request.w <= 0 || request.view_h <= 0 || request.content_h < request.view_h {
        return Err("invalid popup measurements".into());
    }
    let label = popup_label(depth);
    let win = app
        .get_webview_window(&label)
        .ok_or_else(|| format!("popup window {label} unavailable"))?;
    let placed = place_and_show_popup(
        &win,
        anchor,
        monitor,
        avoid_anchor,
        request.w,
        request.view_h,
        depth,
    )?;
    ipc.send(&ClientToDaemon::PopupPlaced {
        depth,
        placement_id: request.placement_id,
        x: placed.x,
        y: placed.y,
        w: placed.w,
        h: placed.h,
        content_h: request.content_h,
        view_h: placed.h,
    })
    .map_err(|e| format!("acknowledging placement: {e:#}"))?;
    state
        .inner
        .lock()
        .map_err(|_| "popup state lock poisoned")?
        .popup_visible
        .insert(depth);
    Ok(())
}

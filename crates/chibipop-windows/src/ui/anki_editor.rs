//! Pre-add modal Anki card field editor.

use std::cell::RefCell;
use std::mem::size_of;
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::SetScrollInfo;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const DIALOG_W: i32 = 520;
const MAX_DIALOG_H: i32 = 580;
const PAD: i32 = 12;
const LABEL_H: i32 = 18;
const SINGLE_EDIT_H: i32 = 28;
const MULTI_EDIT_H: i32 = 76;
const ROW_GAP: i32 = 10;
const FOOTER_H: i32 = 46;
const BTN_W: i32 = 110;
const BTN_H: i32 = 28;
const VK_ESCAPE_U16: usize = 0x1B;

const ID_OK: isize = 1;
const ID_CANCEL: isize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
struct RowLayout {
    label_y: i32,
    edit_y: i32,
    edit_h: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DialogLayout {
    width: i32,
    height: i32,
    viewport_h: i32,
    content_h: i32,
    rows: Vec<RowLayout>,
}

fn is_multiline_value(value: &str) -> bool {
    value.len() > 60 || value.contains('\n') || value.contains("<br>")
}

fn compute_layout(fields: &[(String, String)]) -> DialogLayout {
    let mut y = PAD;
    let mut rows = Vec::with_capacity(fields.len());
    for (_, val) in fields {
        let label_y = y;
        let edit_y = label_y + LABEL_H + 2;
        let edit_h = if is_multiline_value(val) {
            MULTI_EDIT_H
        } else {
            SINGLE_EDIT_H
        };
        rows.push(RowLayout {
            label_y,
            edit_y,
            edit_h,
        });
        y = edit_y + edit_h + ROW_GAP;
    }
    let content_h = y.max(PAD + SINGLE_EDIT_H);
    let max_vp = MAX_DIALOG_H - FOOTER_H;
    let viewport_h = content_h.min(max_vp);
    let height = viewport_h + FOOTER_H;
    DialogLayout {
        width: DIALOG_W,
        height,
        viewport_h,
        content_h,
        rows,
    }
}

fn normalize_newlines_for_edit(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\n', "\r\n")
}

fn normalize_newlines_from_edit(s: &str) -> String {
    s.replace("\r\n", "\n")
}

fn collect_edited_pairs(
    initial: &[(String, String)],
    edited_texts: &[String],
) -> Vec<(String, String)> {
    initial
        .iter()
        .enumerate()
        .map(|(i, (field, orig))| {
            let val = edited_texts
                .get(i)
                .map(|t| normalize_newlines_from_edit(t))
                .unwrap_or_else(|| orig.clone());
            (field.clone(), val)
        })
        .collect()
}

struct EditorState {
    done: bool,
    confirmed: bool,
    scroll_y: i32,
    max_scroll: i32,
    content_hwnd: HWND,
    edits: Vec<HWND>,
    font: HFONT,
}

thread_local! {
    static EDITOR: RefCell<Option<EditorState>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn dpi_scale(hwnd: HWND, v: i32) -> i32 {
    // SAFETY: `hwnd` is a live window handle.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let dpi = if dpi == 0 { 96 } else { dpi };
    (v as i64 * dpi as i64 / 96) as i32
}

fn read_control_text(hwnd: HWND) -> String {
    // SAFETY: `hwnd` is a live child EDIT control.
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let got = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

fn apply_scroll(hwnd: HWND, next_y: i32) {
    EDITOR.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(st) = slot.as_mut() else { return };
        let clamped = next_y.clamp(0, st.max_scroll);
        if clamped == st.scroll_y {
            return;
        }
        st.scroll_y = clamped;
        let si = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_POS,
            nPos: clamped,
            ..Default::default()
        };
        // SAFETY: `hwnd` and `st.content_hwnd` are live.
        unsafe {
            SetScrollInfo(hwnd, SB_VERT, &si, true);
            let _ = SetWindowPos(
                st.content_hwnd,
                None,
                0,
                -clamped,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    });
}

fn on_vscroll(hwnd: HWND, wparam: WPARAM) {
    let code = SCROLLBAR_COMMAND((wparam.0 & 0xFFFF) as i32);
    let step = dpi_scale(hwnd, 24);
    let page = dpi_scale(hwnd, 120);
    let cur = EDITOR.with(|cell| cell.borrow().as_ref().map(|s| s.scroll_y).unwrap_or(0));
    let next = match code {
        SB_LINEUP => cur - step,
        SB_LINEDOWN => cur + step,
        SB_PAGEUP => cur - page,
        SB_PAGEDOWN => cur + page,
        SB_THUMBTRACK | SB_THUMBPOSITION => ((wparam.0 >> 16) & 0xFFFF) as i16 as i32,
        _ => cur,
    };
    apply_scroll(hwnd, next);
}

fn on_wheel(hwnd: HWND, wparam: WPARAM) {
    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
    let step = dpi_scale(hwnd, 36);
    let cur = EDITOR.with(|cell| cell.borrow().as_ref().map(|s| s.scroll_y).unwrap_or(0));
    apply_scroll(hwnd, cur - (delta / 120) * step);
}

unsafe extern "system" fn editor_wndproc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wp.0 & 0xFFFF) as isize;
            if id == ID_OK || id == ID_CANCEL {
                let _ = catch_unwind(|| {
                    EDITOR.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.confirmed = id == ID_OK;
                            st.done = true;
                        }
                    });
                });
                return LRESULT(0);
            }
            // SAFETY: OS supplies valid window parameters.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_VSCROLL => {
            let _ = catch_unwind(|| on_vscroll(hwnd, wp));
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let _ = catch_unwind(|| on_wheel(hwnd, wp));
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = catch_unwind(|| {
                EDITOR.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.confirmed = false;
                        st.done = true;
                    }
                });
            });
            LRESULT(0)
        }
        // SAFETY: OS supplies valid window parameters.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

unsafe extern "system" fn pane_wndproc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_MOUSEWHEEL {
        // SAFETY: `GetParent` returns the dialog HWND.
        let parent = unsafe { GetParent(hwnd) };
        if let Ok(p) = parent {
            let _ = catch_unwind(|| on_wheel(p, wp));
            return LRESULT(0);
        }
    }
    // SAFETY: OS supplies valid window parameters.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn register_classes(hinstance: HINSTANCE) -> bool {
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    if REGISTERED.load(Ordering::SeqCst) {
        return true;
    }
    // SAFETY: `WNDCLASSEXW` structs use static procs.
    let ok = unsafe {
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let bg = HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut core::ffi::c_void);
        let wc_main = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(editor_wndproc),
            hInstance: hinstance,
            hCursor: cursor,
            hbrBackground: bg,
            lpszClassName: w!("ChibipopAnkiEditor"),
            ..Default::default()
        };
        let wc_pane = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(pane_wndproc),
            hInstance: hinstance,
            hCursor: cursor,
            hbrBackground: bg,
            lpszClassName: w!("ChibipopAnkiEditorPane"),
            ..Default::default()
        };
        RegisterClassExW(&wc_main) != 0 && RegisterClassExW(&wc_pane) != 0
    };
    if ok {
        REGISTERED.store(true, Ordering::SeqCst);
    }
    ok
}

/// Shows a modal dialog to edit Anki fields.
pub fn edit_fields_modal(
    title_expr: &str,
    initial: &[(String, String)],
) -> Option<Vec<(String, String)>> {
    if initial.is_empty() {
        return Some(Vec::new());
    }
    // SAFETY: `GetModuleHandleW(None)` is process-valid.
    let hinstance: HINSTANCE = match unsafe { GetModuleHandleW(None) } {
        Ok(h) => h.into(),
        Err(_) => return None,
    };
    if !register_classes(hinstance) {
        return None;
    }

    let layout = compute_layout(initial);
    let title_w = wide(&format!("Edit Anki Card - {title_expr}"));
    let needs_scroll = layout.content_h > layout.viewport_h;
    let mut style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    if needs_scroll {
        style |= WS_VSCROLL;
    }

    // SAFETY: Class is registered; pointers stay live.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_DLGMODALFRAME,
            w!("ChibipopAnkiEditor"),
            PCWSTR(title_w.as_ptr()),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            layout.width,
            layout.height,
            None,
            None,
            Some(hinstance),
            None,
        )
    }
    .ok()?;

    let s = |v: i32| dpi_scale(hwnd, v);
    let client_w = s(layout.width);
    let client_h = s(layout.height);
    let vp_h = s(layout.viewport_h);
    let content_h = s(layout.content_h);

    // SAFETY: `hwnd` is live; adjusts and centers window.
    unsafe {
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        let _ = AdjustWindowRectEx(&mut rc, style, false, WS_EX_TOPMOST | WS_EX_DLGMODALFRAME);
        let win_w = rc.right - rc.left;
        let win_h = rc.bottom - rc.top;
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let x = ((sw - win_w) / 2).max(0);
        let y = ((sh - win_h) / 2).max(0);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, win_w, win_h, SWP_SHOWWINDOW);
    }

    // SAFETY: Creates UI font freed before return.
    let font = unsafe {
        CreateFontW(
            -s(14),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Segoe UI"),
        )
    };

    // SAFETY: `hwnd` is live; creates viewport clip pane.
    let vp_hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("ChibipopAnkiEditorPane"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
            0,
            0,
            client_w,
            vp_h,
            Some(hwnd),
            None,
            Some(hinstance),
            None,
        )
    }
    .ok()?;

    // SAFETY: `vp_hwnd` is live; creates scrollable pane.
    let content_hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("ChibipopAnkiEditorPane"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
            0,
            0,
            client_w,
            content_h,
            Some(vp_hwnd),
            None,
            Some(hinstance),
            None,
        )
    }
    .ok()?;

    let pad = s(PAD);
    let field_w = (client_w - pad * 2 - if needs_scroll { s(16) } else { 0 }).max(s(120));
    let mut edits = Vec::with_capacity(initial.len());

    for (idx, ((name, val), row)) in initial.iter().zip(layout.rows.iter()).enumerate() {
        let label_w = wide(name);
        let val_w = wide(&normalize_newlines_for_edit(val));
        // SAFETY: `content_hwnd` is live; pointers stay live.
        unsafe {
            if let Ok(lbl) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR(label_w.as_ptr()),
                WS_CHILD | WS_VISIBLE,
                pad,
                s(row.label_y),
                field_w,
                s(LABEL_H),
                Some(content_hwnd),
                None,
                Some(hinstance),
                None,
            ) {
                SendMessageW(lbl, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            }
            let edit_style = WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_TABSTOP
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32);
            if let Ok(edit) = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                PCWSTR(val_w.as_ptr()),
                edit_style,
                pad,
                s(row.edit_y),
                field_w,
                s(row.edit_h),
                Some(content_hwnd),
                Some(HMENU((100 + idx) as isize as *mut core::ffi::c_void)),
                Some(hinstance),
                None,
            ) {
                SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
                edits.push(edit);
            }
        }
    }

    let btn_y = vp_h + (s(FOOTER_H) - s(BTN_H)) / 2;
    let btn_w = s(BTN_W);
    let btn_h = s(BTN_H);
    let cancel_x = client_w - pad - btn_w;
    let ok_x = cancel_x - s(8) - btn_w;
    // SAFETY: `hwnd` is live; creates footer buttons.
    unsafe {
        if let Ok(ok_btn) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            w!("Add to Anki"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
            ok_x,
            btn_y,
            btn_w,
            btn_h,
            Some(hwnd),
            Some(HMENU(ID_OK as *mut core::ffi::c_void)),
            Some(hinstance),
            None,
        ) {
            SendMessageW(ok_btn, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
        if let Ok(cancel_btn) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            w!("Cancel"),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            cancel_x,
            btn_y,
            btn_w,
            btn_h,
            Some(hwnd),
            Some(HMENU(ID_CANCEL as *mut core::ffi::c_void)),
            Some(hinstance),
            None,
        ) {
            SendMessageW(cancel_btn, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
    }

    let max_scroll = (content_h - vp_h).max(0);
    if max_scroll > 0 {
        let si = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: content_h,
            nPage: vp_h as u32,
            nPos: 0,
            ..Default::default()
        };
        // SAFETY: `hwnd` is live.
        unsafe {
            SetScrollInfo(hwnd, SB_VERT, &si, true);
        }
    }

    EDITOR.with(|cell| {
        *cell.borrow_mut() = Some(EditorState {
            done: false,
            confirmed: false,
            scroll_y: 0,
            max_scroll,
            content_hwnd,
            edits,
            font,
        });
    });

    // SAFETY: `hwnd` is live; bring modal to foreground.
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }

    let mut msg = MSG::default();
    loop {
        let done = EDITOR.with(|cell| cell.borrow().as_ref().is_none_or(|s| s.done));
        if done {
            break;
        }
        // SAFETY: `msg` is valid writable stack storage.
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            if got.0 == 0 {
                // SAFETY: Re-post WM_QUIT to outer pump.
                unsafe { PostQuitMessage(msg.wParam.0 as i32) };
            }
            break;
        }
        if msg.message == WM_KEYDOWN && msg.wParam.0 == VK_ESCAPE_U16 {
            EDITOR.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.confirmed = false;
                    st.done = true;
                }
            });
            break;
        }
        // SAFETY: `hwnd` and `msg` are valid.
        unsafe {
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    let result = EDITOR.with(|cell| {
        let st = cell.borrow_mut().take()?;
        let out = if st.confirmed {
            let texts: Vec<String> = st.edits.iter().map(|&h| read_control_text(h)).collect();
            Some(collect_edited_pairs(initial, &texts))
        } else {
            None
        };
        // SAFETY: `st.font` was created above and owned here.
        unsafe {
            let _ = DeleteObject(st.font.into());
        }
        out
    });

    // SAFETY: `hwnd` was created above and owned here.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_layout_sizes_single_and_multiline_rows() {
        let fields = vec![
            ("Expression".to_string(), "猫".to_string()),
            ("Glossary".to_string(), "1. cat<br>\n2. feline".to_string()),
        ];
        let layout = compute_layout(&fields);
        assert_eq!(layout.rows.len(), 2);
        assert_eq!(layout.rows[0].edit_h, SINGLE_EDIT_H);
        assert_eq!(layout.rows[1].edit_h, MULTI_EDIT_H);
        assert!(layout.rows[1].label_y > layout.rows[0].edit_y);
        assert!(layout.height <= MAX_DIALOG_H);
    }

    #[test]
    fn newline_roundtrip_and_pair_collection_preserve_fields() {
        let raw = "line1\nline2";
        let crlf = normalize_newlines_for_edit(raw);
        assert_eq!(crlf, "line1\r\nline2");
        assert_eq!(normalize_newlines_from_edit(&crlf), raw);

        let initial = vec![
            ("Word".to_string(), "猫".to_string()),
            ("Meaning".to_string(), "cat".to_string()),
        ];
        let edited = vec!["猫".to_string(), "house\r\ncat".to_string()];
        assert_eq!(
            collect_edited_pairs(&initial, &edited),
            vec![
                ("Word".to_string(), "猫".to_string()),
                ("Meaning".to_string(), "house\ncat".to_string()),
            ]
        );
    }
}

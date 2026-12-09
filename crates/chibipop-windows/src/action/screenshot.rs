//! This module selects Anki screenshot targets.

use crate::action::selection::SelectionTarget;
use crate::config::{ImageFormat, ScreenshotConfig, ScreenshotMode, ScreenshotWindow};
use crate::geom::{PhysPoint, PhysRect};
use anyhow::{Context, Result};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetLayeredWindowAttributes, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    GWL_EXSTYLE, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};

/// Resolve `save_dir` for the Windows platform bin.
///
/// An absolute `save_dir` stays unchanged.
/// A relative `save_dir` resolves beside the executable.
/// The Linux platform bin uses `Paths::screenshots_dir`.
/// It keeps an absolute `save_dir` unchanged.
/// It resolves a relative `save_dir` beside the executable in `Portable` mode.
/// It resolves a relative `save_dir` under `data_dir` in `Explicit` or XDG mode.
/// Keep this rule in the platform bin because each platform resolves paths differently.
pub fn save_root(cfg: &crate::config::ScreenshotConfig, exe_dir: &Path) -> PathBuf {
    if Path::new(&cfg.save_dir).is_absolute() {
        PathBuf::from(&cfg.save_dir)
    } else {
        exe_dir.join(&cfg.save_dir)
    }
}
/// Validate and convert a saved fixed region.
fn fixed_region(target: [i32; 4]) -> Result<crate::geom::PhysRect> {
    let rect = crate::geom::PhysRect {
        x: target[0],
        y: target[1],
        w: target[2],
        h: target[3],
    };
    if rect.w <= 0 || rect.h <= 0 {
        anyhow::bail!("the saved screenshot region has invalid geometry");
    }
    rect.x
        .checked_add(rect.w)
        .context("the saved screenshot region overflows horizontally")?;
    rect.y
        .checked_add(rect.h)
        .context("the saved screenshot region overflows vertically")?;
    Ok(rect)
}

/// Select or resolve the target for one screenshot.
///
/// A saved fixed target bypasses the selector. A fixed mode without a saved
/// target asks the user once, and the caller persists the returned target after
/// a successful capture.
pub fn select_target(
    selection: &mut crate::action::selection::RegionSelection,
    screenshot: &ScreenshotConfig,
    anchor: PhysPoint,
) -> Result<Option<SelectionTarget>> {
    let selected = match screenshot.capture_mode {
        ScreenshotMode::FullDisplay => Some(SelectionTarget::Region(
            crate::text::capture::display_bounds_at(anchor)
                .context("no display found for the lookup")?,
        )),
        ScreenshotMode::FixedRegion => match screenshot.fixed_region {
            Some(target) => Some(SelectionTarget::Region(fixed_region(target)?)),
            None => selection.run_target(screenshot.capture_mode),
        },
        ScreenshotMode::FixedWindow => screenshot
            .fixed_window
            .as_ref()
            .map(|target| -> Result<SelectionTarget> {
                let rect = crate::action::selection::resolve_window(target)?;
                Ok(SelectionTarget::Window {
                    rect,
                    target: target.clone(),
                })
            })
            .transpose()?
            .or_else(|| selection.run_target(screenshot.capture_mode)),
        ScreenshotMode::Region | ScreenshotMode::Window => {
            selection.run_target(screenshot.capture_mode)
        }
    };
    Ok(selected)
}

/// Return true when a saved region or window target is pinned.
pub fn has_pinned_target(screenshot: &ScreenshotConfig) -> bool {
    match screenshot.capture_mode {
        ScreenshotMode::FixedRegion => screenshot.fixed_region.is_some(),
        ScreenshotMode::FixedWindow => screenshot.fixed_window.is_some(),
        ScreenshotMode::Region | ScreenshotMode::Window | ScreenshotMode::FullDisplay => false,
    }
}

pub fn uses_auto_window(screenshot: &ScreenshotConfig) -> bool {
    screenshot.capture_mode != ScreenshotMode::FullDisplay && !has_pinned_target(screenshot)
}

fn window_text(hwnd: HWND) -> String {
    // SAFETY: `GetWindowTextLengthW` and `GetWindowTextW` use the same live
    // top-level handle. The vector has one extra slot for the terminating NUL.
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

fn window_class(hwnd: HWND) -> String {
    // SAFETY: The fixed buffer prevents `GetClassNameW` from writing past its
    // end. The function returns the character count without the NUL.
    unsafe {
        let mut buf = [0u16; 256];
        let got = GetClassNameW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

fn window_rect(hwnd: HWND) -> Option<PhysRect> {
    // SAFETY: `rect` is local writable storage and `hwnd` comes from EnumWindows.
    unsafe {
        let mut rect = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            GetWindowRect(hwnd, &mut rect).ok()?;
        }
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        (w > 0 && h > 0).then_some(PhysRect {
            x: rect.left,
            y: rect.top,
            w,
            h,
        })
    }
}

fn window_is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is writable storage of the size requested by DWM.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
    }
}

fn window_is_transparent_layered(hwnd: HWND, ex_style: u32) -> bool {
    if (ex_style & WS_EX_LAYERED.0) == 0 {
        return false;
    }
    let mut alpha = 0u8;
    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
    // SAFETY: `alpha` and `flags` are valid stack outputs.
    unsafe {
        GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
            && (flags & LWA_ALPHA) != LAYERED_WINDOW_ATTRIBUTES_FLAGS(0)
            && alpha == 0
    }
}

fn is_shell_background_class(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd")
}

struct PointWindowSearch {
    point: PhysPoint,
    process_id: u32,
    result: Option<SelectionTarget>,
}

unsafe extern "system" fn enum_window_at_point_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to the `PointWindowSearch` supplied for this call.
    let search = unsafe { &mut *(lparam.0 as *mut PointWindowSearch) };
    // SAFETY: `hwnd` is a live handle from `EnumWindows`.
    unsafe {
        let mut process_id = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut process_id as *mut u32));
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if process_id == search.process_id
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || window_is_cloaked(hwnd)
            || (ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0)) != 0
            || window_is_transparent_layered(hwnd, ex_style)
        {
            return BOOL(1);
        }
    }
    let Some(rect) = window_rect(hwnd) else {
        return BOOL(1);
    };
    let class = window_class(hwnd);
    if is_shell_background_class(&class) {
        return BOOL(1);
    }
    if rect.contains(search.point) {
        let title = window_text(hwnd);
        search.result = Some(SelectionTarget::Window {
            rect,
            target: ScreenshotWindow { app_id: class, title },
        });
        return BOOL(0);
    }
    BOOL(1)
}

/// Find the topmost visible application window at `pt`.
pub fn window_target_at(pt: PhysPoint) -> Option<SelectionTarget> {
    let mut search = PointWindowSearch {
        point: pt,
        // SAFETY: `GetCurrentProcessId` has no preconditions.
        process_id: unsafe { GetCurrentProcessId() },
        result: None,
    };
    // SAFETY: The callback runs only during `EnumWindows`, while `search` is live.
    unsafe {
        let _ = EnumWindows(
            Some(enum_window_at_point_proc),
            LPARAM(&mut search as *mut PointWindowSearch as isize),
        );
    }
    search.result
}

/// Capture and encode the visible application window at `pt`.
#[allow(dead_code)]
pub fn capture_window_at_point(
    pt: PhysPoint,
    max_edge: u32,
    format: ImageFormat,
    quality: u8,
) -> Result<Option<Vec<u8>>> {
    let Some(target) = window_target_at(pt) else {
        return Ok(None);
    };
    let cap = crate::text::capture::capture_upscaled_by(target.rect(), 1)?;
    let small = crate::image::shrink_bgra(&cap.buf, cap.w, cap.h, max_edge);
    let (bgra, w, h) = match &small {
        Some((px, w, h)) => (px.as_slice(), *w, *h),
        None => (cap.buf.as_slice(), cap.w, cap.h),
    };
    let encoded = match format {
        ImageFormat::Png => crate::image::encode_bgra_to_png(bgra, w, h)?,
        ImageFormat::Jpeg => crate::image::encode_bgra_to_jpeg(bgra, w, h, quality)?,
    };
    Ok(Some(encoded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_display_screenshot_mode_round_trips() {
        let cfg: ScreenshotConfig = toml::from_str(r#"capture_mode = "full-display""#).unwrap();
        assert_eq!(cfg.capture_mode, ScreenshotMode::FullDisplay);
        let saved = toml::to_string(&cfg).unwrap();
        assert_eq!(toml::from_str::<ScreenshotConfig>(&saved).unwrap(), cfg);
    }

    #[test]
    fn full_display_bypasses_auto_window_even_with_a_saved_target() {
        let mut cfg = ScreenshotConfig::default();
        assert!(uses_auto_window(&cfg));
        cfg.capture_mode = ScreenshotMode::FullDisplay;
        assert!(!uses_auto_window(&cfg));
        cfg.fixed_region = Some([0, 0, 100, 100]);
        assert!(!uses_auto_window(&cfg));
    }

    #[test]
    fn has_pinned_target_reflects_saved_fixed_targets() {
        let mut cfg = ScreenshotConfig::default();
        assert!(!has_pinned_target(&cfg));

        cfg.capture_mode = ScreenshotMode::Window;
        assert!(!has_pinned_target(&cfg));

        cfg.capture_mode = ScreenshotMode::FixedRegion;
        assert!(!has_pinned_target(&cfg));
        cfg.fixed_region = Some([0, 0, 100, 100]);
        assert!(has_pinned_target(&cfg));

        cfg.capture_mode = ScreenshotMode::FixedWindow;
        assert!(!has_pinned_target(&cfg));
        cfg.fixed_window = Some(ScreenshotWindow {
            app_id: "Notepad".into(),
            title: "Untitled".into(),
        });
        assert!(has_pinned_target(&cfg));
    }
}

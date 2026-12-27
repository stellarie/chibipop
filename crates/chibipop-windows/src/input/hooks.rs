//! Installs machine-wide input hooks.
//!
//! The hooks block an armed wheel event before the next hook receives it.
//! The hooks never log keystrokes.
//! Hook callbacks use static state only.
//! A `HOOKPROC` cannot capture state.

use crate::config::TriggerMode;
use crate::geom::PhysPoint;
use anyhow::{anyhow, Context, Result};
use std::collections::VecDeque;
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Defines the movement threshold for the gate in physical pixels.
const MOVEMENT_GATE_PX: i64 = 4;

/// Marks the state with no stored point.
const NO_POINT: i64 = i64::MIN;

/// Defines the time limit for hook thread startup.
const HOOK_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

/// Stores the last point that the gate accepted.
static LAST_ACCEPTED: AtomicI64 = AtomicI64::new(NO_POINT);

/// Stores one candidate point when one exists.
static PENDING: AtomicI64 = AtomicI64::new(NO_POINT);

/// Watches an outside button press while a Press-mode popup is visible.
/// The observer never swallows the click because an outside click in Press mode
/// is the user's click on another window. Chibipop only adds a hide action.
static OUTSIDE_WATCH: AtomicBool = AtomicBool::new(false);

/// Consumes a watched outside press and its
/// release.
static OUTSIDE_SWALLOW: AtomicBool = AtomicBool::new(false);

/// Buttons whose outside press the hook consumed.
static SWALLOWED_BUTTONS: AtomicU8 = AtomicU8::new(0);

/// Stores one outside button press in screen coordinates.
static PENDING_OUTSIDE: AtomicI64 = AtomicI64::new(NO_POINT);


/// One configured action edge delivered to the pump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindEvent {
    pub id: Arc<str>,
    pub action: crate::config::BindAction,
    pub down: bool,
}

#[derive(Debug)]
struct HookBind {
    id: Arc<str>,
    action: crate::config::BindAction,
    mode: TriggerMode,
    vk: u16,
    modifiers: Option<u8>,
    down: bool,
    modifier_sides: u8,
    retired: bool,
}

#[derive(Debug, Default)]
struct ConfiguredBinds {
    binds: Vec<HookBind>,
    pending: VecDeque<BindEvent>,
}

static CONFIGURED_BINDS: LazyLock<Mutex<ConfiguredBinds>> =
    LazyLock::new(|| Mutex::new(ConfiguredBinds::default()));

/// Tracks physical key edges independently from the current bind list.
static PHYSICAL_KEYS: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];

/// Keeps selected-text keys consumed through release after a rebind.
static SELECTED_TEXT_SWALLOWED_KEYS: [AtomicBool; 256] =
    [const { AtomicBool::new(false) }; 256];

/// Marks whether a configured Anki-add action can run on the active popup.
static ADD_ARMED: AtomicBool = AtomicBool::new(false);

/// Keeps an eligible Anki-add key consumed through repeats and release.
static ADD_SWALLOWED_KEYS: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];

/// Marks an active Region selector.
static SELECTION_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Marks that the history contains an entry.
static BACK_ARMED: AtomicBool = AtomicBool::new(false);

/// Stores one Escape press.
static PENDING_BACK: AtomicBool = AtomicBool::new(false);
static PENDING_ESCAPE: AtomicBool = AtomicBool::new(false);

/// Defines the virtual-key code for Escape.
const VK_ESCAPE: u16 = 0x1B;

static ESCAPE_GENERATION: AtomicU64 = AtomicU64::new(0);
static ESCAPE_DOWN: AtomicBool = AtomicBool::new(false);

pub(crate) struct EscapeCancellation(u64);

impl EscapeCancellation {
    pub(crate) fn new() -> Self { Self(ESCAPE_GENERATION.load(Ordering::SeqCst)) }
    pub(crate) fn cancelled(&self) -> bool { self.0 != ESCAPE_GENERATION.load(Ordering::SeqCst) }
}

/// Packs one point into one word so readers never see a torn value.
fn pack(p: PhysPoint) -> i64 {
    ((p.x as i64) << 32) | (p.y as u32 as i64)
}

fn unpack(v: i64) -> PhysPoint {
    PhysPoint {
        x: (v >> 32) as i32,
        y: v as i32,
    }
}


/// Returns the left and right virtual-key codes for a modifier.
fn modifier_variants(vk: u16) -> Option<(u16, u16)> {
    match vk {
        0x10 => Some((0xA0, 0xA1)),
        0x11 => Some((0xA2, 0xA3)),
        0x12 => Some((0xA4, 0xA5)),
        _ => None,
    }
}

fn bind_key_matches(vk: u16, target: u16) -> bool {
    vk == target || modifier_variants(target).is_some_and(|(left, right)| vk == left || vk == right)
}

fn modifier_side(vk: u16, target: u16) -> Option<u8> {
    let (left, right) = modifier_variants(target)?;
    match vk {
        key if key == left => Some(1),
        key if key == right => Some(2),
        _ => None,
    }
}

fn physical_modifier_sides(target: u16) -> u8 {
    let Some((left, right)) = modifier_variants(target) else { return 0 };
    u8::from(PHYSICAL_KEYS[left as usize].load(Ordering::SeqCst))
        | (u8::from(PHYSICAL_KEYS[right as usize].load(Ordering::SeqCst)) << 1)
}

fn modifier_bit(vk: u16) -> u8 {
    match vk {
        0x10 | 0xA0 | 0xA1 => crate::config::MOD_SHIFT,
        0x11 | 0xA2 | 0xA3 => crate::config::MOD_CTRL,
        0x12 | 0xA4 | 0xA5 => crate::config::MOD_ALT,
        _ => 0,
    }
}

/// Returns the current Ctrl, Shift, and Alt modifier mask.
fn current_modifiers() -> u8 {
    let mut m = 0u8;
    // SAFETY: This call has no preconditions.
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        if (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0 {
            m |= crate::config::MOD_CTRL;
        }
        if (GetAsyncKeyState(0x10) as u16 & 0x8000) != 0 {
            m |= crate::config::MOD_SHIFT;
        }
        if (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0 {
            m |= crate::config::MOD_ALT;
        }
    }
    m
}

/// Returns true and stores one selected-text edge when a configured chord matches.
fn action_hotkey_hit(down: bool, vk: u16, mods: u8) -> bool {
    let Some(physical_key) = PHYSICAL_KEYS.get(vk as usize) else {
        return false;
    };
    let edge = physical_key.swap(down, Ordering::SeqCst) != down;
    if !edge {
        return false;
    }

    let mut state = CONFIGURED_BINDS.lock().unwrap_or_else(|e| e.into_inner());
    let ConfiguredBinds { binds, pending } = &mut *state;
    let held_lookup_mods: u8 = binds
        .iter()
        .filter(|b| {
            b.down
                && b.action == crate::config::BindAction::Lookup
                && matches!(b.mode, TriggerMode::HoldKey | TriggerMode::HoldShift)
        })
        .fold(0u8, |acc, b| acc | modifier_bit(b.vk) | b.modifiers.unwrap_or(0));
    let mut selected_text = false;
    if down {
        let mut winner: Option<(usize, bool)> = None;
        for (idx, bind) in binds.iter_mut().enumerate() {
            if !bind_key_matches(vk, bind.vk) {
                continue;
            }
            let side = modifier_side(vk, bind.vk);
            if let Some(side) = side {
                let already_held = bind.modifier_sides != 0;
                bind.modifier_sides |= side;
                if bind.down || already_held {
                    continue;
                }
            } else if bind.down {
                continue;
            }
            if bind.retired {
                continue;
            }
            if bind.action == crate::config::BindAction::AnkiAdd && !ADD_ARMED.load(Ordering::SeqCst) {
                continue;
            }
            let active_modifiers = mods & !modifier_bit(bind.vk);
            let mods_match = bind.modifiers.is_none_or(|expected| {
                active_modifiers == expected
                    || (bind.action == crate::config::BindAction::AnkiAdd
                        && (active_modifiers & !held_lookup_mods) == expected)
            });
            if !mods_match {
                continue;
            }
            let is_exact = bind.modifiers.is_some();
            if winner.is_none_or(|(_, best_exact)| is_exact && !best_exact) {
                winner = Some((idx, is_exact));
            }
        }
        if let Some((idx, _)) = winner {
            let bind = &mut binds[idx];
            bind.down = true;
            if bind.action == crate::config::BindAction::AnkiAdd {
                ADD_SWALLOWED_KEYS[vk as usize].store(true, Ordering::SeqCst);
            }
            pending.push_back(BindEvent {
                id: Arc::clone(&bind.id),
                action: bind.action,
                down: true,
            });
            selected_text = bind.action == crate::config::BindAction::SelectedText;
        }
    } else {
        for bind in binds {
            if !bind_key_matches(vk, bind.vk) {
                continue;
            }
            let side = modifier_side(vk, bind.vk);
            if let Some(side) = side {
                bind.modifier_sides &= !side;
                if bind.modifier_sides != 0 {
                    continue;
                }
            } else {
                bind.modifier_sides = 0;
            }
            if bind.down {
                bind.down = false;
                if bind.action == crate::config::BindAction::Lookup
                    && matches!(bind.mode, TriggerMode::HoldKey | TriggerMode::HoldShift)
                {
                    pending.push_back(BindEvent {
                        id: Arc::clone(&bind.id),
                        action: bind.action,
                        down: false,
                    });
                }
            }
        }
    }
    selected_text
}

fn add_key_swallowed(down: bool, vk: u16) -> bool {
    let Some(swallowed) = ADD_SWALLOWED_KEYS.get(vk as usize) else { return false };
    if down {
        swallowed.load(Ordering::SeqCst)
    } else {
        swallowed.swap(false, Ordering::SeqCst)
    }
}

/// The selection action consumes each key through release, even after a rebind.
fn selected_text_key(down: bool, vk: u16, eligible: bool, matched: bool) -> bool {
    if vk == 0 {
        return false;
    }
    let Some(swallowed) = SELECTED_TEXT_SWALLOWED_KEYS.get(vk as usize) else {
        return false;
    };
    if down {
        if swallowed.load(Ordering::SeqCst) {
            return true;
        }
        if !eligible || !matched {
            return false;
        }
        swallowed.store(true, Ordering::SeqCst);
        true
    } else {
        swallowed.swap(false, Ordering::SeqCst)
    }
}

fn own_foreground() -> bool {
    // SAFETY: These queries retain no window or process resource.
    unsafe {
        let window = GetForegroundWindow();
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        window.0.is_null() || process == GetCurrentProcessId()
    }
}

/// Returns whether the Region selector is active.
fn selection_active() -> bool {
    SELECTION_ACTIVE.load(Ordering::SeqCst)
}


/// Records one mouse move.
///
/// This path does not allocate, wait, or use I/O.
unsafe fn record_mouse_move(lparam: LPARAM) {
    // SAFETY: `mouse_hook_proc` calls this only when `code >= 0` and
    // `wparam == WM_MOUSEMOVE`. The `WH_MOUSE_LL` contract guarantees that
    // `lparam` points to a valid, aligned `MSLLHOOKSTRUCT` for this call.
    let data = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
    let p = PhysPoint {
        x: data.pt.x,
        y: data.pt.y,
    };

    if selection_active() {
        return;
    }

    let last = LAST_ACCEPTED.load(Ordering::SeqCst);
    let gate_open = last == NO_POINT || {
        let lp = unpack(last);
        (p.x as i64 - lp.x as i64).abs() > MOVEMENT_GATE_PX
            || (p.y as i64 - lp.y as i64).abs() > MOVEMENT_GATE_PX
    };
    if !gate_open {
        return;
    }
    let packed = pack(p);
    LAST_ACCEPTED.store(packed, Ordering::SeqCst);
    PENDING.store(packed, Ordering::SeqCst);
}

/// Tracks keyboard edges and dispatches configured binds.
///
/// It reads the event rather than current key state.
unsafe fn record_key_state(wparam: WPARAM, lparam: LPARAM) -> bool {
    // SAFETY: `keyboard_hook_proc` calls this only with `code >= 0`. Under
    // the `WH_KEYBOARD_LL` contract, `lparam` points to a live
    // `KBDLLHOOKSTRUCT` that the OS owns for the duration of this call.
    let vk = unsafe { (*(lparam.0 as *const KBDLLHOOKSTRUCT)).vkCode } as u16;
    let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    let escape = vk == VK_ESCAPE && !ESCAPE_DOWN.swap(down, Ordering::SeqCst) && down;
    if escape { ESCAPE_GENERATION.fetch_add(1, Ordering::SeqCst); }
    let selecting = selection_active();
    let search_fg = crate::ui::search_window::is_foreground();
    let mods = current_modifiers();
    if selecting || search_fg {
        if !down {
            let _ = action_hotkey_hit(false, vk, mods);
        }
        let swallow = selected_text_key(down, vk, false, false);
        let add_swallow = add_key_swallowed(down, vk);
        if selecting {
            discard_keyboard_actions();
        } else {
            cancel_keyboard_actions();
        }
        return swallow || add_swallow;
    }
    let own = own_foreground();
    let selected_text_hit = action_hotkey_hit(down, vk, mods);
    let swallow = selected_text_key(down, vk, !own, selected_text_hit);
    let add_swallow = add_key_swallowed(down, vk);
    if own {
        CONFIGURED_BINDS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .retain(|event| event.action != crate::config::BindAction::SelectedText);
    }
    if escape { PENDING_ESCAPE.store(true, Ordering::SeqCst); }
    if escape && BACK_ARMED.load(Ordering::SeqCst) {
        PENDING_BACK.store(true, Ordering::SeqCst);
    }
    swallow || add_swallow
}

pub fn clear_keyboard_actions() {
    discard_keyboard_actions();
}

pub fn cancel_keyboard_actions() {
    discard_keyboard_actions();
}

pub fn discard_keyboard_actions() {
    PENDING.store(NO_POINT, Ordering::SeqCst);
    PENDING_BACK.store(false, Ordering::SeqCst);
    PENDING_ESCAPE.store(false, Ordering::SeqCst);
    CONFIGURED_BINDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pending
        .retain(|event| event.action == crate::config::BindAction::Lookup && !event.down);
}

#[cfg(test)]
pub(crate) fn search_keyboard_test_guard() -> impl Sized {
    tests::keyboard_guard()
}


/// The pump checks actual rectangles because arming can lag cursor motion.
fn record_outside_click(point: PhysPoint) {
    if OUTSIDE_WATCH.load(Ordering::SeqCst) {
        PENDING_OUTSIDE.store(pack(point), Ordering::SeqCst);
    }
}

/// Returns the button bit for one message.
/// `mouse_data_high` names the X button.
fn outside_button_bit(message: u32, mouse_data_high: u32) -> u8 {
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONUP => 1,
        WM_RBUTTONDOWN | WM_RBUTTONUP => 2,
        WM_MBUTTONDOWN | WM_MBUTTONUP => 4,
        WM_XBUTTONDOWN | WM_XBUTTONUP if mouse_data_high == 2 => 16,
        WM_XBUTTONDOWN | WM_XBUTTONUP => 8,
        _ => 0,
    }
}

/// Records an outside press. Returns `true`
/// when the hook must consume it.
fn outside_press(bit: u8, point: PhysPoint) -> bool {
    record_outside_click(point);
    if bit != 0 && OUTSIDE_WATCH.load(Ordering::SeqCst) && OUTSIDE_SWALLOW.load(Ordering::SeqCst) {
        SWALLOWED_BUTTONS.fetch_or(bit, Ordering::SeqCst);
        true
    } else {
        SWALLOWED_BUTTONS.fetch_and(!bit, Ordering::SeqCst);
        false
    }
}

/// Returns `true` for the release of a
/// consumed outside press.
fn outside_release(bit: u8) -> bool {
    bit != 0 && SWALLOWED_BUTTONS.fetch_and(!bit, Ordering::SeqCst) & bit != 0
}

/// Records an unarmed press from a hook event.
/// Returns `true` when the hook must consume it.
unsafe fn outside_press_from_lparam(message: u32, lparam: LPARAM) -> bool {
    // SAFETY: `mouse_hook_proc` calls this only when `code >= 0` and
    // the message is a button-down edge. The `WH_MOUSE_LL` contract
    // guarantees a valid, aligned `MSLLHOOKSTRUCT` for this call.
    let data = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
    let bit = outside_button_bit(message, data.mouseData >> 16);
    outside_press(bit, PhysPoint { x: data.pt.x, y: data.pt.y })
}

/// Returns `true` when a hook release event
/// belongs to a consumed outside press.
unsafe fn outside_release_from_lparam(message: u32, lparam: LPARAM) -> bool {
    if SWALLOWED_BUTTONS.load(Ordering::SeqCst) == 0 {
        return false;
    }
    // SAFETY: `mouse_hook_proc` calls this only when `code >= 0` and
    // the message is a button-up edge. The `WH_MOUSE_LL` contract
    // guarantees a valid, aligned `MSLLHOOKSTRUCT` for this call.
    let data = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
    outside_release(outside_button_bit(message, data.mouseData >> 16))
}

/// Handles `WH_MOUSE_LL` events.
///
/// An outside Press-mode click reaches the next hook because it belongs to
/// another window. Chibipop only adds a hide action.
/// [`OUTSIDE_SWALLOW`] consumes it instead.
unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let message = wparam.0 as u32;
        match message {
            // Consume the release of a consumed
            // outside press before arming checks.
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP
                if catch_unwind(|| unsafe { outside_release_from_lparam(message, lparam) })
                    .unwrap_or(false) =>
            {
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                let _ = catch_unwind(|| unsafe { record_mouse_move(lparam) });
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
                if OUTSIDE_WATCH.load(Ordering::SeqCst) =>
            {
                if catch_unwind(|| unsafe { outside_press_from_lparam(message, lparam) })
                    .unwrap_or(false)
                {
                    return LRESULT(1);
                }
            }
            _ => {}
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Handles `WH_KEYBOARD_LL` events.
unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && catch_unwind(|| unsafe { record_key_state(wparam, lparam) }).unwrap_or(false) {
        return LRESULT(1);
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Owns the installed Win32 hooks.
struct InstalledHooks {
    mouse: HHOOK,
    keyboard: HHOOK,
}

enum HookStartup {
    QueueReady(u32),
    Installed(Result<()>),
}

impl InstalledHooks {
    /// Installs both hooks. On error, it removes the first hook before it returns.
    fn install() -> Result<InstalledHooks> {
        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(None)
                .context("GetModuleHandleW(None)")?
                .into();

            let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), Some(hinstance), 0)
                .context(
                "SetWindowsHookExW(WH_MOUSE_LL) failed - the mouse hook did not install",
            )?;

            let keyboard = match SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(keyboard_hook_proc),
                Some(hinstance),
                0,
            ) {
                Ok(h) => h,
                Err(e) => {
                    let _ = UnhookWindowsHookEx(mouse);
                    return Err(e).context(
                        "SetWindowsHookExW(WH_KEYBOARD_LL) failed - the keyboard hook did not install",
                    );
                }
            };

            Ok(InstalledHooks { mouse, keyboard })
        }
    }
}

impl Drop for InstalledHooks {
    /// Tries to remove both hooks and ignores removal errors.
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWindowsHookEx(self.mouse);
            let _ = UnhookWindowsHookEx(self.keyboard);
        }
    }
}

/// Controls the hook message thread.
pub struct Hooks {
    thread_id: u32,
    worker: Option<thread::JoinHandle<()>>,
}

impl Hooks {
    /// Starts the hook message thread.
    pub fn install() -> Result<Hooks> {
        let (startup_tx, startup_rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("chibipop-hooks".to_string())
            .spawn(move || run_hook_thread(startup_tx))
            .context("spawning the low-level input hook thread")?;

        let thread_id = match startup_rx.recv_timeout(HOOK_STARTUP_TIMEOUT) {
            Ok(HookStartup::QueueReady(thread_id)) => thread_id,
            Ok(HookStartup::Installed(_)) => {
                let _ = worker.join();
                return Err(anyhow!(
                    "the low-level input hook thread reported startup out of order"
                ));
            }
            Err(RecvTimeoutError::Timeout) => {
                return Err(anyhow!(
                    "the low-level input hook thread did not create a message queue in time"
                ));
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = worker.join();
                return Err(anyhow!(
                    "the low-level input hook thread exited before startup completed"
                ));
            }
        };

        match startup_rx.recv_timeout(HOOK_STARTUP_TIMEOUT) {
            Ok(HookStartup::Installed(Ok(()))) => Ok(Hooks {
                thread_id,
                worker: Some(worker),
            }),
            Ok(HookStartup::Installed(Err(e))) => {
                let _ = worker.join();
                Err(e)
            }
            Ok(HookStartup::QueueReady(_)) => {
                if stop_hook_thread(thread_id) {
                    let _ = worker.join();
                }
                Err(anyhow!(
                    "the low-level input hook thread reported message queue readiness twice"
                ))
            }
            Err(RecvTimeoutError::Timeout) => {
                stop_hook_thread(thread_id);
                Err(anyhow!(
                    "the low-level input hook thread did not install hooks in time"
                ))
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = worker.join();
                Err(anyhow!(
                    "the low-level input hook thread exited before installing hooks"
                ))
            }
        }
    }

    /// Watches outside button presses while a Press-mode popup is visible.
    ///
    /// The observer never swallows the click because an outside click in Press
    /// mode is the user's click on another window. Chibipop only adds a hide.
    pub fn set_outside_watch(watch: bool) {
        OUTSIDE_WATCH.store(watch, Ordering::SeqCst);
        if !watch {
            PENDING_OUTSIDE.store(NO_POINT, Ordering::SeqCst);
        }
    }

    /// Consumes a watched outside press and its
    /// release.
    pub fn set_outside_swallow(swallow: bool) {
        OUTSIDE_SWALLOW.store(swallow, Ordering::SeqCst);
    }

    /// Takes one observed outside button press.
    pub fn take_outside_click() -> Option<PhysPoint> {
        let v = PENDING_OUTSIDE.swap(NO_POINT, Ordering::SeqCst);
        (v != NO_POINT).then(|| unpack(v))
    }

    /// Takes the stored candidate point.
    ///
    /// The atomic swap returns it at most once.
    pub fn take_pending() -> Option<PhysPoint> {
        let v = PENDING.swap(NO_POINT, Ordering::SeqCst);
        if v == NO_POINT {
            None
        } else {
            Some(unpack(v))
        }
    }

    /// Arms or disarms configured Anki-add keys.
    pub fn set_add_armed(armed: bool) {
        if ADD_ARMED.swap(armed, Ordering::SeqCst) != armed {
            eprintln!("chibipop: action=set_add_armed armed={armed}");
        }
    }

    /// Arms or disarms Back for the Escape key.
    pub fn set_back_armed(armed: bool) {
        if BACK_ARMED.swap(armed, Ordering::SeqCst) != armed {
            eprintln!("chibipop: action=set_back_armed armed={armed}");
        }
    }

    /// Takes one stored Back action.
    pub fn take_back() -> bool {
        PENDING_BACK.swap(false, Ordering::SeqCst)
    }

    pub fn take_escape() -> bool {
        PENDING_ESCAPE.swap(false, Ordering::SeqCst)
    }

    /// Uses a polled fallback for the movement gate.
    pub fn poll_gate(p: PhysPoint) -> bool {
        let last = LAST_ACCEPTED.load(Ordering::SeqCst);
        let open = last == NO_POINT || {
            let lp = unpack(last);
            (p.x as i64 - lp.x as i64).abs() > MOVEMENT_GATE_PX
                || (p.y as i64 - lp.y as i64).abs() > MOVEMENT_GATE_PX
        };
        if open {
            let packed = pack(p);
            LAST_ACCEPTED.store(packed, Ordering::SeqCst);
        }
        open
    }

    /// Replaces the Windows chord table, drops queued activations, and keeps queued lookup releases.
    pub fn set_configured_binds(binds: &[crate::config::Bind]) {
        let mut state = CONFIGURED_BINDS.lock().unwrap_or_else(|e| e.into_inner());
        let mut held: Vec<_> = state
            .binds
            .drain(..)
            .filter(|bind| {
                bind.down
                    && bind.action == crate::config::BindAction::Lookup
                    && matches!(bind.mode, TriggerMode::HoldKey | TriggerMode::HoldShift)
            })
            .collect();
        state
            .pending
            .retain(|edge| edge.action == crate::config::BindAction::Lookup && !edge.down);
        state.pending.reserve(binds.len().saturating_mul(2));
        state.binds.reserve(binds.len() + held.len());
        for bind in binds.iter().filter(|bind| bind.enabled) {
            let Some((vk, modifiers)) = bind.windows_key() else {
                continue;
            };
            if vk == 0 || vk >= PHYSICAL_KEYS.len() as u16 {
                continue;
            }
            let carried = held.iter().position(|old| {
                old.id.as_ref() == bind.id
                    && old.action == bind.action
                    && old.mode == bind.mode
                    && old.vk == vk
                    && old.modifiers == modifiers
            });
            let (down, modifier_sides) = carried
                .map(|index| {
                    let old = held.swap_remove(index);
                    (old.down, old.modifier_sides)
                })
                .unwrap_or_else(|| (false, physical_modifier_sides(vk)));
            state.binds.push(HookBind {
                id: Arc::from(bind.id.as_str()),
                action: bind.action,
                mode: bind.mode,
                vk,
                modifiers,
                down,
                modifier_sides,
                retired: false,
            });
        }
        for mut bind in held {
            bind.retired = true;
            state.binds.push(bind);
        }
    }

    /// Takes all configured action edges in callback order.
    pub fn take_configured_binds() -> Vec<BindEvent> {
        CONFIGURED_BINDS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .drain(..)
            .collect()
    }

    /// Sets the Region selector state.
    pub fn set_selection_active(active: bool) {
        SELECTION_ACTIVE.store(active, Ordering::SeqCst);
    }
}

impl Drop for Hooks {
    /// Stops the hook message thread.
    fn drop(&mut self) {
        BACK_ARMED.store(false, Ordering::SeqCst);
        let posted = stop_hook_thread(self.thread_id);
        if let Some(worker) = self.worker.take() {
            if posted && worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}

fn stop_hook_thread(thread_id: u32) -> bool {
    unsafe { PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0)).is_ok() }
}

fn run_hook_thread(startup_tx: mpsc::Sender<HookStartup>) {
    let thread_id = unsafe { GetCurrentThreadId() };
    let mut msg = MSG::default();
    unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    }
    if startup_tx.send(HookStartup::QueueReady(thread_id)).is_err() {
        return;
    }

    let hooks = match InstalledHooks::install() {
        Ok(hooks) => hooks,
        Err(e) => {
            let _ = startup_tx.send(HookStartup::Installed(Err(e)));
            return;
        }
    };
    if startup_tx.send(HookStartup::Installed(Ok(()))).is_err() {
        return;
    }

    loop {
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            break;
        }
    }
    drop(hooks);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests share the outside-click state.
    static POINTER_STATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn pointer_guard() -> std::sync::MutexGuard<'static, ()> {
        POINTER_STATE.lock().unwrap_or_else(|e| e.into_inner())
    }

    static KEYBOARD_STATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub(super) fn keyboard_guard() -> std::sync::MutexGuard<'static, ()> {
        let guard = KEYBOARD_STATE.lock().unwrap_or_else(|e| e.into_inner());
        for key in &PHYSICAL_KEYS {
            key.store(false, Ordering::SeqCst);
        }
        for key in &SELECTED_TEXT_SWALLOWED_KEYS {
            key.store(false, Ordering::SeqCst);
        }
        ESCAPE_DOWN.store(false, Ordering::SeqCst);
        BACK_ARMED.store(false, Ordering::SeqCst);
        ADD_ARMED.store(false, Ordering::SeqCst);
        for key in &ADD_SWALLOWED_KEYS {
            key.store(false, Ordering::SeqCst);
        }
        SELECTION_ACTIVE.store(false, Ordering::SeqCst);
        clear_keyboard_actions();
        let mut state = CONFIGURED_BINDS.lock().unwrap_or_else(|e| e.into_inner());
        state.binds.clear();
        state.pending.clear();
        drop(state);
        guard
    }

    #[test]
    fn outside_swallow_consumes_the_press_and_its_release() {
        let _g = pointer_guard();
        SWALLOWED_BUTTONS.store(0, Ordering::SeqCst);
        let point = PhysPoint { x: 10, y: 20 };
        let left = outside_button_bit(WM_LBUTTONDOWN, 0);

        Hooks::set_outside_swallow(false);
        Hooks::set_outside_watch(true);
        assert!(!outside_press(left, point), "the default passes the click on");
        assert_eq!(Some(point), Hooks::take_outside_click());
        assert!(!outside_release(outside_button_bit(WM_LBUTTONUP, 0)));

        Hooks::set_outside_swallow(true);
        assert!(outside_press(left, point));
        assert_eq!(Some(point), Hooks::take_outside_click());
        Hooks::set_outside_watch(false);
        Hooks::set_outside_swallow(false);
        assert!(!outside_release(outside_button_bit(WM_RBUTTONUP, 0)), "another button passes");
        assert!(outside_release(outside_button_bit(WM_LBUTTONUP, 0)));
        assert!(!outside_release(outside_button_bit(WM_LBUTTONUP, 0)), "one release only");

        Hooks::set_outside_swallow(true);
        assert!(!outside_press(left, point), "no watch, no swallow");
        assert_eq!(None, Hooks::take_outside_click());

        assert_ne!(outside_button_bit(WM_XBUTTONDOWN, 1), outside_button_bit(WM_XBUTTONDOWN, 2));
        assert_eq!(outside_button_bit(WM_XBUTTONDOWN, 2), outside_button_bit(WM_XBUTTONUP, 2));
        Hooks::set_outside_swallow(false);
        SWALLOWED_BUTTONS.store(0, Ordering::SeqCst);
    }

    fn configured_bind(
        id: &str,
        action: crate::config::BindAction,
        chord: &str,
        mode: TriggerMode,
    ) -> crate::config::Bind {
        let mut bind = crate::config::Bind::new(id.to_string(), action);
        bind.windows = chord.to_string();
        bind.mode = mode;
        bind
    }
    #[test]
    fn a_held_lookup_modifier_stays_owned_until_both_sides_are_up() {
        let _guard = keyboard_guard();
        let bind = configured_bind(
            "lookup-control",
            crate::config::BindAction::Lookup,
            "Ctrl",
            TriggerMode::HoldKey,
        );
        Hooks::set_configured_binds(std::slice::from_ref(&bind));

        assert!(!action_hotkey_hit(true, 0xA2, 0));
        assert_eq!(
            vec![BindEvent { id: Arc::from("lookup-control"), action: crate::config::BindAction::Lookup, down: true }],
            Hooks::take_configured_binds(),
        );
        assert!(!action_hotkey_hit(true, 0xA3, crate::config::MOD_CTRL));
        assert!(Hooks::take_configured_binds().is_empty());
        assert!(!action_hotkey_hit(false, 0xA2, crate::config::MOD_CTRL));
        assert!(Hooks::take_configured_binds().is_empty());
        assert!(!action_hotkey_hit(false, 0xA3, crate::config::MOD_CTRL));
        assert_eq!(
            vec![BindEvent { id: Arc::from("lookup-control"), action: crate::config::BindAction::Lookup, down: false }],
            Hooks::take_configured_binds(),
        );
    }

    #[test]
    fn configured_binds_are_dynamic_and_fire_once_per_physical_press() {
        let _guard = keyboard_guard();
        PHYSICAL_KEYS[0x53].store(false, Ordering::SeqCst);
        let mut binds: Vec<_> = (0..12)
            .map(|index| configured_bind(
                &format!("bind-{index}"),
                crate::config::BindAction::Search,
                "",
                TriggerMode::Press,
            ))
            .collect();
        binds[11].windows = "Ctrl+S".into();
        Hooks::set_configured_binds(&binds);

        assert!(!action_hotkey_hit(true, 0x53, 0));
        assert!(Hooks::take_configured_binds().is_empty());
        assert!(!action_hotkey_hit(false, 0x53, 0));
        assert!(!action_hotkey_hit(
            true,
            0x53,
            crate::config::MOD_CTRL | crate::config::MOD_SHIFT,
        ));
        assert!(Hooks::take_configured_binds().is_empty());
        assert!(!action_hotkey_hit(false, 0x53, 0));
        assert!(!action_hotkey_hit(true, 0x53, crate::config::MOD_CTRL));
        assert_eq!(
            vec![BindEvent {
                id: Arc::from("bind-11"),
                action: crate::config::BindAction::Search,
                down: true,
            }],
            Hooks::take_configured_binds(),
        );
        assert!(!action_hotkey_hit(true, 0x53, crate::config::MOD_CTRL));
        assert!(Hooks::take_configured_binds().is_empty());
        assert!(!action_hotkey_hit(false, 0x53, 0));
        assert!(!action_hotkey_hit(true, 0x53, crate::config::MOD_CTRL));
        assert_eq!(1, Hooks::take_configured_binds().len());

        Hooks::set_configured_binds(&[]);
        PHYSICAL_KEYS[0x53].store(false, Ordering::SeqCst);
    }

    #[test]
    fn anki_add_keys_pass_through_unarmed_and_stay_consumed_through_release() {
        let _guard = keyboard_guard();
        let bind = configured_bind(
            "anki-add",
            crate::config::BindAction::AnkiAdd,
            "A",
            TriggerMode::Press,
        );
        Hooks::set_configured_binds(std::slice::from_ref(&bind));

        Hooks::set_add_armed(false);
        assert!(!action_hotkey_hit(true, 0x41, 0));
        assert!(!add_key_swallowed(true, 0x41));
        assert!(Hooks::take_configured_binds().is_empty());
        assert!(!action_hotkey_hit(false, 0x41, 0));
        assert!(!add_key_swallowed(false, 0x41));

        Hooks::set_add_armed(true);
        assert!(!action_hotkey_hit(true, 0x41, 0));
        assert!(add_key_swallowed(true, 0x41));
        assert!(!action_hotkey_hit(true, 0x41, 0));
        assert!(add_key_swallowed(true, 0x41));
        Hooks::set_add_armed(false);
        assert!(!action_hotkey_hit(false, 0x41, 0));
        assert!(add_key_swallowed(false, 0x41));
        assert!(!add_key_swallowed(false, 0x41));
        assert_eq!(
            vec![BindEvent { id: Arc::from("anki-add"), action: crate::config::BindAction::AnkiAdd, down: true }],
            Hooks::take_configured_binds(),
        );
        Hooks::set_configured_binds(&[]);
    }

    #[test]
    fn lookup_hold_release_survives_rebind_and_keeps_its_identity() {
        let _guard = keyboard_guard();
        PHYSICAL_KEYS[0x75].store(false, Ordering::SeqCst);
        let bind = configured_bind(
            "lookup-old",
            crate::config::BindAction::Lookup,
            "F6",
            TriggerMode::HoldKey,
        );
        Hooks::set_configured_binds(std::slice::from_ref(&bind));
        assert!(!action_hotkey_hit(true, 0x75, 0));
        assert_eq!(
            vec![BindEvent {
                id: Arc::from("lookup-old"),
                action: crate::config::BindAction::Lookup,
                down: true,
            }],
            Hooks::take_configured_binds(),
        );

        Hooks::set_configured_binds(&[]);
        assert!(!action_hotkey_hit(false, 0x75, 0));
        assert_eq!(
            vec![BindEvent {
                id: Arc::from("lookup-old"),
                action: crate::config::BindAction::Lookup,
                down: false,
            }],
            Hooks::take_configured_binds(),
        );
        assert!(!action_hotkey_hit(true, 0x75, 0), "a retired bind cannot activate again");
        assert!(Hooks::take_configured_binds().is_empty());
        Hooks::set_configured_binds(&[]);
        PHYSICAL_KEYS[0x75].store(false, Ordering::SeqCst);
    }

    #[test]
    fn bind_replacement_keeps_queued_lookup_release_and_drops_queued_activation() {
        let _guard = keyboard_guard();
        PHYSICAL_KEYS[0x75].store(false, Ordering::SeqCst);
        PHYSICAL_KEYS[0x76].store(false, Ordering::SeqCst);
        let lookup = configured_bind(
            "lookup",
            crate::config::BindAction::Lookup,
            "F6",
            TriggerMode::HoldKey,
        );
        let search = configured_bind(
            "search",
            crate::config::BindAction::Search,
            "F7",
            TriggerMode::Press,
        );
        Hooks::set_configured_binds(&[lookup, search]);
        assert!(!action_hotkey_hit(true, 0x75, 0));
        assert_eq!(
            vec![BindEvent {
                id: Arc::from("lookup"),
                action: crate::config::BindAction::Lookup,
                down: true,
            }],
            Hooks::take_configured_binds(),
        );

        assert!(!action_hotkey_hit(false, 0x75, 0));
        assert!(!action_hotkey_hit(true, 0x76, 0));
        Hooks::set_configured_binds(&[]);
        assert_eq!(
            vec![BindEvent {
                id: Arc::from("lookup"),
                action: crate::config::BindAction::Lookup,
                down: false,
            }],
            Hooks::take_configured_binds(),
        );
        PHYSICAL_KEYS[0x75].store(false, Ordering::SeqCst);
        PHYSICAL_KEYS[0x76].store(false, Ordering::SeqCst);
    }

    #[test]
    fn a_held_key_does_not_retrigger_after_bind_table_replacement() {
        let _guard = keyboard_guard();
        PHYSICAL_KEYS[0x74].store(false, Ordering::SeqCst);
        let bind = configured_bind(
            "search",
            crate::config::BindAction::Search,
            "F5",
            TriggerMode::Press,
        );
        Hooks::set_configured_binds(std::slice::from_ref(&bind));
        assert!(!action_hotkey_hit(true, 0x74, 0));
        assert_eq!(1, Hooks::take_configured_binds().len());

        Hooks::set_configured_binds(std::slice::from_ref(&bind));
        assert!(!action_hotkey_hit(true, 0x74, 0));
        assert!(Hooks::take_configured_binds().is_empty());
        assert!(!action_hotkey_hit(false, 0x74, 0));
        assert!(!action_hotkey_hit(true, 0x74, 0));
        assert_eq!(1, Hooks::take_configured_binds().len());

        Hooks::set_configured_binds(&[]);
        PHYSICAL_KEYS[0x74].store(false, Ordering::SeqCst);
    }

    #[test]
    fn selected_text_consumes_repeats_and_release_after_rebinding() {
        let _guard = keyboard_guard();
        let bind = configured_bind(
            "selected",
            crate::config::BindAction::SelectedText,
            "Ctrl+G",
            TriggerMode::Press,
        );
        Hooks::set_configured_binds(std::slice::from_ref(&bind));

        let matched = action_hotkey_hit(true, 0x47, crate::config::MOD_CTRL);
        assert!(selected_text_key(true, 0x47, true, matched));
        assert!(selected_text_key(true, 0x47, false, false));
        Hooks::set_configured_binds(&[]);
        assert!(Hooks::take_configured_binds().is_empty());
        assert!(!action_hotkey_hit(false, 0x47, 0));
        assert!(selected_text_key(false, 0x47, false, false));
        assert!(!selected_text_key(false, 0x47, false, false));

        PHYSICAL_KEYS[0x47].store(false, Ordering::SeqCst);
    }

    // ---- back (Escape) ----


    #[test]
    fn cancellation_blocks_action_repeats_until_release() {
        let _guard = search_keyboard_test_guard();
        PHYSICAL_KEYS[0x79].store(false, Ordering::SeqCst);
        let bind = configured_bind(
            "repeat",
            crate::config::BindAction::Search,
            "F10",
            TriggerMode::Press,
        );
        Hooks::set_configured_binds(std::slice::from_ref(&bind));
        assert!(!action_hotkey_hit(true, 0x79, 0));
        assert_eq!(1, Hooks::take_configured_binds().len());
        cancel_keyboard_actions();
        assert!(!action_hotkey_hit(true, 0x79, 0));
        assert!(Hooks::take_configured_binds().is_empty());
        assert!(!action_hotkey_hit(false, 0x79, 0));
        assert!(!action_hotkey_hit(true, 0x79, 0));
        assert_eq!(1, Hooks::take_configured_binds().len());
        Hooks::set_configured_binds(&[]);
        clear_keyboard_actions();
        PHYSICAL_KEYS[0x79].store(false, Ordering::SeqCst);
    }

    #[test]
    fn back_fires_on_escape_when_armed() {
        let _g = keyboard_guard();
        Hooks::set_back_armed(true);
        let _ = Hooks::take_back();

        let data = KBDLLHOOKSTRUCT {
            vkCode: VK_ESCAPE as u32,
            ..Default::default()
        };
        let lparam = LPARAM(&data as *const KBDLLHOOKSTRUCT as isize);
        // SAFETY: The test keeps a valid keyboard payload alive for the callback.
        unsafe { record_key_state(WPARAM(WM_KEYDOWN as usize), lparam) };

        assert!(Hooks::take_back());
        assert!(!Hooks::take_back());
        Hooks::set_back_armed(false);
    }

    #[test]
    fn anki_add_hotkey_matches_while_hold_lookup_modifier_is_down() {
        let _guard = keyboard_guard();
        PHYSICAL_KEYS[0xA0].store(false, Ordering::SeqCst);
        PHYSICAL_KEYS[0x45].store(false, Ordering::SeqCst);
        let lookup = configured_bind(
            "lookup-shift",
            crate::config::BindAction::Lookup,
            "Shift",
            TriggerMode::HoldKey,
        );
        let add = configured_bind(
            "anki-add",
            crate::config::BindAction::AnkiAdd,
            "E",
            TriggerMode::Press,
        );
        Hooks::set_configured_binds(&[lookup, add]);
        Hooks::set_add_armed(true);

        assert!(!action_hotkey_hit(true, 0xA0, crate::config::MOD_SHIFT));
        let _ = Hooks::take_configured_binds();

        assert!(!action_hotkey_hit(true, 0x45, crate::config::MOD_SHIFT));
        assert!(add_key_swallowed(true, 0x45));
        assert_eq!(
            vec![BindEvent {
                id: Arc::from("anki-add"),
                action: crate::config::BindAction::AnkiAdd,
                down: true,
            }],
            Hooks::take_configured_binds(),
        );

        let _ = Hooks::take_configured_binds();
        assert!(!action_hotkey_hit(false, 0x45, crate::config::MOD_SHIFT));
        assert!(add_key_swallowed(false, 0x45));
        assert!(!action_hotkey_hit(false, 0xA0, 0));
        Hooks::set_add_armed(false);
        Hooks::set_configured_binds(&[]);
        PHYSICAL_KEYS[0xA0].store(false, Ordering::SeqCst);
        PHYSICAL_KEYS[0x45].store(false, Ordering::SeqCst);
    }

    #[test]
    fn hold_shift_releases_and_carries_over() {
        let _guard = keyboard_guard();
        PHYSICAL_KEYS[0xA0].store(false, Ordering::SeqCst);
        let bind = configured_bind(
            "hold-shift",
            crate::config::BindAction::Lookup,
            "Shift",
            TriggerMode::HoldShift,
        );
        Hooks::set_configured_binds(std::slice::from_ref(&bind));
        assert!(!action_hotkey_hit(true, 0xA0, crate::config::MOD_SHIFT));
        assert_eq!(
            Hooks::take_configured_binds(),
            vec![BindEvent {
                id: Arc::from("hold-shift"),
                action: crate::config::BindAction::Lookup,
                down: true,
            }],
        );
        Hooks::set_configured_binds(std::slice::from_ref(&bind));
        assert!(!action_hotkey_hit(false, 0xA0, 0));
        assert_eq!(
            Hooks::take_configured_binds(),
            vec![BindEvent {
                id: Arc::from("hold-shift"),
                action: crate::config::BindAction::Lookup,
                down: false,
            }],
        );
        Hooks::set_configured_binds(&[]);
        PHYSICAL_KEYS[0xA0].store(false, Ordering::SeqCst);
    }

    #[test]
    fn exact_chord_beats_wildcard_bind() {
        let _guard = keyboard_guard();
        PHYSICAL_KEYS[0x41].store(false, Ordering::SeqCst);
        let bare = configured_bind(
            "bare-a",
            crate::config::BindAction::Lookup,
            "A",
            TriggerMode::HoldKey,
        );
        let exact = configured_bind(
            "ctrl-a",
            crate::config::BindAction::Search,
            "Ctrl+A",
            TriggerMode::Press,
        );
        Hooks::set_configured_binds(&[bare, exact]);
        assert!(!action_hotkey_hit(true, 0x41, crate::config::MOD_CTRL));
        assert_eq!(
            Hooks::take_configured_binds(),
            vec![BindEvent {
                id: Arc::from("ctrl-a"),
                action: crate::config::BindAction::Search,
                down: true,
            }],
        );
        assert!(!action_hotkey_hit(false, 0x41, crate::config::MOD_CTRL));
        Hooks::set_configured_binds(&[]);
        PHYSICAL_KEYS[0x41].store(false, Ordering::SeqCst);
    }
}

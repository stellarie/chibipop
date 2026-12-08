//! Provides a cross-process lock for a library Apply.

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::thread;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

/// Named mutex for single-instance daemon enforcement.
pub const DAEMON_MUTEX_NAME: &str = r"Local\chibipop-daemon";

/// Environment variable set during intentional restarts.
pub const RESTARTING_ENV: &str = "CHIBIPOP_RESTARTING";

const RESTART_ATTEMPTS: usize = 20;
const RESTART_BACKOFF: Duration = Duration::from_millis(100);

/// Holds the single-instance mutex for the daemon.
pub struct DaemonLock(HANDLE);

impl DaemonLock {
    /// Claims the daemon mutex, retrying on restart.
    pub fn acquire() -> Result<Option<DaemonLock>> {
        if std::env::var_os(RESTARTING_ENV).is_some() {
            for attempt in 0..RESTART_ATTEMPTS {
                if let Some(lock) = Self::acquire_named(DAEMON_MUTEX_NAME)? {
                    return Ok(Some(lock));
                }
                if attempt + 1 < RESTART_ATTEMPTS {
                    thread::sleep(RESTART_BACKOFF);
                }
            }
            return Ok(None);
        }
        Self::acquire_named(DAEMON_MUTEX_NAME)
    }

    /// Claims a named mutex, returning `None` if taken.
    pub fn acquire_named(name: &str) -> Result<Option<DaemonLock>> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 buffer. It stays alive for
        // this call, and `CreateMutexW` reads only through this pointer. The
        // null security descriptor selects the default. This struct owns the
        // returned handle and closes it exactly once in `Drop`.
        let handle = unsafe { CreateMutexW(None, true, PCWSTR(wide.as_ptr())) }
            .context("CreateMutexW for the daemon lock")?;
        // SAFETY: This FFI call has no preconditions. It reads this thread's
        // own last-error value that the call before it set.
        let taken = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if taken {
            // SAFETY: `CreateMutexW` returned `handle` immediately before this
            // block. This struct has not stored the handle. This block closes
            // it once, so no double free occurs.
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Ok(None);
        }
        Ok(Some(DaemonLock(handle)))
    }
}

impl Drop for DaemonLock {
    fn drop(&mut self) {
        // SAFETY: `acquire_named` received `self.0` from `CreateMutexW`. This
        // struct owns the handle alone. `Drop` runs once and closes the handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Signals a running daemon to open Settings.
pub fn signal_running_instance() -> bool {
    let wide: Vec<u16> = crate::ui::tray::TRAY_OWNER_CLASS
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer that stays alive for
    // `FindWindowW`. Passing `None` for the window name matches any title.
    let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR(wide.as_ptr()), None) }) else {
        return false;
    };
    if hwnd.0.is_null() {
        return false;
    }
    // SAFETY: `hwnd` is a non-null window handle returned by `FindWindowW`.
    // `PostMessageW` posts an asynchronous message with plain integer params.
    unsafe {
        let _ = PostMessageW(
            Some(hwnd),
            crate::ui::tray::WM_ACTIVATE_INSTANCE,
            WPARAM(0),
            LPARAM(0),
        );
    }
    true
}

/// Holds the library lock for one complete Apply.
pub struct LibraryLock(HANDLE);

impl LibraryLock {
    /// Claims the lock for `dir`, or returns an error.
    pub fn acquire(dir: &Path) -> Result<LibraryLock> {
        let name: Vec<u16> = name_for(dir).encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `name` is a NUL-terminated UTF-16 buffer. It stays alive for
        // this call, and `CreateMutexW` reads only through this pointer. The
        // null security descriptor selects the default. This struct owns the
        // returned handle and closes it exactly once in `Drop`.
        let handle = unsafe { CreateMutexW(None, true, PCWSTR(name.as_ptr())) }
            .context("CreateMutexW for the library lock")?;
        // SAFETY: This FFI call has no preconditions. It reads this thread's
        // own last-error value that the call before it set.
        let taken = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if taken {
            // SAFETY: `CreateMutexW` returned `handle` immediately before this
            // block. This struct has not stored the handle. This block closes
            // it once, so no double free occurs.
            unsafe {
                let _ = CloseHandle(handle);
            }
            bail!("another chibipop is changing your dictionaries - close it and try again");
        }
        Ok(LibraryLock(handle))
    }
}

impl Drop for LibraryLock {
    fn drop(&mut self) {
        // SAFETY: `acquire` received `self.0` from `CreateMutexW`. This struct
        // owns the handle alone. `Drop` runs once and closes the handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Makes one lock name for each library folder.
fn name_for(dir: &Path) -> String {
    format!("chibipop-library-{:016x}", fnv1a(&dir.to_string_lossy().to_lowercase()))
}

/// Computes a 64-bit FNV-1a value.
///
/// The result stays stable across builds.
fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_library_folders_do_not_share_a_lock() {
        assert_ne!(name_for(Path::new(r"C:\a\library")), name_for(Path::new(r"C:\b\library")));
    }

    /// Refuses a second lock and does not queue it.
    #[test]
    fn a_second_lock_on_one_folder_is_refused_and_freed_by_dropping_the_first() {
        let dir = std::env::temp_dir().join(format!("chibipop_lock_{}", std::process::id()));
        let first = LibraryLock::acquire(&dir).unwrap();
        assert!(LibraryLock::acquire(&dir).is_err());
        drop(first);
        assert!(LibraryLock::acquire(&dir).is_ok());
    }

    #[test]
    fn daemon_lock_refuses_second_instance_and_reacquires_after_drop() {
        let name = format!(r"Local\chibipop-daemon-test-{}", std::process::id());
        let first = DaemonLock::acquire_named(&name).unwrap();
        assert!(first.is_some());
        let second = DaemonLock::acquire_named(&name).unwrap();
        assert!(second.is_none());
        drop(first);
        let third = DaemonLock::acquire_named(&name).unwrap();
        assert!(third.is_some());
    }
}

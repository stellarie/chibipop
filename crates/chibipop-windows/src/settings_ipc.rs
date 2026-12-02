//! Windows Named Pipe IPC server and settings child manager.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, LPARAM, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, PIPE_READMODE_BYTE,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;

/// Messages received from the settings window.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientToDaemon {
    Hello,
    ReloadConfig,
    ReloadDictionary,
    ClearLookupCache,
    OpenSearch { mode: String, profile_id: String },
    RestartApp,
    QuitApp,
}

/// Messages sent to the settings window.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonToClient {
    Ack {
        ok: bool,
        message: String,
    },
    RuntimeStatus {
        scanning: String,
        ocr_backend: String,
        anki_enabled: bool,
        fallback_notice: Option<String>,
    },
    LogSnapshot {
        revision: u64,
        text: String,
    },
    LogLine {
        revision: u64,
        text: String,
    },
    ConfigUpdated,
    ShowWindow {
        tab: Option<String>,
    },
    Shutdown,
}

struct RawPipe(HANDLE);

// SAFETY: Access to the Windows pipe handle is serialized by Mutex.
unsafe impl Send for RawPipe {}

impl Drop for RawPipe {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Handle was created by CreateNamedPipeW and is owned here.
            unsafe {
                let _ = DisconnectNamedPipe(self.0);
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Named Pipe IPC server for the settings process.
pub struct SettingsIpcServer {
    pipe_name: String,
    rx: mpsc::Receiver<ClientToDaemon>,
    active: Arc<Mutex<Option<RawPipe>>>,
    stop: Arc<AtomicBool>,
}

impl SettingsIpcServer {
    /// Starts the Named Pipe server for this process.
    pub fn start(main_tid: u32, wake_msg: u32) -> Self {
        let pipe_name = format!(r"\\.\pipe\chibipop-settings-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let active: Arc<Mutex<Option<RawPipe>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));

        let thread_pipe = pipe_name.clone();
        let thread_active = Arc::clone(&active);
        let thread_stop = Arc::clone(&stop);
        let _ = std::thread::Builder::new()
            .name("settings-ipc-server".to_string())
            .spawn(move || {
                server_loop(
                    &thread_pipe,
                    tx,
                    thread_active,
                    thread_stop,
                    main_tid,
                    wake_msg,
                );
            });

        Self {
            pipe_name,
            rx,
            active,
            stop,
        }
    }

    /// Returns the Named Pipe path.
    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    /// Drains queued messages from the client.
    pub fn try_recv(&self) -> Option<ClientToDaemon> {
        self.rx.try_recv().ok()
    }

    /// Returns true when a client is connected.
    pub fn is_connected(&self) -> bool {
        self.active
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }

    /// Sends one JSON-line message if connected.
    pub fn send(&self, msg: &DaemonToClient) -> bool {
        let Ok(mut line) = serde_json::to_vec(msg) else {
            return false;
        };
        line.push(b'\n');
        let Ok(guard) = self.active.lock() else {
            return false;
        };
        let Some(pipe) = guard.as_ref() else {
            return false;
        };
        let mut written = 0u32;
        // SAFETY: Pipe handle is valid and `line` stays alive during WriteFile.
        unsafe { WriteFile(pipe.0, Some(&line), Some(&mut written), None) }.is_ok()
    }

    /// Sends shutdown and stops the server thread.
    pub fn shutdown(&self) {
        let _ = self.send(&DaemonToClient::Shutdown);
        self.stop.store(true, Ordering::Release);
        // Unblock ConnectNamedPipe with a dummy open.
        let wide = to_wide(&self.pipe_name);
        // SAFETY: `wide` is NUL-terminated for CreateFileW.
        if let Ok(handle) = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        } {
            if handle != INVALID_HANDLE_VALUE {
                // SAFETY: Handle was just opened by CreateFileW.
                unsafe {
                    let _ = CloseHandle(handle);
                }
            }
        }
    }
}

impl Drop for SettingsIpcServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn server_loop(
    pipe_name: &str,
    tx: mpsc::Sender<ClientToDaemon>,
    active: Arc<Mutex<Option<RawPipe>>>,
    stop: Arc<AtomicBool>,
    main_tid: u32,
    wake_msg: u32,
) {
    let wide = to_wide(pipe_name);
    while !stop.load(Ordering::Acquire) {
        // SAFETY: `wide` is NUL-terminated for CreateNamedPipeW.
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                None,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        // SAFETY: `handle` is a valid named pipe server handle.
        let connected = unsafe { ConnectNamedPipe(handle, None) };
        let ok = match connected {
            Ok(()) => true,
            Err(err) => err.code() == ERROR_PIPE_CONNECTED.to_hresult(),
        };
        if !ok || stop.load(Ordering::Acquire) {
            // SAFETY: `handle` is owned here and not stored elsewhere.
            unsafe {
                let _ = CloseHandle(handle);
            }
            continue;
        }

        if let Ok(mut guard) = active.lock() {
            *guard = Some(RawPipe(handle));
        } else {
            // SAFETY: `handle` is owned here because lock failed.
            unsafe {
                let _ = CloseHandle(handle);
            }
            break;
        }

        read_client_loop(&active, &tx, &stop, main_tid, wake_msg);

        if let Ok(mut guard) = active.lock() {
            *guard = None;
        }
    }
}

fn read_client_loop(
    active: &Arc<Mutex<Option<RawPipe>>>,
    tx: &mpsc::Sender<ClientToDaemon>,
    stop: &Arc<AtomicBool>,
    main_tid: u32,
    wake_msg: u32,
) {
    let mut pending = Vec::<u8>::new();
    while !stop.load(Ordering::Acquire) {
        let chunk = {
            let Ok(guard) = active.lock() else { break };
            let Some(pipe) = guard.as_ref() else { break };
            let mut avail = 0u32;
            // SAFETY: Pipe handle is valid; `avail` is stack-local.
            let peek = unsafe { PeekNamedPipe(pipe.0, None, 0, None, Some(&mut avail), None) };
            if peek.is_err() {
                break;
            }
            if avail == 0 {
                None
            } else {
                let mut buf = vec![0u8; (avail as usize).min(65536)];
                let mut read = 0u32;
                // SAFETY: Pipe handle is valid; `buf` is writable.
                let res = unsafe { ReadFile(pipe.0, Some(&mut buf), Some(&mut read), None) };
                if res.is_err() || read == 0 {
                    break;
                }
                buf.truncate(read as usize);
                Some(buf)
            }
        };
        let Some(bytes) = chunk else {
            std::thread::sleep(Duration::from_millis(15));
            continue;
        };
        let _ = pending.write_all(&bytes);
        while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = pending.drain(..=pos).collect();
            if let Ok(msg) = serde_json::from_slice::<ClientToDaemon>(&line) {
                let _ = tx.send(msg);
                // SAFETY: `main_tid` is the daemon message loop thread.
                unsafe {
                    let _ = PostThreadMessageW(main_tid, wake_msg, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Returns the path to `chibipop-settings.exe`.
pub fn settings_exe_path() -> PathBuf {
    crate::paths::beside_exe("chibipop-settings.exe")
}

/// Runs `chibipop-settings.exe` in standalone mode.
pub fn run_standalone(config_path: &Path, dict_path: &Path) -> Result<ExitStatus> {
    let exe = settings_exe_path();
    Command::new(&exe)
        .arg("--mode")
        .arg("standalone")
        .arg("--config")
        .arg(config_path)
        .arg("--dict")
        .arg(dict_path)
        .status()
        .with_context(|| format!("launching {}", exe.display()))
}

/// Tracks the live `chibipop-settings.exe` child process.
#[derive(Default)]
pub struct SettingsChild {
    child: Option<Child>,
}

impl SettingsChild {
    /// Returns true if the child is still running.
    pub fn is_running(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) | Err(_) => {
                self.child = None;
                false
            }
        }
    }

    /// Spawns `chibipop-settings.exe` if not running.
    /// Returns `Ok(true)` when a new child was spawned.
    pub fn ensure_running(
        &mut self,
        config_path: &Path,
        dict_path: &Path,
        pipe_name: &str,
        tab: Option<&str>,
    ) -> Result<bool> {
        if self.is_running() {
            return Ok(false);
        }
        let exe = settings_exe_path();
        let mut cmd = Command::new(&exe);
        cmd.arg("--mode")
            .arg("live")
            .arg("--config")
            .arg(config_path)
            .arg("--dict")
            .arg(dict_path)
            .arg("--ipc-pipe")
            .arg(pipe_name);
        if let Some(tab) = tab {
            cmd.arg("--tab").arg(tab);
        }
        let child = cmd
            .spawn()
            .with_context(|| format!("spawning {}", exe.display()))?;
        self.child = Some(child);
        Ok(true)
    }
}

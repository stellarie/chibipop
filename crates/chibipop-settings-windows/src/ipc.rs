//! Windows Named Pipe JSON-lines IPC client.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows::Win32::System::Pipes::{PeekNamedPipe, WaitNamedPipeW};

/// Messages sent from the settings window to the daemon.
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

/// Messages sent from the daemon to the settings window.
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

// SAFETY: Access to the underlying Windows pipe handle is serialized by Mutex.
unsafe impl Send for RawPipe {}

impl Drop for RawPipe {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Handle was opened by CreateFileW and is owned exclusively here.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Thread-safe Named Pipe client.
#[derive(Clone)]
pub struct IpcClient {
    pipe: Arc<Mutex<RawPipe>>,
}

impl IpcClient {
    /// Connects to a daemon Named Pipe with brief retries.
    pub fn connect(pipe_name: &str) -> Result<Self> {
        let wide: Vec<u16> = std::ffi::OsStr::new(pipe_name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        for attempt in 0..20 {
            // SAFETY: `wide` is NUL-terminated for the duration of the Win32 call.
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            };
            if let Ok(h) = handle {
                if h != INVALID_HANDLE_VALUE {
                    return Ok(Self { pipe: Arc::new(Mutex::new(RawPipe(h))) });
                }
            }
            if attempt < 19 {
                // SAFETY: `wide` is NUL-terminated.
                let _ = unsafe { WaitNamedPipeW(PCWSTR(wide.as_ptr()), 150) };
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        anyhow::bail!("could not connect to IPC pipe {pipe_name}");
    }

    /// Sends one JSON-line message to the daemon.
    pub fn send(&self, msg: &ClientToDaemon) -> Result<()> {
        let mut line = serde_json::to_vec(msg).context("serializing IPC message")?;
        line.push(b'\n');
        let guard = self.pipe.lock().map_err(|_| anyhow::anyhow!("IPC lock poisoned"))?;
        let mut written = 0u32;
        // SAFETY: Handle is valid and `line` stays alive during WriteFile.
        unsafe {
            WriteFile(guard.0, Some(&line), Some(&mut written), None)
                .context("writing to IPC pipe")?;
        }
        Ok(())
    }

    /// Spawns a background reader thread invoking `on_msg` for each line.
    pub fn spawn_reader<F>(&self, mut on_msg: F)
    where
        F: FnMut(DaemonToClient) + Send + 'static,
    {
        let pipe = Arc::clone(&self.pipe);
        let _ = std::thread::Builder::new()
            .name("settings-ipc-reader".to_string())
            .spawn(move || {
                let mut pending = Vec::<u8>::new();
                let mut saw_shutdown = false;
                loop {
                    let chunk = {
                        let Ok(guard) = pipe.lock() else { break };
                        let mut avail = 0u32;
                        // SAFETY: Handle is valid; all out pointers are optional or stack-local.
                        let ok = unsafe {
                            PeekNamedPipe(guard.0, None, 0, None, Some(&mut avail), None)
                        };
                        if ok.is_err() {
                            break;
                        }
                        if avail == 0 {
                            None
                        } else {
                            let mut buf = vec![0u8; (avail as usize).min(65536)];
                            let mut read = 0u32;
                            // SAFETY: Handle is valid and `buf` is writable for its length.
                            let res = unsafe {
                                ReadFile(guard.0, Some(&mut buf), Some(&mut read), None)
                            };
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
                        if let Ok(msg) = serde_json::from_slice::<DaemonToClient>(&line) {
                            if matches!(msg, DaemonToClient::Shutdown) {
                                saw_shutdown = true;
                            }
                            on_msg(msg);
                        }
                    }
                }
                if !saw_shutdown {
                    on_msg(DaemonToClient::Shutdown);
                }
            });
    }
}

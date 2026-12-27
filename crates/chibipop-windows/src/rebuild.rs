//! Run a dictionary rebuild in a child process.
//!
//! The child writes a temporary database beside the output. The parent renames
//! that file into place only after the child succeeds.

use anyhow::{bail, Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// Report progress or the result of a dictionary rebuild.
///
/// `Line` carries child output. `Done` carries the output path. `Failed` carries
/// the error text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Line(String),
    Done(PathBuf),
    Failed(String),
}

/// Start a dictionary rebuild with the current executable.
///
/// The returned channel carries child output and the final result. The rebuild
/// runs on a separate thread so the caller does not block on the child.
pub fn spawn(library: &Path, out: &Path) -> Result<Receiver<Progress>> {
    let exe = std::env::current_exe().context("locating chibipop.exe")?;
    spawn_with(&exe, library, out)
}

/// Start a dictionary rebuild with `exe`.
///
/// The returned channel carries child output and the final result. Use this
/// entry point when the caller supplies the executable path.
pub fn spawn_with(exe: &Path, library: &Path, out: &Path) -> Result<Receiver<Progress>> {
    let (tx, rx) = mpsc::channel();
    let exe = exe.to_path_buf();
    let library = library.to_path_buf();
    let out = out.to_path_buf();
    std::thread::Builder::new()
        .name("chibipop-rebuild".to_string())
        .spawn(move || {
            let built = run_sync(&exe, &library, &out, |line| {
                let _ = tx.send(Progress::Line(line.to_string()));
            });
            let msg = match built {
                Ok(()) => Progress::Done(out),
                Err(e) => Progress::Failed(format!("{e:#}")),
            };
            let _ = tx.send(msg);
        })
        .context("starting the rebuild thread")?;
    Ok(rx)
}

/// Run one rebuild synchronously, draining stdout and stderr concurrently,
/// and replace `out` only after validating the temporary database.
pub fn run_sync<F>(exe: &Path, library: &Path, out: &Path, mut on_line: F) -> Result<()>
where
    F: FnMut(&str),
{
    if !exe.is_file() {
        bail!("chibipop.exe not found at {}", exe.display());
    }
    // Reject an empty library before the rebuild can replace the output.
    if archive_count(library)? == 0 {
        bail!("{} holds no dictionary archives", library.display());
    }
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }

    let tmp = tmp_path(out);
    remove_if_exists(&tmp)?;

    let mut child = Command::new(exe)
        .arg("build-dict")
        .arg("--library")
        .arg(library)
        .arg("--out")
        .arg(&tmp)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Do not show a console window. The child has no visible console window.
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .with_context(|| format!("starting {}", exe.display()))?;

    let stderr_handle = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = stderr.read_to_string(&mut buf);
            buf
        })
    });

    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(std::result::Result::ok) {
            on_line(&line);
        }
    }

    let errors = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    let status = child.wait().context("waiting for the builder")?;
    if !status.success() {
        let _ = remove_if_exists(&tmp);
        bail!("the builder failed ({status}){}", last_line(&errors));
    }

    if let Err(e) = replace_database(&tmp, out) {
        let _ = remove_if_exists(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Validates `tmp` as a readable SQLite database and swaps it into `out`
/// while preserving the previous database until the replacement succeeds.
pub(crate) fn replace_database(tmp: &Path, out: &Path) -> Result<()> {
    replace_database_with(tmp, out, |src, dst| std::fs::rename(src, dst))
}

fn replace_database_with<F>(tmp: &Path, out: &Path, mut promote: F) -> Result<()>
where
    F: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    // Validate the built database before touching the existing working database.
    {
        let conn = Connection::open_with_flags(tmp, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("validating temporary database {}", tmp.display()))?;
        let _: i64 = conn
            .query_row("SELECT 1 FROM sqlite_master LIMIT 1", [], |r| r.get(0))
            .with_context(|| format!("temporary database {} is unreadable or empty", tmp.display()))?;
    }

    let suffixes = ["", "-wal", "-shm"];
    let mut moved_backups: Vec<(PathBuf, PathBuf)> = Vec::new();

    for suffix in suffixes {
        let orig = with_suffix(out, suffix);
        let bak = with_suffix(out, &format!(".bak{suffix}"));
        remove_if_exists(&bak)?;
        if orig.is_file() {
            if let Err(e) = std::fs::rename(&orig, &bak) {
                let mut err = anyhow::Error::new(e)
                    .context(format!("backing up {} to {}", orig.display(), bak.display()));
                if let Err(rb) = restore_backups(&moved_backups) {
                    err = err.context(format!("and restoring backup failed: {rb:#}"));
                }
                return Err(err);
            }
            moved_backups.push((orig, bak));
        }
    }

    if let Err(e) = promote(tmp, out) {
        let mut err = anyhow::Error::new(e)
            .context(format!("replacing {} with {}", out.display(), tmp.display()));
        if let Err(rb) = restore_backups(&moved_backups) {
            err = err.context(format!("and restoring previous database failed: {rb:#}"));
        }
        return Err(err);
    }

    for (_, bak) in &moved_backups {
        remove_if_exists(bak)?;
    }
    Ok(())
}

fn restore_backups(moved_backups: &[(PathBuf, PathBuf)]) -> Result<()> {
    let mut first: Option<anyhow::Error> = None;
    for (orig, bak) in moved_backups {
        if bak.exists() {
            if let Err(e) = std::fs::rename(bak, orig) {
                let e = anyhow::Error::new(e)
                    .context(format!("restoring {} from {}", orig.display(), bak.display()));
                first.get_or_insert(e);
            }
        }
    }
    match first {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
    }
}

/// Build the temporary path beside `<out>`.
///
/// The rebuild writes here before it replaces `<out>`.
fn tmp_path(out: &Path) -> PathBuf {
    with_suffix(out, ".tmp")
}

/// Return `<out>` with `suffix` appended.
fn with_suffix(out: &Path, suffix: &str) -> PathBuf {
    let mut name = out.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Count the ZIP archives in `library`.
///
/// Return an error when the directory cannot be read.
fn archive_count(library: &Path) -> Result<usize> {
    let listing = std::fs::read_dir(library)
        .with_context(|| format!("reading {}", library.display()))?;
    Ok(listing
        .filter_map(std::result::Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")))
        .count())
}

/// Extract the last non-empty line from child error text.
///
/// The rebuild adds this line to its failure message.
fn last_line(errors: &str) -> String {
    match errors.lines().rev().find(|l| !l.trim().is_empty()) {
        Some(line) => format!(": {}", line.trim()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_directory_counts_as_an_error_not_as_zero() {
        assert!(archive_count(Path::new(r"C:\nope\chibipop\nope")).is_err());
    }

    #[test]
    fn replace_database_restores_previous_db_when_rename_fails() {
        let dir = std::env::temp_dir().join(format!(
            "chibipop-rebuild-swap-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let out = dir.join("dict.sqlite");
        let tmp = tmp_path(&out);

        {
            let conn = Connection::open(&out).unwrap();
            conn.execute("CREATE TABLE marker (v TEXT)", []).unwrap();
            conn.execute("INSERT INTO marker VALUES ('old')", []).unwrap();
        }
        {
            let conn = Connection::open(&tmp).unwrap();
            conn.execute("CREATE TABLE marker (v TEXT)", []).unwrap();
            conn.execute("INSERT INTO marker VALUES ('new')", []).unwrap();
        }

        let err = replace_database_with(&tmp, &out, |_src, _dst| {
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "injected rename failure"))
        })
        .unwrap_err();
        assert!(format!("{err:#}").contains("injected rename failure"));

        // Previous database must still be intact and readable.
        {
            let conn = Connection::open(&out).unwrap();
            let v: String = conn.query_row("SELECT v FROM marker", [], |r| r.get(0)).unwrap();
            assert_eq!(v, "old");
        }
        assert!(!with_suffix(&out, ".bak").exists());

        // Succeeding swap replaces old with new and cleans up backup.
        replace_database(&tmp, &out).unwrap();
        {
            let conn = Connection::open(&out).unwrap();
            let v: String = conn.query_row("SELECT v FROM marker", [], |r| r.get(0)).unwrap();
            assert_eq!(v, "new");
        }
        assert!(!with_suffix(&out, ".bak").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

}

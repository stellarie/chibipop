//! Dictionary database inspection, WAL edits, rebuild, and reindex.

use anyhow::{bail, Context, Result};
use chibipop::config::Config;
use chibipop::dict::edit;
use chibipop::dict::reindex;
use chibipop::lookup::model::Dictionary;
use chibipop::lookup::sqlite::SqliteDictionary;
use chibipop::library::{Library, Role, Roles};
use chibipop::present::DictInfo;
use chibipop::settings::{self, SettingsForm};
use rusqlite::Connection;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// Loads the installed dictionary metadata from `db_path` if it exists.
pub fn load_dict_infos(db_path: &Path) -> Vec<DictInfo> {
    if !db_path.is_file() {
        return Vec::new();
    }
    SqliteDictionary::open(db_path)
        .and_then(|dict| dict.dicts())
        .unwrap_or_default()
}

/// Reads the recorded `source_hashes` metadata string from `db_path`.
pub fn load_sources(db_path: &Path) -> Option<String> {
    if !db_path.is_file() {
        return None;
    }
    let conn = Connection::open(db_path).ok()?;
    conn.query_row("SELECT v FROM meta WHERE k = 'source_hashes'", [], |r| r.get(0))
        .ok()
}

/// Differences between library archives and the database source list.
#[derive(Debug, Default)]
pub struct Drift {
    pub unbuilt: Vec<String>,
    pub orphaned: Vec<String>,
}

/// Compares readable library archives against recorded `source_hashes`.
pub fn detect_drift(sources: Option<&str>, lib: &Library) -> Drift {
    let Some(raw) = sources else {
        return Drift::default();
    };
    let Ok(listed) = serde_json::from_str::<Vec<serde_json::Value>>(raw) else {
        return Drift::default();
    };
    let recorded: Vec<String> = listed
        .iter()
        .filter_map(|rec| rec["name"].as_str())
        .map(str::to_string)
        .collect();
    let built: Vec<String> = lib
        .entries
        .iter()
        .filter(|e| !e.roles.is_empty())
        .map(|e| e.file.clone())
        .collect();
    Drift {
        unbuilt: built.iter().filter(|n| !recorded.contains(n)).cloned().collect(),
        orphaned: recorded.iter().filter(|n| !built.contains(n)).cloned().collect(),
    }
}

/// Builds a concise drift notice without terminal commands.
pub fn clean_drift_notice(sources: Option<&str>, lib: &Library) -> Option<String> {
    if !lib.entries.iter().any(|e| e.roles.has(Role::Terms)) {
        return None;
    }
    let drift = detect_drift(sources, lib);
    let mut parts = Vec::new();
    if !drift.unbuilt.is_empty() {
        parts.push(format!("in library but not indexed: {}", drift.unbuilt.join(", ")));
    }
    if !drift.orphaned.is_empty() {
        parts.push(format!("indexed but removed from library: {}", drift.orphaned.join(", ")));
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!(
        "Library and dictionary database are out of sync ({}). Click 'Repair & Sync' to rebuild automatically.",
        parts.join("; ")
    ))
}

/// Returns true when `db_path` exists and uses SQLite WAL mode.
pub fn is_wal(db_path: &Path) -> bool {
    let Ok(conn) = Connection::open(db_path) else {
        return false;
    };
    conn.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
        .is_ok_and(|mode| mode.eq_ignore_ascii_case("wal"))
}

/// Removes the database file and any SQLite WAL/SHM sidecars.
fn remove_db_files(db_path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut os = db_path.as_os_str().to_os_string();
        os.push(suffix);
        let path = PathBuf::from(os);
        if path.is_file() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Clears all entries in `lib_dir` and removes DB files.
pub(crate) fn wipe_library_and_db(lib_dir: &Path, db_path: &Path) -> Result<()> {
    if lib_dir.is_dir() {
        for entry in std::fs::read_dir(lib_dir)
            .with_context(|| format!("reading {}", lib_dir.display()))?
        {
            let entry = entry.with_context(|| format!("reading {}", lib_dir.display()))?;
            let path = entry.path();
            if path.is_dir() {
                std::fs::remove_dir_all(&path)
                    .with_context(|| format!("removing {}", path.display()))?;
            } else {
                std::fs::remove_file(&path)
                    .with_context(|| format!("removing {}", path.display()))?;
            }
        }
    }
    remove_db_files(db_path);
    Ok(())
}

/// Applies staged dictionary additions and removals to the library and database.
pub fn apply_staged_changes<F>(
    form: &SettingsForm,
    library_dir: &Path,
    db_path: &Path,
    chibipop_exe: &Path,
    mut on_progress: F,
) -> Result<bool>
where
    F: FnMut(&str),
{
    if !form.has_staged() && db_path.is_file() {
        return Ok(false);
    }

    let pre_lib = Library::load(library_dir).ok();
    let pending = if form.has_staged() {
        on_progress("Staging dictionary archives...");
        Some(settings::stage_into_library(form, library_dir)?)
    } else {
        None
    };

    let result = if !db_path.is_file() || !is_wal(db_path) {
        let has_terms = Library::load(library_dir)
            .is_ok_and(|lib| lib.entries.iter().any(|e| e.roles.has(Role::Terms)));
        if has_terms {
            on_progress("Building dictionary database...");
            rebuild_full(chibipop_exe, library_dir, db_path, &mut on_progress)
        } else {
            remove_db_files(db_path);
            Ok(())
        }
    } else {
        apply_wal_edits(form, library_dir, pre_lib.as_ref(), db_path, &mut on_progress)
    };

    match result {
        Ok(()) => {
            if let Some(p) = pending {
                let _ = p.commit();
            }
            Ok(true)
        }
        Err(e) => {
            if let Some(p) = pending {
                let _ = p.rollback();
            }
            Err(e)
        }
    }
}

/// Runs `chibipop.exe build-dict` into a temporary file and renames it into place.
pub(crate) fn rebuild_full<F>(
    chibipop_exe: &Path,
    library_dir: &Path,
    db_path: &Path,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(&str),
{
    if !chibipop_exe.is_file() {
        bail!("chibipop.exe not found at {}", chibipop_exe.display());
    }
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let mut tmp_name = db_path.as_os_str().to_os_string();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    if tmp.exists() {
        let _ = std::fs::remove_file(&tmp);
    }

    let mut child = Command::new(chibipop_exe)
        .arg("build-dict")
        .arg("--library")
        .arg(library_dir)
        .arg("--out")
        .arg(&tmp)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .with_context(|| format!("starting {}", chibipop_exe.display()))?;

    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(std::result::Result::ok) {
            if !line.trim().is_empty() {
                on_progress(&line);
            }
        }
    }
    let mut stderr_text = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut stderr_text);
    }
    let status = child.wait().context("waiting for build-dict")?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp);
        let tail = stderr_text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("build-dict failed");
        bail!("{tail}");
    }
    remove_db_files(db_path);
    std::fs::rename(&tmp, db_path)
        .with_context(|| format!("replacing {}", db_path.display()))?;
    Ok(())
}

/// Applies staged additions and removals in place on a WAL database.
fn apply_wal_edits<F>(
    form: &SettingsForm,
    library_dir: &Path,
    pre_lib: Option<&Library>,
    db_path: &Path,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(&str),
{
    let live_dicts = SqliteDictionary::open(db_path)
        .context("opening dictionary database")?
        .dicts()
        .context("reading dictionary identities")?;
    let mut conn = Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
        .context("opening dictionary database")?;
    let lib = Library::load(library_dir).context("reading dictionary library")?;
    let freqs: Vec<PathBuf> = lib.freq_paths(library_dir);

    for name in &form.staged_removes {
        on_progress(&format!("Removing {name}..."));
        let entry = pre_lib
            .into_iter()
            .flat_map(|l| l.entries.iter())
            .find(|e| e.name == *name || e.file == *name);
        let archive = entry
            .map(|e| library_dir.join(&e.file))
            .unwrap_or_else(|| library_dir.join(name));
        if let Some(dict) = live_dicts.iter().find(|d| d.name == *name) {
            edit::remove_dictionary(&mut conn, dict.dict_id, &archive)?;
        }
        if entry.is_some_and(|e| e.roles == Roles::only(&[Role::Frequency])) {
            edit::forget_source(&conn, &archive)?;
        }
    }

    for add in &form.staged_adds {
        on_progress(&format!("Importing {}...", add.name));
        let entry = lib
            .entries
            .iter()
            .find(|e| e.name == add.name);
        let archive = entry
            .map(|e| library_dir.join(&e.file))
            .unwrap_or_else(|| add.source.clone());
        if entry.is_some_and(|e| e.roles == Roles::only(&[Role::Frequency])) {
            edit::record_source(&conn, &archive)?;
        } else {
            edit::add_dictionary(&mut conn, &archive, &freqs, &|msg| {
                let _ = msg;
            })?;
        }
    }

    if form.freq_changed {
        on_progress("Updating frequency ranks...");
        edit::reapply_frequencies(&mut conn, &freqs, &|msg| {
            let _ = msg;
        })?;
    }
    Ok(())
}

/// Reindexes frequency ranks in place when config requires it.
pub fn reindex_if_needed<F>(db_path: &Path, after: &Config, mut on_progress: F) -> Result<()>
where
    F: FnMut(&str),
{
    if !db_path.is_file() {
        return Ok(());
    }
    on_progress("Reindexing frequency ranks...");
    let mut conn = Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
        .context("opening dictionary database")?;
    reindex::reindex(
        &mut conn,
        &after.dictionaries.frequency,
        after.dictionaries.ranking_strategy,
        &|msg| {
            let _ = msg;
        },
    )?;
    Ok(())
}

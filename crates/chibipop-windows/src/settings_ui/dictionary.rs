//! Dictionary database inspection, WAL edits, rebuild, and reindex.

use anyhow::{Context, Result};
use chibipop::config::Config;
use chibipop::dict::edit;
use chibipop::dict::reindex;
use chibipop::lookup::model::Dictionary;
use chibipop::lookup::sqlite::SqliteDictionary;
use chibipop::library::{Library, Role, Roles};
use chibipop::present::DictInfo;
use chibipop::settings::{self, SettingsForm};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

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
fn remove_db_files(db_path: &Path) -> Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut os = db_path.as_os_str().to_os_string();
        os.push(suffix);
        let path = PathBuf::from(os);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
        }
    }
    Ok(())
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
    remove_db_files(db_path)?;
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

    let pending = if form.has_staged() {
        on_progress("Staging dictionary archives...");
        Some(settings::stage_into_library(form, library_dir)?)
    } else {
        None
    };

    // Use the staged Library directly while `pending` is active so we never
    // trigger `Library::load` -> `restore_quarantined` mid-Apply (F-20).
    let loaded_lib;
    let (pre_lib, active_lib): (Option<&Library>, &Library) = match pending.as_ref() {
        Some(p) => (Some(p.before()), p.library()),
        None => {
            loaded_lib = Library::load(library_dir).context("reading dictionary library")?;
            (Some(&loaded_lib), &loaded_lib)
        }
    };

    let result = if !db_path.is_file() || !is_wal(db_path) {
        let has_terms = active_lib.entries.iter().any(|e| e.roles.has(Role::Terms));
        if has_terms {
            on_progress("Building dictionary database...");
            rebuild_full(chibipop_exe, library_dir, db_path, &mut on_progress)
        } else {
            remove_db_files(db_path)
        }
    } else {
        apply_wal_edits(form, library_dir, pre_lib, active_lib, db_path, &mut on_progress)
    };

    match result {
        Ok(()) => {
            if let Some(p) = pending {
                p.commit().context("committing staged library changes")?;
            }
            Ok(true)
        }
        Err(e) => {
            if let Some(p) = pending {
                if let Err(rb) = p.rollback() {
                    return Err(e.context(format!("and rolling back staged library changes failed: {rb:#}")));
                }
            }
            Err(e)
        }
    }
}

/// Runs `chibipop.exe build-dict` into a temporary file and swaps it into place.
pub(crate) fn rebuild_full<F>(
    chibipop_exe: &Path,
    library_dir: &Path,
    db_path: &Path,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(&str),
{
    crate::rebuild::run_sync(chibipop_exe, library_dir, db_path, |line| {
        if !line.trim().is_empty() {
            on_progress(line);
        }
    })
}

/// Applies staged additions and removals in place on a WAL database inside a single transaction.
fn apply_wal_edits<F>(
    form: &SettingsForm,
    library_dir: &Path,
    pre_lib: Option<&Library>,
    lib: &Library,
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
    let freqs: Vec<PathBuf> = lib.freq_paths(library_dir);

    let tx = conn
        .transaction()
        .context("opening dictionary batch transaction")?;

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
            edit::remove_dictionary_in_tx(&tx, dict.dict_id, &archive)?;
        }
        if entry.is_some_and(|e| e.roles == Roles::only(&[Role::Frequency])) {
            edit::forget_source(&tx, &archive)?;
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
            edit::record_source(&tx, &archive)?;
        } else {
            edit::add_dictionary_in_tx(&tx, &archive, &freqs, &|msg| {
                let _ = msg;
            })?;
        }
    }

    if form.freq_changed {
        on_progress("Updating frequency ranks...");
        edit::reapply_frequencies_in_tx(&tx, &freqs, &|msg| {
            let _ = msg;
        })?;
    }

    tx.commit().context("committing dictionary batch edits")?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use chibipop::settings::StagedAdd;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/yomitan")
            .join(name)
    }

    fn temp_dir(label: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "chibipop-dict-ui-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn staged_removal_stays_removed_after_fresh_library_load() {
        let root = temp_dir("f20");
        let lib_dir = root.join("library");
        let db_path = root.join("dict.sqlite");
        std::fs::create_dir_all(&lib_dir).unwrap();

        let terms_src = fixture("terms.zip");
        let mut lib = Library::default();
        let entry = lib.import(&lib_dir, &terms_src).unwrap();
        lib.save(&lib_dir).unwrap();

        let term_path = lib_dir.join(&entry.file);
        chibipop::dict::build::build(&[term_path], &[], &db_path, &|_| {}).unwrap();
        {
            let conn = Connection::open(&db_path).unwrap();
            let _: String = conn
                .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
                .unwrap();
        }
        assert!(is_wal(&db_path));

        let mut form = settings::from_config(&Config::default(), &[]);
        form.staged_removes.push(entry.name.clone());

        let applied = apply_staged_changes(
            &form,
            &lib_dir,
            &db_path,
            Path::new("nonexistent.exe"),
            |_| {},
        )
        .unwrap();
        assert!(applied);

        // Fresh Library::load must NOT restore the removed archive from quarantine.
        let reloaded = Library::load(&lib_dir).unwrap();
        assert!(
            reloaded.entries.is_empty(),
            "removed archive reappeared after reload: {:?}",
            reloaded.entries
        );
        assert!(!lib_dir.join(&entry.file).exists());
        assert!(load_dict_infos(&db_path).is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wal_batch_rolls_back_all_edits_when_later_operation_fails() {
        let root = temp_dir("f21");
        let lib_dir = root.join("library");
        let db_path = root.join("dict.sqlite");
        std::fs::create_dir_all(&lib_dir).unwrap();

        let terms_src = fixture("terms.zip");
        let freq_src = fixture("freq.zip");

        let mut lib = Library::default();
        let installed = lib.import(&lib_dir, &terms_src).unwrap();
        lib.save(&lib_dir).unwrap();

        chibipop::dict::build::build(&[lib_dir.join(&installed.file)], &[], &db_path, &|_| {})
            .unwrap();
        {
            let conn = Connection::open(&db_path).unwrap();
            let _: String = conn
                .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
                .unwrap();
        }
        let before_dicts = load_dict_infos(&db_path);
        assert_eq!(before_dicts.len(), 1);

        // Build a batch with:
        // 1. A valid removal of `installed`
        // 2. A valid addition of `freq.zip`
        // 3. A failing addition pointing to a missing/corrupt archive
        let mut form = settings::from_config(&Config::default(), &[]);
        form.staged_removes.push(installed.name.clone());
        form.staged_adds.push(StagedAdd {
            name: "Freq".to_string(),
            source: freq_src.clone(),
        });
        form.staged_adds.push(StagedAdd {
            name: "Broken".to_string(),
            source: root.join("missing.zip"),
        });

        let err = apply_wal_edits(
            &form,
            &lib_dir,
            Some(&lib),
            &lib,
            &db_path,
            &mut |_| {},
        )
        .unwrap_err();
        let _ = err;

        // The entire WAL transaction must have rolled back: original dict is still intact.
        let after_dicts = load_dict_infos(&db_path);
        assert_eq!(after_dicts.len(), 1);
        assert_eq!(after_dicts[0].name, before_dicts[0].name);

        let _ = std::fs::remove_dir_all(&root);
    }
}

//! Start-up cleanup for stale temp uploads, orphan package files, and missing files (SERVER 4.7).

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use buhin_core::error::{Error, Result};
use buhin_core::time::Timestamp;
use uuid::Uuid;

use crate::db::ServerDb;
use crate::db::packages::visible_digests;
use crate::home::ServerHome;
use crate::http::LogSink;

const STALE_TMP_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Runs all start-up cleanup steps before the HTTP port is opened (SERVER section 4.7).
pub fn run(home: &ServerHome, db: &ServerDb, log: &LogSink) -> Result<()> {
    sweep_stale_tmp(&home.tmp(), STALE_TMP_AGE);
    sweep_orphan_packages(home, db, log)?;
    Ok(())
}

/// Removes regular files in `tmp_dir` named by a UUID that are older than `max_age`.
pub fn sweep_stale_tmp(tmp_dir: &Path, max_age: Duration) {
    let Ok(meta) = fs::symlink_metadata(tmp_dir) else {
        return;
    };
    if !meta.file_type().is_dir() {
        return;
    }
    let now = SystemTime::now();
    let Ok(entries) = fs::read_dir(tmp_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !Uuid::try_parse(name_str).is_ok_and(|id| id.to_string() == name_str) {
            continue;
        }
        let Ok(file_meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = file_meta.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age >= max_age {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Under one `BEGIN IMMEDIATE` transaction, removes every file in `packages/` without a visible
/// row, then logs any visible package whose file is missing (without withdrawing it).
fn sweep_orphan_packages(home: &ServerHome, db: &ServerDb, log: &LogSink) -> Result<()> {
    let tx = db.begin_write()?;
    let visible = visible_digests(&tx)?;
    remove_unlisted_files(home, &home.packages(), &visible)?;
    tx.commit()?;

    for digest in &visible {
        if let Ok(path) = home.package(digest)
            && !path.is_file()
        {
            log(&format!(
                "{} WARN visible package {digest} is missing its file on disk",
                Timestamp::now()
            ));
        }
    }
    Ok(())
}

fn remove_unlisted_files(home: &ServerHome, dir: &Path, visible: &HashSet<String>) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(Error::io(format!(
                "cannot read `{}`: {error}",
                dir.display()
            )));
        }
    };
    for entry in entries {
        let entry = entry.map_err(|error| {
            Error::io(format!("cannot read entry in `{}`: {error}", dir.display()))
        })?;
        let path = entry.path();
        let ft = entry
            .file_type()
            .map_err(|error| Error::io(format!("cannot inspect `{}`: {error}", path.display())))?;
        if ft.is_dir() {
            remove_unlisted_files(home, &path, visible)?;
        } else {
            let keep = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".buhin"))
                .is_some_and(|digest| {
                    visible.contains(digest)
                        && home
                            .package(digest)
                            .ok()
                            .is_some_and(|expected| expected == path)
                });
            if !keep {
                let _ = fs::remove_file(&path);
            }
        }
    }
    Ok(())
}

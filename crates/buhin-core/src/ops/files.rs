//! The rules for paths a caller gives (ARCHITECTURE section 5, "Conventions").

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::error::{ConflictReason, Error, Result};
use crate::home::Home;
use crate::validate;

const CHECK_SOURCE: &str = "Check that the path names an existing file that you may read.";
const NO_DIRECTORY: &str = "Create the directory first, or choose an existing one.";
const CHECK_DEST: &str =
    "Check that you may write to this directory and that no program has the file open.";

/// Opens a regular file of at most 256 MiB for reading.
pub(super) fn open_source(field: &str, path: &str) -> Result<File> {
    let source = absolute(field, path)?;
    let unreadable = |error: io::Error| failed("read", source, &error).with_hint(CHECK_SOURCE);
    // Before it is opened, because opening a pipe waits for its writer.
    let metadata = fs::metadata(source).map_err(unreadable)?;
    if !metadata.is_file() {
        return Err(Error::io(format!("`{path}` is not a file")).with_hint(CHECK_SOURCE));
    }
    validate::file_size(field, metadata.len())?;
    File::open(source).map_err(unreadable)
}

/// Creates the file `dest`, or `filename` in the directory `dest`, with what `write` writes.
///
/// After an error there is no new file and an old one is unchanged. Returns the path. `filename` is a safe file name.
pub(super) fn write_dest(
    home: &Home,
    dest: &str,
    filename: &str,
    overwrite: bool,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<PathBuf> {
    let mut target = absolute("dest", dest)?.to_owned();
    if target.is_dir() {
        target.push(filename);
    } else if dest.ends_with(std::path::is_separator) {
        return Err(Error::io(format!("there is no directory `{dest}`")).with_hint(NO_DIRECTORY));
    }
    let unwritable = |error: io::Error| failed("write", &target, &error).with_hint(CHECK_DEST);

    let parent = target.parent().unwrap_or(&target);
    if !parent.is_dir() {
        return Err(
            Error::io(format!("there is no directory `{}`", parent.display()))
                .with_hint(NO_DIRECTORY),
        );
    }
    let root = home.root().canonicalize().map_err(unwritable)?;
    if parent.canonicalize().map_err(unwritable)?.starts_with(root) {
        return Err(Error::invalid_input(
            "dest",
            "`dest` must not be inside the directory of the store",
        )
        .with_hint("Choose a directory of your project."));
    }
    // A link counts as a file and is replaced itself, unless it leads to a directory.
    if let Ok(metadata) = fs::symlink_metadata(&target) {
        if target.is_dir() || !(metadata.is_file() || metadata.is_symlink()) {
            return Err(
                Error::io(format!("`{}` exists and is not a file", target.display()))
                    .with_hint("Choose another `dest`."),
            );
        }
        if !overwrite {
            return Err(file_exists(&target));
        }
    }

    let temp = parent.join(format!(".buhin-{}.tmp", Uuid::now_v7()));
    let mut file = File::create_new(&temp).map_err(unwritable)?;
    let written = write(&mut file).and_then(|()| file.sync_all().map_err(unwritable));
    // Windows neither renames nor removes an open file.
    drop(file);
    let placed = written.and_then(|()| place(&temp, &target, overwrite));
    if placed.is_err() {
        // Best effort: the first error is the one to report.
        let _ = fs::remove_file(&temp);
    }
    placed.map(|()| target)
}

/// Gives a finished file its name.
fn place(temp: &Path, target: &Path, overwrite: bool) -> Result<()> {
    let unwritable = |error: io::Error| failed("write", target, &error).with_hint(CHECK_DEST);
    if !overwrite {
        // A rename replaces what is there. An empty file that only one caller can create claims
        // the name first; a link would do the same, but not on every USB stick.
        // Only a process killed between these two steps leaves the empty file behind.
        File::create_new(target).map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists => file_exists(target),
            _ => unwritable(error),
        })?;
    }
    fs::rename(temp, target).map_err(|error| {
        if !overwrite {
            let _ = fs::remove_file(target);
        }
        unwritable(error)
    })
}

fn absolute<'a>(field: &str, path: &'a str) -> Result<&'a Path> {
    let absolute = Path::new(path);
    if absolute.is_absolute() {
        return Ok(absolute);
    }
    Err(
        Error::invalid_input(field, format!("`{field}` must be an absolute path"))
            .with_hint("Send the full path of the file, starting at the root of the disk."),
    )
}

fn file_exists(target: &Path) -> Error {
    Error::conflict(
        ConflictReason::FileExists,
        format!("the file `{}` exists", target.display()),
    )
    .with_hint("Choose another `dest`, or send `overwrite: true` to replace the file.")
}

fn failed(action: &str, path: &Path, error: &io::Error) -> Error {
    Error::io(format!("cannot {action} `{}`: {error}", path.display()))
}

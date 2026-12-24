//! The rules for paths a caller gives (ARCHITECTURE section 5, "Conventions").

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf, Prefix};

use uuid::Uuid;

use crate::error::{ConflictReason, Error, Result};
use crate::home::Home;
use crate::store::blobs::retry_transient;
use crate::validate;

const CHECK_SOURCE: &str = "Check that the path names an existing file that you may read.";
const NO_DIRECTORY: &str = "Create the directory first, or choose an existing one.";
const CHECK_DEST: &str =
    "Check that you may write to this directory and that no program has the file open.";

/// Opens a regular file of at most 256 MiB for reading.
pub(super) fn open_source(field: &str, path: &str) -> Result<File> {
    let source = absolute(field, path)?;
    let unreadable = |error: io::Error| failed("read", source, &error).with_hint(CHECK_SOURCE);
    // Before it is opened, because opening or reading a pipe waits for its writer.
    let metadata = fs::metadata(source).map_err(unreadable)?;
    // The metadata of Windows calls a pipe a file.
    let on_disk = !cfg!(windows) || is_on_disk(&source.canonicalize().map_err(unreadable)?);
    if !metadata.is_file() || !on_disk {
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
    // Windows would create the file before the colon and write to a hidden stream of it.
    let name = target.file_name().unwrap_or_default();
    if cfg!(windows) && name.as_encoded_bytes().contains(&b':') {
        return Err(
            Error::invalid_input("dest", "the file name in `dest` must not contain `:`")
                .with_hint("Choose a file name without a colon."),
        );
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
    let directory = parent.canonicalize().map_err(unwritable)?;
    if directory.starts_with(root) {
        return Err(inside_store());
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

    let temp_name = format!(".buhin-{}.tmp", Uuid::now_v7());
    let temp = parent.join(&temp_name);
    let mut file = File::create_new(&temp).map_err(unwritable)?;
    let written = if shows_in_store(home, &directory, &temp_name) {
        Err(inside_store())
    } else {
        write(&mut file).and_then(|()| file.sync_all().map_err(unwritable))
    };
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
        // While another caller's rename replaces its claim, Windows denies access to the name.
        retry_transient(|| File::create_new(target)).map_err(|error| match error.kind() {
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

/// Whether a canonical Windows path names a file on a disk or a share, not a pipe or a device.
fn is_on_disk(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::VerbatimDisk(_) => true,
        // The two shares through which a computer offers its pipes.
        Prefix::VerbatimUNC(_, share) => {
            !share.eq_ignore_ascii_case("pipe") && !share.eq_ignore_ascii_case("ipc$")
        }
        _ => false,
    }
}

/// Whether the new file `name` in `directory` is also found in the store.
///
/// A share or a mount gives a directory a second path, which its text does not show.
fn shows_in_store(home: &Home, directory: &Path, name: &str) -> bool {
    // A share or a mount can also start inside the store.
    let starts = [home.root().to_owned(), home.blobs(), home.tmp()];
    directory
        .ancestors()
        .filter_map(|ancestor| directory.strip_prefix(ancestor).ok())
        .any(|rest| {
            starts
                .iter()
                .any(|start| start.join(rest).join(name).exists())
        })
}

fn inside_store() -> Error {
    Error::invalid_input(
        "dest",
        "`dest` must not be inside the directory of the store",
    )
    .with_hint("Choose a directory of your project.")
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    #[test]
    fn a_failed_rename_gives_the_name_back() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.step");
        let error = place(&dir.path().join("missing"), &target, false).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert!(!target.exists());
    }

    #[test]
    fn a_second_path_into_the_store_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::resolve(Some(dir.path().join("home"))).unwrap();
        let fan_out = home.blobs().join("ab");
        fs::create_dir_all(&fan_out).unwrap();
        fs::write(fan_out.join("new"), "").unwrap();
        // As if the directory above the store, the store or its blobs were mounted there.
        let mount = dir.path().join("mount");
        for inside in ["home/blobs/ab", "blobs/ab", "ab"] {
            let directory = mount.join(inside);
            assert!(shows_in_store(&home, &directory, "new"), "{inside}");
            assert!(!shows_in_store(&home, &directory, "other"), "{inside}");
        }
        assert!(!shows_in_store(&home, &mount, "new"));
    }

    #[cfg(windows)]
    #[test]
    fn a_name_denied_for_a_moment_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::thread;
        use std::time::Duration;

        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        let waited_for = |_| {
            let dir = tempfile::tempdir().unwrap();
            let (temp, target) = (dir.path().join("temp"), dir.path().join("a.step"));
            fs::write(&temp, "new").unwrap();
            // A deleted file that is still open keeps its name, and access to it is denied.
            let deleted = File::options()
                .write(true)
                .create_new(true)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
                .open(&target)
                .unwrap();
            let open = File::open(&target).unwrap();
            drop(deleted);
            let error = File::create_new(&target).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::PermissionDenied);
            thread::scope(|scope| {
                scope.spawn(|| {
                    thread::sleep(Duration::from_millis(50));
                    drop(open);
                });
                place(&temp, &target, false).is_ok()
            })
        };
        // A virus scanner may keep the deleted file open for longer. Without waiting, none succeeds.
        assert!((0..5).any(waited_for));
    }

    #[cfg(windows)]
    #[test]
    fn pipes_and_devices_are_not_on_disk() {
        for (path, expected) in [
            (r"\\?\C:\a.step", true),
            (r"\\?\UNC\server\share\a.step", true),
            (r"\\?\UNC\localhost\pipe\name", false),
            (r"\\?\UNC\localhost\PIPE\name", false),
            (r"\\?\UNC\localhost\IPC$\name", false),
            (r"\\?\pipe\name", false),
            (r"\\.\pipe\name", false),
        ] {
            assert_eq!(is_on_disk(Path::new(path)), expected, "{path}");
        }
    }
}

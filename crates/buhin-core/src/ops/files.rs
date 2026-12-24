//! The rules for paths a caller gives (ARCHITECTURE section 5, "Conventions").

use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf, Prefix};

use uuid::Uuid;

use crate::error::{ConflictReason, Error, Result};
use crate::home::Home;
use crate::store::blobs::retry_transient;

const CHECK_SOURCE: &str = "Check that the path names an existing file that you may read.";
const NO_DIRECTORY: &str = "Create the directory first, or choose an existing one.";
const CHECK_DEST: &str =
    "Check that you may write to this directory and that no program has the file open.";
/// The start of the names that the web view gives its temporary files.
const DOWNLOAD: &[u8] = b"upload-";

/// Opens a regular file for reading, but none of the store's database.
///
/// `check_size` is the rule for its size in bytes; its first argument is `field`.
pub(super) fn open_source(
    home: &Home,
    field: &str,
    path: &str,
    check_size: impl FnOnce(&str, u64) -> Result<()>,
) -> Result<File> {
    let source = absolute(field, path)?;
    let unreadable = |error: io::Error| failed("read", source, &error).with_hint(CHECK_SOURCE);
    // Before it is opened, because opening or reading a pipe waits for its writer.
    let metadata = fs::metadata(source).map_err(unreadable)?;
    let canonical = source.canonicalize().map_err(unreadable)?;
    if !is_regular_file(&metadata, &canonical) {
        return Err(Error::io(format!("`{path}` is not a file")).with_hint(CHECK_SOURCE));
    }
    // Before it is opened as well: on Unix, closing any handle of a file drops all locks of this
    // process on it, SQLite's too, and another process could then write over its changes.
    if is_database(home, &metadata, &canonical) {
        return Err(Error::invalid_input(
            field,
            format!("`{field}` must not be a file of the store's database"),
        )
        .with_hint("Choose another file; the database is in use."));
    }
    check_size(field, metadata.len())?;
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
    // Windows would create the file before the colon and write to a hidden stream of it, and it
    // would leave out dots and spaces at the end.
    let name = target.file_name().unwrap_or_default().as_encoded_bytes();
    if cfg!(windows) && (name.contains(&b':') || matches!(name.last(), Some(b'.' | b' '))) {
        return Err(Error::invalid_input(
            "dest",
            "the file name in `dest` must not contain `:` or end with a dot or a space",
        )
        .with_hint("Choose another file name."));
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
    // The web view exports to a file of its own, which it removes when it was sent.
    let is_download =
        name.starts_with(DOWNLOAD) && home.tmp().canonicalize().is_ok_and(|tmp| tmp == directory);
    if directory.starts_with(root) && !is_download {
        return Err(inside_store());
    }

    let temp_name = format!(".buhin-{}.tmp", Uuid::now_v7());
    let temp = parent.join(&temp_name);
    let mut file = File::create_new(&temp).map_err(unwritable)?;
    let written = if !is_download && shows_in_store(home, &directory, &temp_name) {
        Err(inside_store())
    } else {
        // Only now, so that a file of the store is not reported as one that can be replaced.
        check_existing(&target, overwrite)
            .and_then(|()| write(&mut file))
            .and_then(|()| file.sync_all().map_err(unwritable))
    };
    // Windows neither renames nor removes an open file.
    drop(file);
    let placed = written.and_then(|()| place(&temp, &target, overwrite));
    if placed.is_err() {
        remove(&temp, |_| true);
    }
    placed.map(|()| target)
}

/// Refuses a target that exists, unless it is a file to overwrite.
fn check_existing(target: &Path, overwrite: bool) -> Result<()> {
    let Ok(metadata) = fs::symlink_metadata(target) else {
        return Ok(());
    };
    // A link counts as a file and is replaced itself, unless it leads to a directory.
    if target.is_dir() || !(metadata.is_file() || metadata.is_symlink()) {
        return Err(
            Error::io(format!("`{}` exists and is not a file", target.display()))
                .with_hint("Choose another `dest`."),
        );
    }
    if overwrite {
        Ok(())
    } else {
        Err(file_exists(target))
    }
}

/// Gives a finished file its name.
fn place(temp: &Path, target: &Path, overwrite: bool) -> Result<()> {
    let unwritable = |error: io::Error| failed("write", target, &error).with_hint(CHECK_DEST);
    if !overwrite {
        // A rename replaces what is there. An empty file that only one caller can create claims
        // the name first; a link would do the same, but not on every USB stick.
        // The empty file stays behind only if the process is killed between these two steps, or if
        // another program keeps it open for longer than the retries wait.
        // While another caller's rename replaces its claim, Windows denies access to the name.
        retry_transient(|| File::create_new(target)).map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists => file_exists(target),
            _ => unwritable(error),
        })?;
    }
    retry_transient(|| fs::rename(temp, target)).map_err(|error| {
        if !overwrite {
            remove(target, is_claim);
        }
        unwritable(error)
    })
}

/// Removes a file of a failed export while it `is_ours`.
///
/// Best effort: the error that made the export fail is the one to report.
fn remove(path: &Path, is_ours: impl Fn(&Metadata) -> bool) {
    let _ = retry_transient(|| {
        if is_ours(&fs::symlink_metadata(path)?) {
            fs::remove_file(path)
        } else {
            Ok(())
        }
    });
}

/// Whether this is still the empty file that claims a name.
///
/// Another export with `overwrite` may have replaced it with its finished file. Such a file is lost
/// only if it is empty itself, or if it arrives between this check and the removal.
fn is_claim(metadata: &Metadata) -> bool {
    metadata.is_file() && metadata.len() == 0
}

/// Whether what has this metadata and canonical path is a file of the store's database.
fn is_database(home: &Home, metadata: &Metadata, canonical: &Path) -> bool {
    ["", "-wal", "-shm"].iter().any(|suffix| {
        let mut file = home.database().into_os_string();
        file.push(suffix);
        is_same_file(metadata, canonical, Path::new(&file))
    })
}

#[cfg(unix)]
fn is_same_file(metadata: &Metadata, _canonical: &Path, other: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    // Unlike the path, this also shows a hard link and a second mount.
    fs::metadata(other)
        .is_ok_and(|other| (other.dev(), other.ino()) == (metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn is_same_file(_metadata: &Metadata, canonical: &Path, other: &Path) -> bool {
    other.canonicalize().is_ok_and(|other| other == canonical)
}

/// Whether what has this metadata and canonical path is a regular file.
fn is_regular_file(metadata: &Metadata, canonical: &Path) -> bool {
    // The metadata of Windows calls a pipe a file.
    metadata.is_file() && (!cfg!(windows) || is_on_disk(canonical))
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
    #[cfg(windows)]
    use crate::store::before_retry;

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

    #[test]
    fn only_an_empty_claim_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.step");
        fs::write(&target, "").unwrap();
        remove(&target, is_claim);
        assert!(!target.exists());
        fs::write(&target, "theirs").unwrap();
        remove(&target, is_claim);
        assert_eq!(fs::read(&target).unwrap(), b"theirs");
    }

    /// Opens a file as a program does that does not let others delete or rename it.
    #[cfg(windows)]
    fn open_without_delete(path: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;

        const FILE_SHARE_READ_WRITE: u32 = 0x3;
        File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ_WRITE)
            .open(path)
            .unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn a_name_denied_for_a_moment_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;

        const DELETE: u32 = 0x0001_0000;
        const FILE_SHARE_DELETE: u32 = 0x4;
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        let dir = tempfile::tempdir().unwrap();
        let (temp, target) = (dir.path().join("temp"), dir.path().join("a.step"));
        fs::write(&temp, "new").unwrap();
        // A deleted file that is still open keeps its name, and access to it is denied. Nothing is
        // shared but the deletion, so that no other program can keep the file open for longer.
        let mut options = File::options();
        options
            .write(true)
            .access_mode(DELETE)
            .share_mode(FILE_SHARE_DELETE);
        let deleted = options
            .clone()
            .create_new(true)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(&target)
            .unwrap();
        let open = options.open(&target).unwrap();
        drop(deleted);
        let error = File::create_new(&target).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
        before_retry::call(move || drop(open), || place(&temp, &target, false)).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
    }

    #[cfg(windows)]
    #[test]
    fn a_rename_waits_until_other_programs_close_the_files() {
        for (held, overwrite) in [("temp", false), ("temp", true), ("a.step", true)] {
            let dir = tempfile::tempdir().unwrap();
            let (temp, target) = (dir.path().join("temp"), dir.path().join("a.step"));
            fs::write(&temp, "new").unwrap();
            if overwrite {
                fs::write(&target, "old").unwrap();
            }
            let open = open_without_delete(&dir.path().join(held));
            before_retry::call(move || drop(open), || place(&temp, &target, overwrite)).unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert!(!temp.exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_removal_waits_until_other_programs_close_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.step");
        fs::write(&path, "").unwrap();
        let open = open_without_delete(&path);
        before_retry::call(move || drop(open), || remove(&path, is_claim));
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_export_removes_a_temporary_file_that_was_open() {
        use std::{cell::Cell, rc::Rc};

        let dir = tempfile::tempdir().unwrap();
        let home = Home::resolve(Some(dir.path().join("home"))).unwrap();
        let folder = dir.path().join("cad");
        fs::create_dir_all(home.root()).unwrap();
        fs::create_dir(&folder).unwrap();
        let open = Rc::new(Cell::new(None));
        let held = Rc::clone(&open);
        let export = || {
            write_dest(&home, folder.to_str().unwrap(), "a.step", false, |_| {
                let temp = fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
                held.set(Some(open_without_delete(&temp.path())));
                Err(Error::io("unplugged"))
            })
        };
        let error = before_retry::call(move || drop(open.take()), export).unwrap_err();
        assert_eq!(error.message(), "unplugged");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn an_export_that_fails_after_the_retries_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::resolve(Some(dir.path().join("home"))).unwrap();
        let folder = dir.path().join("cad");
        fs::create_dir_all(home.root()).unwrap();
        fs::create_dir(&folder).unwrap();
        let target = folder.join("a.step");

        // The old file is open until the end: the temporary file is removed.
        fs::write(&target, "old").unwrap();
        let open = open_without_delete(&target);
        let export = || write_dest(&home, target.to_str().unwrap(), "", true, |_| Ok(()));
        let error = before_retry::call(|| (), export).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        drop(open);
        fs::remove_file(&target).unwrap();

        // The temporary file is open until the end: the empty file that claims the name is removed.
        let temp = dir.path().join("temp");
        fs::write(&temp, "new").unwrap();
        let _open = open_without_delete(&temp);
        let error = before_retry::call(|| (), || place(&temp, &target, false)).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_export_keeps_the_file_that_replaced_its_claim() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, target) = (dir.path().join("temp"), dir.path().join("a.step"));
        fs::write(&temp, "ours").unwrap();
        // Open until the end, so every rename fails.
        let _open = open_without_delete(&temp);
        let claim = target.clone();
        let error = before_retry::call(
            move || fs::write(claim, "theirs").unwrap(),
            || place(&temp, &target, false),
        )
        .unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert_eq!(fs::read(&target).unwrap(), b"theirs");
    }

    #[test]
    fn a_directory_is_not_a_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        assert!(!is_regular_file(&fs::metadata(&path).unwrap(), &path));
    }

    #[cfg(windows)]
    #[test]
    fn pipes_and_devices_are_not_regular_files() {
        // Windows gives a pipe on a share the metadata of a file.
        let file = tempfile::NamedTempFile::new().unwrap();
        let metadata = fs::metadata(file.path()).unwrap();
        for (path, expected) in [
            (r"\\?\C:\a.step", true),
            (r"\\?\UNC\server\share\a.step", true),
            (r"\\?\UNC\localhost\pipe\name", false),
            (r"\\?\UNC\localhost\PIPE\name", false),
            (r"\\?\UNC\localhost\IPC$\name", false),
            (r"\\?\pipe\name", false),
            (r"\\.\pipe\name", false),
        ] {
            let regular = is_regular_file(&metadata, Path::new(path));
            assert_eq!(regular, expected, "{path}");
        }
    }
}

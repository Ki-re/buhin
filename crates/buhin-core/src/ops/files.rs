//! The rules for paths a caller gives (ARCHITECTURE section 5, "Conventions").

use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf, Prefix};

use uuid::Uuid;

use crate::error::{ConflictReason, Error, Result};
use crate::home::Home;
use crate::op::Env;
use crate::store::blobs::retry_transient;

const CHECK_SOURCE: &str = "Check that the path names an existing file that you may read.";
const CHECK_STORE_DISK: &str =
    "Check that the disk of the store works and has free space, then send the same call again.";
const NO_DIRECTORY: &str = "Create the directory first, or choose an existing one.";
const CHECK_DEST: &str =
    "Check that you may write to this directory and that no program has the file open.";
/// The start of the names that the web view gives its temporary files.
const DOWNLOAD: &[u8] = b"upload-";

/// How the errors of the writer name what its caller can change, and what the caller may do.
struct Caller {
    /// `details.field` of an error.
    field: &'static str,
    /// The destination, as the caller writes it.
    name: &'static str,
    /// How to replace a file that exists.
    replace: &'static str,
    /// Whether it may write a download of the web view into the store.
    downloads: bool,
}

const OPERATION: Caller = Caller {
    field: "dest",
    name: "dest",
    replace: "send `overwrite: true`",
    downloads: true,
};
const COMMAND_LINE: Caller = Caller {
    field: "out",
    name: "--out",
    replace: "add --force",
    downloads: false,
};

/// Opens a regular file for reading, but none of the store's database.
///
/// `check_size` is the rule for its size in bytes; its first argument is `field`. The stand-in of
/// the call is opened instead of `path`, which is then not judged, but errors still name `path`.
pub(super) fn open_source(
    env: &Env,
    field: &str,
    path: &str,
    check_size: impl FnOnce(&str, u64) -> Result<()>,
) -> Result<File> {
    let home = env.home();
    let source = match env.stand_in() {
        Some(stand_in) => stand_in,
        None => absolute(home, field, Path::new(path))?,
    };
    let unreadable =
        |error: io::Error| failed("read", Path::new(path), &error).with_hint(CHECK_SOURCE);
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
/// After an error there is no new file and an old one is unchanged. Returns the path, with the
/// separators of the platform. `filename` is a safe file name.
///
/// The stand-in of the call is written instead, also when it exists. `dest` and `overwrite` are
/// then not judged, because they are about a file of another machine, and `filename` is returned.
/// After an error the stand-in is removed.
pub(super) fn write_dest(
    env: &Env,
    dest: &str,
    filename: &str,
    overwrite: bool,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<PathBuf> {
    let dest = Path::new(dest);
    if let Some(stand_in) = env.stand_in() {
        let unwritable =
            |error: io::Error| failed("write", dest, &error).with_hint(CHECK_STORE_DISK);
        // The closure closes the file: Windows does not remove an open one.
        let written = File::create(stand_in)
            .map_err(unwritable)
            .and_then(|mut file| {
                write(&mut file)?;
                file.sync_all().map_err(unwritable)
            });
        if written.is_err() {
            remove(stand_in, |_| true);
        }
        return written.map(|()| filename.into());
    }
    let home = env.home();
    let path = write_file(home, &OPERATION, dest, Some(filename), overwrite, write)?;
    if cfg!(windows) {
        // Nothing is lost: `dest` and `filename` are text.
        return Ok(path.to_string_lossy().replace('/', r"\").into());
    }
    Ok(path)
}

/// Creates the file of `--out` with what `write` writes, under the rules for a destination.
///
/// The path is checked before `write` runs, and the file gets its name after it.
pub fn write_out(
    home: &Home,
    path: &Path,
    force: bool,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<()> {
    write_file(home, &COMMAND_LINE, path, None, force, write).map(drop)
}

/// Creates the file `path` or, when that is a directory, `filename` in it.
fn write_file(
    home: &Home,
    caller: &Caller,
    path: &Path,
    filename: Option<&str>,
    overwrite: bool,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<PathBuf> {
    let mut target = absolute(home, caller.field, path)?.to_owned();
    let last = path.as_os_str().as_encoded_bytes().last();
    if target.is_dir() {
        let Some(filename) = filename else {
            return Err(if is_in_store(home, &target) {
                inside_store(caller)
            } else {
                not_a_file(caller, &target)
            });
        };
        target.push(filename);
    } else if last.is_some_and(|last| std::path::is_separator(char::from(*last))) {
        return Err(no_directory(home, caller, path));
    }
    // Windows would create the file before the colon and write to a hidden stream of it, and it
    // would leave out dots and spaces at the end.
    let name = target.file_name().unwrap_or_default().as_encoded_bytes();
    if cfg!(windows) && (name.contains(&b':') || matches!(name.last(), Some(b'.' | b' '))) {
        return Err(Error::invalid_input(
            caller.field,
            format!(
                "the file name in `{}` must not contain `:` or end with a dot or a space",
                caller.name
            ),
        )
        .with_hint("Choose another file name."));
    }
    let unwritable = |error: io::Error| failed("write", &target, &error).with_hint(CHECK_DEST);

    let parent = target.parent().unwrap_or(&target);
    // With a separator at the end, because Windows finds a directory whose name is given with a
    // space at the end, but nothing in it.
    if !parent.join("").is_dir() {
        return Err(no_directory(home, caller, parent));
    }
    // A client of a remote store has no store that this could protect.
    let root = match home.root().canonicalize() {
        Ok(root) => Some(root),
        // A file at the place of the home, or above it, would be in the way of a later store.
        Err(error) if error.kind() == ErrorKind::NotFound && home.root().starts_with(&target) => {
            return Err(inside_store(caller));
        }
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(unwritable(error)),
    };
    let directory = parent.canonicalize().map_err(unwritable)?;
    // The web view exports to a file of its own, which it removes when it was sent.
    let is_download = caller.downloads
        && name.starts_with(DOWNLOAD)
        && home.tmp().canonicalize().is_ok_and(|tmp| tmp == directory);
    if root.is_some_and(|root| directory.starts_with(root)) && !is_download {
        return Err(inside_store(caller));
    }
    refuse_non_file(caller, &target)?;

    let temp_name = format!(".buhin-{}.tmp", Uuid::now_v7());
    let temp = parent.join(&temp_name);
    let mut file = File::create_new(&temp).map_err(unwritable)?;
    let written = if !is_download && shows_in_store(home, &directory, &temp_name) {
        Err(inside_store(caller))
    } else {
        // Only now, so that a file of the store is not reported as one that can be replaced.
        check_existing(caller, &target, overwrite)
            .and_then(|()| write(&mut file))
            .and_then(|()| file.sync_all().map_err(unwritable))
    };
    // Windows neither renames nor removes an open file.
    drop(file);
    let placed = written.and_then(|()| place(caller, &temp, &target, overwrite));
    if placed.is_err() {
        remove(&temp, |_| true);
    }
    placed.map(|()| target)
}

/// Whether `target` names a Windows device namespace path such as `C:\dir\NUL`.
fn is_windows_device(target: &Path) -> bool {
    cfg!(windows)
        && std::path::absolute(target).is_ok_and(|abs| {
            matches!(
                abs.components().next(),
                Some(Component::Prefix(prefix))
                    if matches!(prefix.kind(), Prefix::DeviceNS(_))
            )
        })
}

/// Whether `metadata` and `target` describe a regular file on disk, not a directory or device.
fn is_regular_target(metadata: &Metadata, target: &Path) -> bool {
    metadata.is_file()
        && (!cfg!(windows)
            || match target.canonicalize() {
                Ok(canonical) => is_on_disk(&canonical),
                Err(_) => true,
            })
}

/// What exists at a destination path before a write replaces or claims it.
enum TargetKind {
    Missing,
    Regular(Metadata),
    Symlink,
}

/// Inspects `target`, refusing devices and non-file targets.
///
/// When `defer_errors` is true, non-`NotFound` lookup errors are treated as `Missing` so that
/// `shows_in_store` runs before reporting them.
fn inspect_target(caller: &Caller, target: &Path, defer_errors: bool) -> Result<TargetKind> {
    if is_windows_device(target) {
        return Err(not_a_file(caller, target));
    }
    let metadata = match retry_transient(|| fs::symlink_metadata(target)) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound || defer_errors => {
            return Ok(TargetKind::Missing);
        }
        // A name that cannot be looked up, such as one that is too long, cannot be created either.
        Err(error) => return Err(failed("write", target, &error).with_hint(CHECK_DEST)),
    };
    if metadata.is_symlink() {
        // A link counts as a file and is replaced itself, unless its target exists and is not a file.
        match retry_transient(|| fs::metadata(target)) {
            Ok(pointed) if !is_regular_target(&pointed, target) => Err(not_a_file(caller, target)),
            Ok(_) => Ok(TargetKind::Symlink),
            Err(error) if error.kind() == ErrorKind::NotFound || defer_errors => {
                Ok(TargetKind::Symlink)
            }
            Err(error) => Err(failed("write", target, &error).with_hint(CHECK_DEST)),
        }
    } else if is_regular_target(&metadata, target) {
        Ok(TargetKind::Regular(metadata))
    } else {
        Err(not_a_file(caller, target))
    }
}

/// Refuses a target that exists and is not a regular file, before creating a temporary file.
fn refuse_non_file(caller: &Caller, target: &Path) -> Result<()> {
    inspect_target(caller, target, true).map(drop)
}

/// Refuses a target that exists, unless it is a writable file to overwrite.
fn check_existing(caller: &Caller, target: &Path, overwrite: bool) -> Result<()> {
    let target_kind = inspect_target(caller, target, false)?;
    match target_kind {
        TargetKind::Missing => Ok(()),
        TargetKind::Regular(metadata)
            if overwrite && cfg!(windows) && metadata.permissions().readonly() =>
        {
            Err(
                Error::io(format!("the file `{}` is read-only", target.display())).with_hint(
                    format!(
                        "Remove the read-only attribute or choose another `{}`.",
                        caller.name
                    ),
                ),
            )
        }
        TargetKind::Regular(_) | TargetKind::Symlink if overwrite => Ok(()),
        TargetKind::Regular(_) | TargetKind::Symlink => Err(file_exists(caller, target)),
    }
}

/// Gives a finished file its name.
fn place(caller: &Caller, temp: &Path, target: &Path, overwrite: bool) -> Result<()> {
    let refused = |error: io::Error| match error.kind() {
        ErrorKind::AlreadyExists if !overwrite => file_exists(caller, target),
        _ => failed("write", target, &error).with_hint(CHECK_DEST),
    };
    if !overwrite {
        // A rename replaces what is there. An empty file that only one caller can create claims
        // the name first; a link would do the same, but not on every USB stick.
        // The empty file stays behind only if the process is killed between these two steps, or if
        // another program keeps it open for longer than the retries wait.
        // While another caller's rename replaces its claim, Windows denies access to the name.
        retry_transient(|| File::create_new(target)).map_err(refused)?;
    }
    retry_transient(|| {
        // Others can write to the claim or replace it while this waits. What cannot be told apart
        // from the claim is replaced: another empty file, and one that arrives after this check.
        if !overwrite && fs::symlink_metadata(target).is_ok_and(|found| !is_claim(&found)) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        fs::rename(temp, target)
    })
    .map_err(|error| {
        if !overwrite {
            remove(target, is_claim);
        }
        refused(error)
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
    let in_known_root = directory
        .ancestors()
        .filter_map(|ancestor| directory.strip_prefix(ancestor).ok())
        .any(|rest| {
            starts
                .iter()
                .any(|start| start.join(rest).join(name).exists())
        });
    in_known_root || shows_in_blob_fan_out(home, name)
}

/// Whether `name` appears in any blob fan-out directory, such as one mounted under another name.
fn shows_in_blob_fan_out(home: &Home, name: &str) -> bool {
    let Ok(entries) = fs::read_dir(home.blobs()) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_type()
            .is_ok_and(|kind| kind.is_dir() || kind.is_symlink())
            && entry.path().join(name).exists()
    })
}

/// Whether the canonical path of what exists there is inside the store.
fn is_in_store(home: &Home, path: &Path) -> bool {
    let root = home.root().canonicalize();
    root.is_ok_and(|root| path.canonicalize().is_ok_and(|path| path.starts_with(root)))
}

fn inside_store(caller: &Caller) -> Error {
    Error::invalid_input(
        caller.field,
        format!(
            "`{}` must not be inside the directory of the store",
            caller.name
        ),
    )
    .with_hint("Choose a directory of your project.")
}

/// The error for a directory that does not exist, which nobody should create in the store.
fn no_directory(home: &Home, caller: &Caller, directory: &Path) -> Error {
    // With a separator at the end, as in `write_file`.
    let mut existing = directory.ancestors().filter(|path| path.join("").is_dir());
    if existing.next().is_some_and(|path| is_in_store(home, path)) {
        return inside_store(caller);
    }
    Error::io(format!("there is no directory `{}`", directory.display())).with_hint(NO_DIRECTORY)
}

fn not_a_file(caller: &Caller, target: &Path) -> Error {
    Error::io(format!("`{}` exists and is not a file", target.display()))
        .with_hint(format!("Give the path of a file for `{}`.", caller.name))
}

/// Accepts an absolute path on a drive, without a call to the file system: Windows offers the
/// sign-in of the user to the machine of a share as soon as it is asked about a path there.
///
/// The path is judged and used as it was sent. One that starts with a drive stays on that drive
/// however Windows reads the rest: `..` cannot leave the root of a drive, and the long form is
/// taken literally. So the path and every ancestor of it are there. Nothing else is accepted.
fn absolute<'a>(home: &Home, field: &str, path: &'a Path) -> Result<&'a Path> {
    if !path.is_absolute() {
        return Err(
            Error::invalid_input(field, format!("`{field}` must be an absolute path"))
                .with_hint("Send the full path of the file, starting at the root of the disk."),
        );
    }
    // Other systems have no prefix.
    let is_elsewhere = matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    );
    // The user may keep the store on a share, and the web view its temporary files in the store.
    let is_in_share_tmp = path.parent() == Some(&home.tmp())
        && matches!(path.components().next_back(), Some(Component::Normal(_)));
    if is_elsewhere && !is_in_share_tmp {
        return Err(Error::invalid_input(
            field,
            format!("`{field}` must be on a local disk; a share or a device is not opened"),
        )
        .with_hint(
            r"Send a path that starts with a drive, such as `C:\dir\file`. For a share, copy the file to a local disk or map the share to a drive letter first.",
        ));
    }
    Ok(path)
}

fn file_exists(caller: &Caller, target: &Path) -> Error {
    Error::conflict(
        ConflictReason::FileExists,
        format!("the file `{}` exists", target.display()),
    )
    .with_hint(format!(
        "Choose another `{}`, or {} to replace the file.",
        caller.name, caller.replace
    ))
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

    /// A call without a stand-in.
    fn write_dest(
        home: &Home,
        dest: &str,
        filename: &str,
        overwrite: bool,
        write: impl FnOnce(&mut File) -> Result<()>,
    ) -> Result<PathBuf> {
        super::write_dest(&Env::new(home), dest, filename, overwrite, write)
    }

    /// A home, and a directory beside it for the files of a caller.
    fn setup() -> (tempfile::TempDir, Home, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::resolve(Some(dir.path().join("home"))).unwrap();
        fs::create_dir_all(home.tmp()).unwrap();
        let folder = dir.path().join("cad");
        fs::create_dir(&folder).unwrap();
        (dir, home, folder)
    }

    #[test]
    fn the_errors_of_an_operation_name_its_fields() {
        let (_dir, home, folder) = setup();
        let old = folder.join("old");
        fs::write(&old, "old").unwrap();
        fs::create_dir(folder.join("sub")).unwrap();
        let missing = folder.join("missing");
        let export = |dest: &Path, filename: &str| {
            let dest = dest.to_str().unwrap();
            let error = write_dest(&home, dest, filename, false, |_| panic!("called")).unwrap_err();
            (error.message().to_owned(), error.hint().unwrap().to_owned())
        };
        for (dest, message, hint) in [
            (
                old.clone(),
                format!("the file `{}` exists", old.display()),
                "Choose another `dest`, or send `overwrite: true` to replace the file.",
            ),
            (
                folder.clone(),
                format!(
                    "`{}` exists and is not a file",
                    folder.join("sub").display()
                ),
                "Give the path of a file for `dest`.",
            ),
            (
                home.root().join("x"),
                "`dest` must not be inside the directory of the store".to_owned(),
                "Choose a directory of your project.",
            ),
            (
                missing.join("x"),
                format!("there is no directory `{}`", missing.display()),
                "Create the directory first, or choose an existing one.",
            ),
            (
                PathBuf::from("x"),
                "`dest` must be an absolute path".to_owned(),
                "Send the full path of the file, starting at the root of the disk.",
            ),
        ] {
            assert_eq!(export(&dest, "sub"), (message, hint.to_owned()));
        }
        if cfg!(windows) {
            let (message, hint) = export(&folder.join("ab:c"), "");
            assert_eq!(
                message,
                "the file name in `dest` must not contain `:` or end with a dot or a space"
            );
            assert_eq!(hint, "Choose another file name.");
        }
    }

    #[test]
    fn the_errors_of_the_command_line_name_its_options() {
        let (_dir, home, folder) = setup();
        let old = folder.join("old");
        fs::write(&old, "old").unwrap();
        let export = |path: &Path, force| {
            let error = write_out(&home, path, force, |_| panic!("called")).unwrap_err();
            let hint = error.hint().unwrap();
            for text in [error.message(), hint] {
                assert!(
                    !text.contains("dest") && !text.contains("overwrite"),
                    "{text}"
                );
            }
            (error.code(), hint.to_owned())
        };
        assert_eq!(
            export(&old, false),
            (
                ErrorCode::Conflict,
                "Choose another `--out`, or add --force to replace the file.".to_owned()
            )
        );
        for force in [false, true] {
            assert_eq!(
                export(&folder, force),
                (
                    ErrorCode::Io,
                    "Give the path of a file for `--out`.".to_owned()
                )
            );
            assert_eq!(export(home.root(), force).0, ErrorCode::InvalidInput);
            // A name that is too long is noticed before `write` runs.
            assert_eq!(
                export(&folder.join("x".repeat(300)), force).0,
                ErrorCode::Io
            );
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn a_home_that_does_not_exist_protects_nothing() {
        use std::io::{Read, Write};

        let (dir, _, folder) = setup();
        let home = Home::resolve(Some(dir.path().join("none"))).unwrap();
        let path = folder.join("a");
        let text = path.to_str().unwrap();
        write_out(&home, &path, false, |file| {
            file.write_all(b"out").map_err(|e| Error::io(e.to_string()))
        })
        .unwrap();
        let mut read = String::new();
        open_source(&Env::new(&home), "path", text, |_, _| Ok(()))
            .unwrap()
            .read_to_string(&mut read)
            .unwrap();
        assert_eq!(read, "out");
        write_dest(&home, text, "", true, |_| Ok(())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"");

        // The directory of a destination is not created, not even the home.
        let inside = home.root().join("a");
        let error = write_out(&home, &inside, false, |_| panic!("called")).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert!(!home.root().exists());
    }

    #[test]
    fn the_place_of_a_home_that_does_not_exist_is_kept_free() {
        let (dir, _, _) = setup();
        let above = dir.path().join("gone");
        let home = Home::resolve(Some(above.join("home"))).unwrap();
        let direct = Home::resolve(Some(above.clone())).unwrap();
        for home in [&home, &direct] {
            for force in [false, true] {
                let text = above.to_str().unwrap();
                for (error, field) in [
                    (write_out(home, &above, force, |_| panic!("called")), "out"),
                    (
                        write_dest(home, text, "", force, |_| panic!("called")).map(drop),
                        "dest",
                    ),
                ] {
                    let error = error.unwrap_err();
                    assert_eq!(error.code(), ErrorCode::InvalidInput);
                    assert_eq!(error.details()["field"], field);
                }
            }
        }
        assert!(!above.exists());
        // A name that only begins the same is another place.
        write_out(&home, &dir.path().join("go"), false, |_| Ok(())).unwrap();
    }

    #[test]
    fn a_home_that_cannot_be_looked_up_is_an_error() {
        let (dir, _, folder) = setup();
        // A name that is too long is another error than one that is not there.
        let home = Home::resolve(Some(dir.path().join("x".repeat(300)))).unwrap();
        let path = folder.join("a");
        for error in [
            write_out(&home, &path, false, |_| panic!("called")).unwrap_err(),
            write_dest(&home, path.to_str().unwrap(), "", false, |_| {
                panic!("called")
            })
            .unwrap_err(),
        ] {
            assert_eq!(error.code(), ErrorCode::Io);
        }
        assert!(!path.exists());
    }

    #[test]
    fn only_an_operation_writes_a_download_into_the_store() {
        let (_dir, home, _) = setup();
        let download = home.tmp().join("upload-1");
        let error = write_out(&home, &download, true, |_| Ok(())).unwrap_err();
        assert_eq!(error.details()["field"], "out");
        assert!(!download.exists());
        write_dest(&home, download.to_str().unwrap(), "", false, |_| Ok(())).unwrap();
        assert!(download.exists());
    }

    #[test]
    fn a_failure_halfway_keeps_the_old_file() {
        use std::io::Write;

        fn fail(file: &mut File) -> Result<()> {
            file.write_all(b"half").unwrap();
            Err(Error::io("unplugged"))
        }
        let (_dir, home, folder) = setup();
        let (old, new) = (folder.join("old"), folder.join("new"));
        fs::write(&old, "old").unwrap();
        for path in [&old, &new] {
            let error = write_out(&home, path, true, fail).unwrap_err();
            assert_eq!(error.message(), "unplugged");
            let error = write_dest(&home, path.to_str().unwrap(), "", true, fail).unwrap_err();
            assert_eq!(error.message(), "unplugged");
        }
        assert_eq!(fs::read(&old).unwrap(), b"old");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn a_failed_rename_gives_the_name_back() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.step");
        let error = place(&OPERATION, &dir.path().join("missing"), &target, false).unwrap_err();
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
        assert!(shows_in_store(&home, &mount, "new"));
        assert!(!shows_in_store(&home, &mount, "other"));
    }

    #[test]
    fn a_mounted_blob_directory_under_another_name_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::resolve(Some(dir.path().join("home"))).unwrap();
        let fan_out = home.blobs().join("ab");
        fs::create_dir_all(&fan_out).unwrap();
        let marker = fan_out.join("new");
        fs::write(&marker, "").unwrap();
        let exports = dir.path().join("exports");
        assert!(shows_in_store(&home, &exports, "new"));
        assert!(!shows_in_store(&home, &exports, "other"));
        fs::remove_file(&marker).unwrap();
        assert!(!shows_in_store(&home, &exports, "new"));
    }

    #[cfg(unix)]
    #[test]
    fn a_device_or_link_to_a_device_is_not_replaced() {
        let (_dir, home, folder) = setup();
        let link = folder.join("link");
        std::os::unix::fs::symlink("/dev/null", &link).unwrap();
        for path in [link.as_path(), Path::new("/dev/null")] {
            for overwrite in [false, true] {
                for error in [
                    write_dest(&home, path.to_str().unwrap(), "", overwrite, |_| {
                        panic!("called")
                    })
                    .unwrap_err(),
                    write_out(&home, path, overwrite, |_| panic!("called")).unwrap_err(),
                ] {
                    assert_eq!(error.code(), ErrorCode::Io);
                    assert!(error.message().contains("is not a file"), "{error}");
                    assert!(
                        error.hint().unwrap().contains("Give the path of a file"),
                        "{error}"
                    );
                }
            }
        }
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);

        // A dangling link and a link to a regular file still behave as existing files.
        let dangling = folder.join("dangling");
        std::os::unix::fs::symlink(folder.join("missing"), &dangling).unwrap();
        let regular_target = folder.join("target");
        fs::write(&regular_target, "target").unwrap();
        let regular_link = folder.join("regular_link");
        std::os::unix::fs::symlink(&regular_target, &regular_link).unwrap();

        for path in [&dangling, &regular_link] {
            let error = write_dest(&home, path.to_str().unwrap(), "", false, |_| {
                panic!("called")
            })
            .unwrap_err();
            assert_eq!(error.code(), ErrorCode::Conflict);
            let error = write_out(&home, path, false, |_| panic!("called")).unwrap_err();
            assert_eq!(error.code(), ErrorCode::Conflict);
        }
        write_dest(&home, dangling.to_str().unwrap(), "", true, |_| Ok(())).unwrap();
        assert!(fs::symlink_metadata(&dangling).unwrap().is_file());
        write_out(&home, &regular_link, true, |_| Ok(())).unwrap();
        assert!(fs::symlink_metadata(&regular_link).unwrap().is_file());
        assert_eq!(fs::read_to_string(&regular_target).unwrap(), "target");
    }

    #[cfg(windows)]
    #[test]
    fn a_device_path_in_a_directory_is_refused_as_not_a_file() {
        let (_dir, home, folder) = setup();
        let path = folder.join("NUL");
        for overwrite in [false, true] {
            for error in [
                write_dest(&home, path.to_str().unwrap(), "", overwrite, |_| {
                    panic!("called")
                })
                .unwrap_err(),
                write_out(&home, &path, overwrite, |_| panic!("called")).unwrap_err(),
            ] {
                assert_eq!(error.code(), ErrorCode::Io);
                assert!(error.message().contains("is not a file"), "{error}");
                assert!(
                    error.hint().unwrap().contains("Give the path of a file"),
                    "{error}"
                );
            }
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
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
        before_retry::call(
            move || drop(open),
            || place(&OPERATION, &temp, &target, false),
        )
        .unwrap();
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
            before_retry::call(
                move || drop(open),
                || place(&OPERATION, &temp, &target, overwrite),
            )
            .unwrap();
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
        let error =
            before_retry::call(|| (), || place(&OPERATION, &temp, &target, false)).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_replaced_the_claim_is_kept() {
        // Whether the rename becomes possible while it is retried, or not.
        for released in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let (temp, target) = (dir.path().join("temp"), dir.path().join("a.step"));
            fs::write(&temp, "ours").unwrap();
            let mut open = Some(open_without_delete(&temp));
            let mut held = None;
            if !released {
                held = open.take();
            }
            let claim = target.clone();
            let replace = move || {
                fs::write(claim, "theirs").unwrap();
                drop(open);
            };
            let export = || place(&OPERATION, &temp, &target, false);
            let error = before_retry::call(replace, export).unwrap_err();
            assert_eq!(error.details()["reason"], "file_exists");
            assert_eq!(fs::read(&target).unwrap(), b"theirs");
            drop(held);
        }
    }

    #[cfg(windows)]
    #[test]
    fn only_a_path_on_a_drive_is_accepted() {
        const RELATIVE: &str = "`path` must be an absolute path";
        const ELSEWHERE: &str = "`path` must be on a local disk; a share or a device is not opened";
        let home = Home::resolve(Some(PathBuf::from(r"C:\home"))).unwrap();
        // Only text: nothing here reaches the file system.
        for (paths, refusal) in [
            (
                &[
                    r"C:\x",
                    "C:/x",
                    r"c:\x",
                    r"\\?\C:\x",
                    r"\\?\c:\x",
                    // A device, but of this computer.
                    r"C:\x\NUL",
                ][..],
                None,
            ),
            (
                &[
                    r"\\host.invalid\share\x",
                    "//host.invalid/share/x",
                    r"\/host.invalid\share\x",
                    r"\\host.invalid\share",
                    r"\\?\UNC\host.invalid\share\x",
                    r"\\?\unc\host.invalid\share\x",
                    "//?/UNC/host.invalid/share/x",
                    r"\\?\UNC/host.invalid/share/x",
                    r"\\.\UNC\host.invalid\share\x",
                    r"\\?\GLOBALROOT\Device\Mup\host.invalid\share\x",
                    r"\\.\pipe\x",
                    r"\\.\C:\x",
                    r"\\.\NUL",
                    r"\\?\Volume{0}\x",
                    r"\\?\C:/x",
                    // Shares by their text, although Windows reads some of them as a drive.
                    "//?/C:/x",
                    "//?/c:/x",
                    "//?/UNC/../C:/x",
                    "//?/C:/../UNC/host.invalid/share/x",
                    "//?/UNC/host.invalid/share/../../../Q:/missing/x",
                    // Windows leaves out the name of these shares.
                    r"\\host.invalid\.",
                    r"\\host.invalid\..",
                    r"\\host.invalid\...",
                    r"\\host.invalid\ ",
                    r"\\host.invalid\. ",
                    "//host.invalid/.",
                    "//host.invalid/..",
                    "//host.invalid/...",
                    "//host.invalid/ ",
                    "//host.invalid/./..",
                ],
                Some(ELSEWHERE),
            ),
            (
                &[
                    r"\\host.invalid",
                    r"\\host.invalid\",
                    r"\\host.invalid\\share\x",
                    r"\\\host.invalid\share\x",
                    r"\??\UNC\host.invalid\share\x",
                    "C:x",
                    r"\x",
                ],
                Some(RELATIVE),
            ),
        ] {
            for path in paths {
                let error = absolute(&home, "path", Path::new(path)).err();
                assert_eq!(error.as_ref().map(Error::message), refusal, "{path}");
                let code = error.as_ref().map(Error::code);
                assert_eq!(code, refusal.map(|_| ErrorCode::InvalidInput), "{path}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn an_accepted_path_is_returned_unchanged() {
        let home = Home::resolve(Some(PathBuf::from(r"C:\home"))).unwrap();
        // The writer refuses such names, so it has to see them.
        for path in [r"C:\x.", r"C:\x ", "C:/a/../x ", r"\\?\C:\x.", r"\\?\C:\x "] {
            let used = absolute(&home, "path", Path::new(path)).unwrap();
            assert_eq!(used.as_os_str(), path);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_read_only_target_is_refused_before_writing() {
        let (_dir, home, folder) = setup();
        let target = folder.join("locked.step");
        fs::write(&target, "old").unwrap();
        let mut permissions = fs::metadata(&target).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&target, permissions).unwrap();

        let error = write_dest(&home, target.to_str().unwrap(), "", true, |_| {
            panic!("write must not run for a read-only target")
        })
        .unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert!(error.message().contains("read-only"), "{error}");
        assert!(error.hint().unwrap().contains("`dest`"), "{error}");

        let error = write_out(&home, &target, true, |_| {
            panic!("write must not run for a read-only target")
        })
        .unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert!(error.hint().unwrap().contains("`--out`"), "{error}");
        assert_eq!(fs::read(&target).unwrap(), b"old");

        // Clear read-only so tempdir cleanup succeeds cleanly.
        let mut permissions = fs::metadata(&target).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&target, permissions).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn the_temporary_files_of_a_home_on_a_share_are_accepted() {
        let home = Home::resolve(Some(PathBuf::from(r"\\host.invalid\share\home"))).unwrap();
        assert!(absolute(&home, "path", &home.tmp().join("upload-1")).is_ok());
        for path in [
            home.root().join("x"),
            home.tmp().join("a").join("x"),
            home.tmp().join(".."),
            home.tmp().join("."),
            PathBuf::from(r"\\host.invalid\share\x"),
        ] {
            assert!(absolute(&home, "path", &path).is_err(), "{path:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_share_is_refused_with_a_hint() {
        let home = Home::resolve(Some(PathBuf::from(r"C:\home"))).unwrap();
        for field in ["path", "dest", "out"] {
            let path = Path::new(r"\\host.invalid\share\x");
            let error = absolute(&home, field, path).unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput);
            assert_eq!(error.details()["field"], field);
            assert_eq!(
                error.message(),
                format!("`{field}` must be on a local disk; a share or a device is not opened")
            );
            assert_eq!(
                error.hint().unwrap(),
                "Send a path that starts with a drive, such as `C:\\dir\\file`. For a share, copy \
                 the file to a local disk or map the share to a drive letter first."
            );
        }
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
            (r"\\?\UNC\host.invalid\share\a.step", true),
            (r"\\?\UNC\host.invalid\pipe\name", false),
            (r"\\?\UNC\host.invalid\PIPE\name", false),
            (r"\\?\UNC\host.invalid\IPC$\name", false),
            (r"\\?\pipe\name", false),
            (r"\\.\pipe\name", false),
        ] {
            let regular = is_regular_file(&metadata, Path::new(path));
            assert_eq!(regular, expected, "{path}");
        }
    }
}

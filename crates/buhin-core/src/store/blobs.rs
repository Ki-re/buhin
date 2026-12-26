//! Attachment contents, one file per distinct content (ARCHITECTURE section 2, "Blobs").

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::corrupt;
use crate::error::{Error, Result};
use crate::home::Home;
use crate::text::hex;
use crate::validate::MAX_FILE_BYTES;

/// Nothing still writes to a temp file this old.
const STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const ACCESS_ATTEMPTS: u64 = 10;

/// The files that hold attachment contents, named by their SHA-256. None is replaced or deleted.
#[derive(Debug, Clone)]
pub struct BlobStore {
    home: Home,
}

/// A staging file, removed when it goes out of scope.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        // A file that stays behind is swept later.
        let _ = retry_transient(|| fs::remove_file(&self.0));
    }
}

impl BlobStore {
    /// The blobs of the store in `home`.
    pub fn new(home: &Home) -> Self {
        Self { home: home.clone() }
    }

    /// Stores what `reader` gives and returns its SHA-256 and size.
    ///
    /// `field` is the input field an error about the content names. Call this before the
    /// transaction that refers to the blob.
    pub fn put(&self, reader: impl Read, field: &str) -> Result<(String, u64)> {
        self.put_limited(reader, field, MAX_FILE_BYTES)
    }

    /// Opens the content with this hash.
    pub fn open(&self, sha256: &str) -> Result<File> {
        let blob = self.home.blob(sha256)?;
        retry_transient(|| File::open(&blob)).map_err(|error| match error.kind() {
            ErrorKind::NotFound => corrupt(format!("the content `{sha256}` is missing")),
            _ => failed("read the content", &error),
        })
    }

    /// Whether there is content with this hash.
    pub fn exists(&self, sha256: &str) -> Result<bool> {
        let blob = self.home.blob(sha256)?;
        retry_transient(|| blob.try_exists())
            .map_err(|error| failed("look for the content", &error))
    }

    /// The size the content with this hash really has.
    pub(super) fn size(&self, sha256: &str) -> Result<u64> {
        let metadata = self.open(sha256)?.metadata();
        Ok(metadata
            .map_err(|error| failed("read the content", &error))?
            .len())
    }

    /// The hash the content with this name really has.
    pub(super) fn rehash(&self, sha256: &str) -> Result<String> {
        let mut file = self.open(sha256)?;
        let (hash, _) = copy_hashing(&mut file, &mut io::sink(), "sha256", u64::MAX)?;
        Ok(hash)
    }

    fn put_limited(&self, mut reader: impl Read, field: &str, limit: u64) -> Result<(String, u64)> {
        self.sweep();
        // Declared before the file: Windows removes only a closed one.
        let temp = TempFile(self.home.tmp().join(Uuid::now_v7().to_string()));
        let mut file =
            File::create_new(&temp.0).map_err(|error| failed("create a temporary file", &error))?;
        let (hash, size) = copy_hashing(&mut reader, &mut file, field, limit)?;
        file.sync_all()
            .map_err(|error| failed("write the content", &error))?;
        drop(file);

        let blob = self.home.blob(&hash)?;
        install(&temp.0, &blob)?;
        Ok((hash, size))
    }

    /// Removes the temp files that killed processes left. Best effort: the next call tries again.
    ///
    /// Anything else is not ours: the directory can have files of others, or be a link to theirs.
    /// `std` has no safe `openat` + `fdopendir` without `unsafe`, so a narrow window remains
    /// between checking `tmp` and listing it; it reaches only old UUID-named regular files.
    fn sweep(&self) {
        let tmp = self.home.tmp();
        if !fs::symlink_metadata(&tmp).is_ok_and(|metadata| metadata.is_dir()) {
            return;
        }
        let now = SystemTime::now();
        for entry in fs::read_dir(tmp).into_iter().flatten().flatten() {
            // Use `file_type` and `symlink_metadata` so a symlink inside `tmp` is never followed.
            let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
            let stale = is_file
                && fs::symlink_metadata(entry.path())
                    .and_then(|metadata| Ok((metadata.is_file(), metadata.modified()?)))
                    .is_ok_and(|(is_file, at)| {
                        is_file && now.duration_since(at).is_ok_and(|age| age > STALE_AFTER)
                    });
            if stale && entry.file_name().to_str().is_some_and(is_temp_name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Whether `put_limited` names its temp files like this; the parser takes other spellings too.
fn is_temp_name(name: &str) -> bool {
    Uuid::try_parse(name).is_ok_and(|id| id.to_string() == name)
}

/// Copies at most `limit` bytes and returns their SHA-256 and number.
fn copy_hashing(
    reader: &mut impl Read,
    writer: &mut impl Write,
    field: &str,
    limit: u64,
) -> Result<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut size = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => return Ok((hex(&hasher.finalize()), size)),
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(failed("read the content", &error)),
        };
        size += count as u64;
        if size > limit {
            return Err(Error::invalid_input(
                field,
                format!("`{field}` must be a file of at most {limit} bytes"),
            ));
        }
        let chunk = buffer.get(..count).unwrap_or_default();
        hasher.update(chunk);
        writer
            .write_all(chunk)
            .map_err(|error| failed("write the content", &error))?;
    }
}

/// Links a finished temp file into its place, unless the same content is already there.
fn install(temp: &Path, blob: &Path) -> Result<()> {
    let not_stored = |error: io::Error| failed("store the content", &error);
    let Some(fan_out) = blob.parent() else {
        return Err(not_stored(ErrorKind::InvalidInput.into()));
    };
    fs::create_dir_all(fan_out).map_err(not_stored)?;
    retry_transient(|| {
        // Unlike a rename, a link never replaces what is there.
        fs::hard_link(temp, blob).or_else(|error| {
            if blob.try_exists()? {
                Ok(())
            } else {
                Err(error)
            }
        })
    })
    .map_err(|error| {
        not_stored(error).with_hint(
            "The store needs a file system with hard links, such as NTFS, ext4 or APFS; FAT and \
             exFAT have none. If it is on one without them, move it to another disk and set \
             BUHIN_HOME to its new place.",
        )
    })?;
    // Also when the blob was there: its writer may not have got this far, and the row that
    // refers to the blob must not become durable before the blob's name does.
    if cfg!(unix) {
        for dir in [Some(fan_out), fan_out.parent()].into_iter().flatten() {
            File::open(dir)
                .and_then(|dir| dir.sync_all())
                .map_err(not_stored)?;
        }
    }
    Ok(())
}

/// Repeats an access to a file that Windows denies for a moment: while a virus
/// scanner has the file open, for example.
pub fn retry_transient<T>(mut access: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempt = 1;
    loop {
        match access() {
            Err(error) if is_transient(&error) && attempt < ACCESS_ATTEMPTS => {
                #[cfg(test)]
                super::before_retry::run();
                thread::sleep(Duration::from_millis(10 * attempt));
                attempt += 1;
            }
            result => return result,
        }
    }
}

fn is_transient(error: &io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    cfg!(windows)
        && matches!(
            error.raw_os_error(),
            Some(ACCESS_DENIED | SHARING_VIOLATION)
        )
}

fn failed(action: &str, error: &io::Error) -> Error {
    Error::io(format!("cannot {action}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::testkit::{TestHome, assert_store_consistent};

    fn temp_files(home: &TestHome) -> usize {
        fs::read_dir(home.home().tmp()).unwrap().count()
    }

    #[test]
    fn content_over_the_limit_is_rejected() {
        let home = TestHome::new();
        let buhin = home.open();
        let blobs = buhin.env().blobs();
        let error = blobs
            .put_limited([0; 11].as_slice(), "path", 10)
            .unwrap_err();
        assert_eq!(error.code(), ErrorCode::InvalidInput);
        assert_eq!(error.details()["field"], "path");
        assert_eq!(temp_files(&home), 0);
        blobs.put_limited([0; 10].as_slice(), "path", 10).unwrap();
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_failing_reader_leaves_nothing() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("unplugged"))
            }
        }
        let home = TestHome::new();
        let buhin = home.open();
        let reader = b"some content".chain(Broken);
        let error = buhin.env().blobs().put(reader, "path").unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert_eq!(temp_files(&home), 0);
        assert_store_consistent(home.home());
    }

    #[cfg(windows)]
    #[test]
    fn a_blob_denied_for_a_moment_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;

        use crate::store::before_retry;

        let home = TestHome::new();
        let buhin = home.open();
        let blobs = buhin.env().blobs();
        let (hash, _) = blobs.put(b"x".as_slice(), "path").unwrap();
        let exclusive = File::options()
            .read(true)
            .share_mode(0)
            .open(home.home().blob(&hash).unwrap())
            .unwrap();
        before_retry::call(move || drop(exclusive), || blobs.open(&hash)).unwrap();
        assert_store_consistent(home.home());
    }

    #[test]
    fn an_existing_blob_is_not_replaced() {
        let home = TestHome::new();
        home.open();
        let (temp, blob) = (home.home().tmp().join("new"), home.home().tmp().join("old"));
        fs::write(&temp, "new").unwrap();
        fs::write(&blob, "old").unwrap();
        install(&temp, &blob).unwrap();
        assert_eq!(fs::read(&blob).unwrap(), b"old");
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_failed_link_names_the_required_file_system() {
        let home = TestHome::new();
        home.open();
        let (missing, blob) = (home.home().tmp().join("no"), home.home().tmp().join("blob"));
        let error = install(&missing, &blob).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert!(error.hint().unwrap().contains("hard links"));
        assert_store_consistent(home.home());
    }

    #[test]
    fn only_old_temp_files_are_swept() {
        let home = TestHome::new();
        let buhin = home.open();
        let hour = Duration::from_secs(60 * 60);
        let id = || Uuid::now_v7().to_string();
        let files = [
            (id(), 25 * hour, false),
            (id(), 23 * hour, true),
            ("old".to_owned(), 25 * hour, true),
            (format!("upload-{}", id()), 25 * hour, true),
            (format!("{}.tmp", id()), 25 * hour, true),
            (id().to_uppercase(), 25 * hour, true),
            (id().replace('-', ""), 25 * hour, true),
        ];
        for (name, age, _) in &files {
            let file = File::create_new(home.home().tmp().join(name)).unwrap();
            file.set_modified(SystemTime::now() - *age).unwrap();
        }
        buhin.env().blobs().put(b"x".as_slice(), "path").unwrap();
        for (name, age, stays) in &files {
            let exists = home.home().tmp().join(name).exists();
            assert_eq!(exists, *stays, "{name} {age:?}");
        }
        assert_store_consistent(home.home());
    }

    #[cfg(unix)]
    #[test]
    fn sweep_does_not_follow_or_remove_symlinks() {
        let home = TestHome::new();
        let buhin = home.open();
        let target = home.home().root().join("outside");
        let file = File::create_new(&target).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(25 * 60 * 60))
            .unwrap();
        let link = home.home().tmp().join(Uuid::now_v7().to_string());
        std::os::unix::fs::symlink(&target, &link).unwrap();
        buhin.env().blobs().put(b"x".as_slice(), "path").unwrap();
        assert!(fs::symlink_metadata(&link).is_ok());
        assert!(target.exists());
        assert_store_consistent(home.home());
    }
}

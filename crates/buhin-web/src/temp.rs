//! Files of one request in the `tmp` directory of the store.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::Bytes;
use buhin_core::home::{self, Home};
use buhin_core::{Error, Result};

use crate::app::{blocking, random_hex};

const PREFIX: &str = "upload-";

/// The start of the name that an operation gives a file until it is complete.
const UNFINISHED: &str = ".buhin-";

/// Nothing a request started this long ago is still in use.
const STALE: Duration = Duration::from_secs(24 * 60 * 60);

/// The path of a file that is removed on drop. The file itself is created by who writes it, for
/// example by an operation that exports to a path.
#[derive(Debug)]
pub struct TempFile(PathBuf);

impl TempFile {
    /// A path that no other request has. Nothing exists there yet.
    pub fn new(home: &Home) -> Result<Self> {
        let directory = home::tmp(home);
        fs::create_dir_all(&directory)
            .map_err(|error| Error::io(format!("cannot create a temporary file: {error}")))?;
        Ok(Self(directory.join(format!("{PREFIX}{}", random_hex()?))))
    }

    /// Where the file is.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        // It may not exist. If it cannot be removed, a later start does it.
        let _ = fs::remove_file(&self.0);
    }
}

/// A file that arrives in pieces. It is removed when this is dropped, for example because the client
/// went away.
// Closed before its path is removed, which Windows needs.
#[derive(Debug)]
pub(crate) struct Arriving {
    file: File,
    temp: TempFile,
}

impl Arriving {
    /// An empty file, which on Unix only the user of the server can read.
    pub(crate) async fn new(home: &Home) -> Result<Self> {
        let home = home.clone();
        blocking(move || {
            let temp = TempFile::new(&home)?;
            let mut options = File::options();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let file = options.open(temp.path()).map_err(cannot_write)?;
            Ok(Self { file, temp })
        })
        .await
    }

    pub(crate) async fn write(mut self, piece: Bytes) -> Result<Self> {
        blocking(move || {
            self.file.write_all(&piece).map_err(cannot_write)?;
            Ok(self)
        })
        .await
    }

    /// The closed file.
    pub(crate) fn finish(self) -> TempFile {
        self.temp
    }
}

fn cannot_write(error: std::io::Error) -> Error {
    Error::io(format!("cannot save the uploaded file: {error}"))
}

/// Removes the files that a process left behind when it was killed.
pub(crate) fn sweep_stale(home: &Home) {
    let Ok(entries) = fs::read_dir(home::tmp(home)) else {
        return;
    };
    for entry in entries.flatten() {
        let is_ours = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(PREFIX) || name.starts_with(UNFINISHED));
        let is_stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > STALE));
        if is_ours && is_stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use buhin_core::testkit::TestHome;

    use super::*;

    #[test]
    fn only_old_files_of_requests_are_swept() {
        let home = TestHome::new();
        sweep_stale(home.home());
        home.open();
        let tmp = home::tmp(home.home());
        let hours = |hours: u64| SystemTime::now() - Duration::from_secs(hours * 60 * 60);
        for (name, age, stays) in [
            ("upload-old", 25, false),
            ("upload-new", 23, true),
            (".buhin-old.tmp", 25, false),
            (".buhin-new.tmp", 23, true),
            ("blob-old", 25, true),
        ] {
            let file = File::create(tmp.join(name)).unwrap();
            file.set_modified(hours(age)).unwrap();
            drop(file);
            sweep_stale(home.home());
            assert_eq!(tmp.join(name).exists(), stays, "{name}");
        }
    }

    #[test]
    fn a_file_that_arrives_is_private_and_goes_with_its_guard() {
        let home = TestHome::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut file = Arriving::new(home.home()).await.unwrap();
            for piece in ["a", "", "bc"] {
                file = file.write(piece.into()).await.unwrap();
            }
            let path = file.temp.path().to_owned();
            assert_eq!(fs::read(&path).unwrap(), b"abc");
            #[cfg(unix)]
            {
                let mode = std::os::unix::fs::MetadataExt::mode(&fs::metadata(&path).unwrap());
                assert_eq!(mode & 0o777, 0o600);
            }
            drop(file);
            assert!(!path.exists());
        });
    }

    #[test]
    fn a_file_lives_as_long_as_its_guard() {
        let home = TestHome::new();
        let (one, two) = (TempFile::new(home.home()), TempFile::new(home.home()));
        let (one, two) = (one.unwrap(), two.unwrap());
        assert_ne!(one.path(), two.path());
        fs::write(one.path(), "x").unwrap();
        let path = one.path().to_owned();
        assert!(path.exists());
        drop((one, two));
        assert!(!path.exists());
    }
}

//! Paths of the server data directory and the lost-database check (SERVER section 4.2).

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use buhin_core::error::{Error, Result, StoreReason};
use buhin_core::validate;

/// The data directory of `buhin-server` and the paths inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerHome {
    root: PathBuf,
}

impl ServerHome {
    /// Resolves explicit `--home`, else `BUHIN_SERVER_HOME`, else `~/.buhin-server`.
    pub fn resolve(explicit: Option<PathBuf>) -> Result<Self> {
        let Self { root } = Self::choose(
            explicit,
            std::env::var_os("BUHIN_SERVER_HOME"),
            std::env::home_dir(),
        )?;
        match std::path::absolute(&root) {
            Ok(root) => Ok(Self { root }),
            Err(error) => Err(Error::io(format!(
                "cannot resolve `{}`: {error}",
                root.display()
            ))),
        }
    }

    fn choose(
        explicit: Option<PathBuf>,
        variable: Option<OsString>,
        user_home: Option<PathBuf>,
    ) -> Result<Self> {
        let not_empty = |path: &PathBuf| !path.as_os_str().is_empty();
        explicit
            .or_else(|| variable.map(PathBuf::from).filter(not_empty))
            .or_else(|| {
                user_home
                    .filter(not_empty)
                    .map(|home| home.join(".buhin-server"))
            })
            .filter(not_empty)
            .map(|root| Self { root })
            .ok_or_else(|| {
                Error::invalid_input("home", "there is no directory to keep the server data in")
                    .with_hint("Set BUHIN_SERVER_HOME or pass --home.")
            })
    }

    /// The root data directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The SQLite database file (`buhin-server.db`).
    pub fn database(&self) -> PathBuf {
        self.root.join("buhin-server.db")
    }

    /// The directory holding published `.buhin` files.
    pub fn packages(&self) -> PathBuf {
        self.root.join("packages")
    }

    /// The path of the published package file with this verified SHA-256 digest.
    pub fn package(&self, digest: &str) -> Result<PathBuf> {
        validate::sha256("digest", digest)?;
        let (fan_out, _) = digest.split_at(2);
        Ok(self
            .packages()
            .join(fan_out)
            .join(format!("{digest}.buhin")))
    }

    /// The staging directory for uploads in progress.
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// Fails with `store`/`corrupt` if package files exist while `buhin-server.db` is missing or
    /// empty (SERVER section 4.2). Checked before creating anything.
    pub fn check_not_lost_db(&self) -> Result<()> {
        let packages_dir = self.packages();
        if !has_any_file(&packages_dir)? {
            return Ok(());
        }
        let db_path = self.database();
        let db_ok = match fs::metadata(&db_path) {
            Ok(meta) => meta.is_file() && meta.len() > 0,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => {
                return Err(Error::io(format!(
                    "cannot inspect `{}`: {error}",
                    db_path.display()
                )));
            }
        };
        if !db_ok {
            return Err(Error::store(
                StoreReason::Corrupt,
                format!(
                    "package files exist in `{}` but `{}` is missing or empty",
                    packages_dir.display(),
                    db_path.display()
                ),
            )
            .with_hint(
                "Restore `buhin-server.db` from a backup before starting the server; starting \
                 with an empty database would delete stored package files.",
            ));
        }
        Ok(())
    }

    /// Creates the data directory and its subdirectories if they do not exist.
    pub fn create_dirs(&self) -> Result<()> {
        let not_created = |dir: &Path, error: io::Error| {
            Error::io(format!("cannot create `{}`: {error}", dir.display()))
        };
        create_root(&self.root).map_err(|error| not_created(&self.root, error))?;
        for dir in [self.packages(), self.tmp()] {
            fs::create_dir_all(&dir).map_err(|error| not_created(&dir, error))?;
        }
        Ok(())
    }
}

/// Creates the root directory with mode 0700 on Unix if it does not exist yet.
fn create_root(root: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(root)
}

/// Returns true if `dir` exists and contains at least one non-directory entry (recursively).
fn has_any_file(dir: &Path) -> Result<bool> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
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
        let file_type = entry
            .file_type()
            .map_err(|error| Error::io(format!("cannot inspect `{}`: {error}", path.display())))?;
        if file_type.is_dir() {
            if has_any_file(&path)? {
                return Ok(true);
            }
        } else {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use buhin_core::ErrorCode;

    use super::*;

    #[test]
    fn resolves_paths_and_rejects_bad_digests() {
        let dir = tempfile::tempdir().unwrap();
        let home = ServerHome::resolve(Some(dir.path().to_path_buf())).unwrap();
        assert_eq!(home.database(), home.root().join("buhin-server.db"));
        assert_eq!(home.packages(), home.root().join("packages"));
        assert_eq!(home.tmp(), home.root().join("tmp"));
        let digest = "ab".repeat(32);
        assert_eq!(
            home.package(&digest).unwrap(),
            home.packages().join("ab").join(format!("{digest}.buhin"))
        );
        for bad in ["", "ab", "../secret", &"AB".repeat(32)] {
            assert_eq!(
                home.package(bad).unwrap_err().code(),
                ErrorCode::InvalidInput
            );
        }
    }

    #[test]
    fn lost_database_check_rejects_missing_empty_or_misnamed_db() {
        let dir = tempfile::tempdir().unwrap();
        let home = ServerHome::resolve(Some(dir.path().to_path_buf())).unwrap();
        // Empty home is fine.
        home.check_not_lost_db().unwrap();

        let fan_out = home.packages().join("ab");
        fs::create_dir_all(&fan_out).unwrap();
        let pkg = fan_out.join(format!("{}.buhin", "ab".repeat(32)));
        fs::write(&pkg, b"pkg").unwrap();

        // Missing buhin-server.db -> corrupt, naming both paths.
        let error = home.check_not_lost_db().unwrap_err();
        assert_eq!(error.code(), ErrorCode::Store);
        assert_eq!(error.details()["reason"], "corrupt");
        assert!(error.message().contains("packages"));
        assert!(error.message().contains("buhin-server.db"));
        assert!(!home.database().exists());

        // Misnamed copy.db -> still corrupt.
        fs::write(home.root().join("copy.db"), b"not-used").unwrap();
        assert_eq!(
            home.check_not_lost_db().unwrap_err().details()["reason"],
            "corrupt"
        );

        // 0-byte buhin-server.db -> still corrupt.
        fs::write(home.database(), b"").unwrap();
        assert_eq!(
            home.check_not_lost_db().unwrap_err().details()["reason"],
            "corrupt"
        );

        // Non-empty buhin-server.db -> passes the lost-db check.
        fs::write(home.database(), b"sqlite").unwrap();
        home.check_not_lost_db().unwrap();
        assert!(pkg.exists());
    }
}

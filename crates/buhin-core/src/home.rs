//! Where a store lives on disk (ARCHITECTURE section 2).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::validate;

/// The directory of a store and the paths inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    root: PathBuf,
}

impl Home {
    /// The given directory, else `BUHIN_HOME`, else `~/.buhin`, as an absolute path. Creates
    /// nothing.
    pub fn resolve(explicit: Option<PathBuf>) -> Result<Self> {
        let Self { root } = Self::choose(
            explicit,
            std::env::var_os("BUHIN_HOME"),
            std::env::home_dir(),
        )?;
        // The database stays open where it is; the blobs must not move with the working directory.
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
            .or_else(|| user_home.filter(not_empty).map(|home| home.join(".buhin")))
            .filter(not_empty)
            .map(|root| Self { root })
            .ok_or_else(|| {
                Error::invalid_input("home", "there is no directory to keep the store in")
                    .with_hint("Set BUHIN_HOME to the directory of the store.")
            })
    }

    /// The directory itself.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The SQLite database.
    pub fn database(&self) -> PathBuf {
        self.root.join("buhin.db")
    }

    /// The registries this store knows, with their tokens.
    pub fn registries(&self) -> PathBuf {
        self.root.join("registries.json")
    }

    /// The directory of the attachment contents.
    pub fn blobs(&self) -> PathBuf {
        self.root.join("blobs")
    }

    /// The file that holds the content with this SHA-256 hash.
    pub fn blob(&self, sha256: &str) -> Result<PathBuf> {
        // The hash becomes a path, so nothing but a hash may pass.
        validate::sha256("sha256", sha256)?;
        let (fan_out, _) = sha256.split_at(2);
        Ok(self.blobs().join(fan_out).join(sha256))
    }

    /// The staging directory for blob writes and uploads.
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    fn choose(explicit: Option<&str>, variable: Option<&str>, home: Option<&str>) -> Result<Home> {
        Home::choose(
            explicit.map(PathBuf::from),
            variable.map(OsString::from),
            home.map(PathBuf::from),
        )
    }

    #[test]
    fn explicit_then_variable_then_user_home() {
        for (explicit, variable, expected) in [
            (Some("a"), Some("b"), PathBuf::from("a")),
            (None, Some("b"), PathBuf::from("b")),
            (None, Some(""), Path::new("c").join(".buhin")),
            (None, None, Path::new("c").join(".buhin")),
        ] {
            let home = choose(explicit, variable, Some("c")).unwrap();
            assert_eq!(home.root(), expected);
        }
    }

    #[test]
    fn no_directory_is_an_error() {
        for result in [
            choose(None, None, None),
            choose(None, None, Some("")),
            choose(Some(""), None, Some("c")),
        ] {
            let error = result.unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput);
            assert_eq!(error.details()["field"], "home");
        }
    }

    #[test]
    fn resolve_makes_the_explicit_path_absolute() {
        let home = Home::resolve(Some(PathBuf::from("a"))).unwrap();
        assert!(home.root().is_absolute());
        assert_eq!(home.root(), std::path::absolute("a").unwrap());
    }

    // Elsewhere only a working directory that is gone fails, and a test must not change it.
    #[cfg(windows)]
    #[test]
    fn a_path_that_cannot_be_absolute_is_an_io_error() {
        let error = Home::resolve(Some(PathBuf::from("a\0b"))).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
    }

    #[test]
    fn knows_the_paths_of_the_store() {
        let home = choose(Some("s"), None, None).unwrap();
        let root = Path::new("s");
        assert_eq!(home.database(), root.join("buhin.db"));
        assert_eq!(home.registries(), root.join("registries.json"));
        assert_eq!(home.blobs(), root.join("blobs"));
        assert_eq!(home.tmp(), root.join("tmp"));
        let hash = "ab".repeat(32);
        assert_eq!(
            home.blob(&hash).unwrap(),
            root.join("blobs").join("ab").join(&hash)
        );
    }

    #[test]
    fn a_blob_path_takes_a_hash_only() {
        let home = choose(Some("s"), None, None).unwrap();
        for hash in ["", "ab", "../../secret", &"AB".repeat(32)] {
            let error = home.blob(hash).unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput);
        }
    }
}

//! Where the store lives on disk and the paths inside it (ARCHITECTURE section 2).

use std::path::PathBuf;

pub use dodai::home::{Home, Place};

use crate::error::Result;
use crate::validate;

/// `BUHIN_HOME`, else `~/.buhin`.
pub const PLACE: Place = Place {
    variable: "BUHIN_HOME",
    directory: ".buhin",
};
pub(crate) const DATABASE: &str = "buhin.db";

/// The SQLite database.
pub fn database(home: &Home) -> PathBuf {
    home.root().join(DATABASE)
}

/// The registries this store knows, with their tokens.
pub fn registries(home: &Home) -> PathBuf {
    home.root().join("registries.json")
}

/// The directory of the attachment contents.
pub fn blobs(home: &Home) -> PathBuf {
    home.root().join("blobs")
}

/// The file that holds the content with this SHA-256 hash.
pub fn blob(home: &Home, sha256: &str) -> Result<PathBuf> {
    // The hash becomes a path, so nothing but a hash may pass.
    validate::sha256("sha256", sha256)?;
    let (fan_out, _) = sha256.split_at(2);
    Ok(blobs(home).join(fan_out).join(sha256))
}

/// The staging directory for blob writes and uploads.
pub fn tmp(home: &Home) -> PathBuf {
    home.root().join("tmp")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    fn home_at(path: &str) -> Home {
        Home::resolve(Some(path.into()), PLACE).unwrap()
    }

    #[test]
    fn knows_the_paths_of_the_store() {
        let home = home_at("s");
        let root = home.root();
        assert_eq!(database(&home), root.join("buhin.db"));
        assert_eq!(registries(&home), root.join("registries.json"));
        assert_eq!(blobs(&home), root.join("blobs"));
        assert_eq!(tmp(&home), root.join("tmp"));
        let hash = "ab".repeat(32);
        assert_eq!(
            blob(&home, &hash).unwrap(),
            root.join("blobs").join("ab").join(&hash)
        );
    }

    #[test]
    fn a_blob_path_takes_a_hash_only() {
        let home = home_at("s");
        for hash in ["", "ab", "../../secret", &"AB".repeat(32)] {
            let error = blob(&home, hash).unwrap_err();
            assert_eq!(error.code(), ErrorCode::INVALID_INPUT);
        }
    }
}

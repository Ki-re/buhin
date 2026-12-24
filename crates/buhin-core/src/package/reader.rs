//! Reading a package that nothing is known about.

use std::collections::BTreeMap;
use std::io::{Read, Seek, Write};

use zip::result::ZipError;
use zip::{CompressionMethod, ZipArchive};

use super::blob::{CopyError, copy_verified, sha256_hex};
use super::manifest::{self, Manifest};
use super::{MANIFEST_ENTRY, MAX_ENTRIES, MAX_MANIFEST_BYTES, blob_entry};
use crate::error::{Error, Result};

/// An opened package whose whole manifest is valid.
#[derive(Debug)]
pub struct Package<R> {
    /// The manifest, with every tolerated value already replaced.
    pub manifest: Manifest,
    /// The SHA-256 of the manifest bytes in lowercase hexadecimal.
    pub digest: String,
    /// What was replaced while reading.
    pub warnings: Vec<String>,
    /// The contents of the attachments.
    pub blobs: Blobs<R>,
}

/// The attachment contents of an opened package.
#[derive(Debug)]
pub struct Blobs<R> {
    archive: ZipArchive<R>,
    by_hash: BTreeMap<String, Blob>,
}

#[derive(Debug)]
struct Blob {
    index: usize,
    size: u64,
    /// The JSON pointer of the first attachment that refers to it.
    pointer: String,
}

impl<R: Read + Seek> Package<R> {
    /// Opens a package and validates everything but the contents of its blobs.
    pub fn open(source: R) -> Result<Self> {
        let mut archive = ZipArchive::new(source).map_err(|error| unreadable(&error))?;
        // First, because `len` counts a repeated name once.
        if archive.has_duplicate_names() {
            return Err(invalid("two entries of the archive have the same name"));
        }
        if archive.len() > MAX_ENTRIES {
            return Err(invalid("the archive must have at most 50000 entries"));
        }

        let index = find_entry(&archive, MANIFEST_ENTRY, "")?;
        let entry = archive
            .by_index(index)
            .map_err(|error| unreadable(&error))?;
        let mut bytes = Vec::new();
        entry
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| invalid(format!("manifest.json cannot be read: {error}")))?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(invalid("manifest.json must be at most 64 MiB"));
        }

        let parsed = manifest::parse(&bytes)?;
        let mut by_hash = BTreeMap::new();
        for (sha256, blob) in parsed.blobs {
            let index = find_entry(
                &archive,
                &blob_entry(&sha256),
                &format!("{}/sha256", blob.pointer),
            )?;
            let blob = Blob {
                index,
                size: blob.size,
                pointer: blob.pointer,
            };
            by_hash.insert(sha256, blob);
        }
        Ok(Self {
            manifest: parsed.manifest,
            digest: sha256_hex(&bytes),
            warnings: parsed.warnings,
            blobs: Blobs { archive, by_hash },
        })
    }
}

impl<R: Read + Seek> Blobs<R> {
    /// Copies the content that an attachment refers to by its `sha256`.
    ///
    /// Size and hash are verified at the end: after an error, discard what was written.
    pub fn copy(&mut self, sha256: &str, to: &mut impl Write) -> Result<()> {
        let blob = self.by_hash.get(sha256).ok_or_else(|| {
            Error::internal("a blob was requested that no attachment of the package refers to")
        })?;
        let at = |field: &str, message: String| {
            Error::package_invalid(&format!("{}/{field}", blob.pointer), message)
        };
        let mut entry = self
            .archive
            .by_index(blob.index)
            .map_err(|error| at("sha256", format!("blob {sha256} cannot be read: {error}")))?;
        copy_verified(&mut entry, to, blob.size, sha256).map_err(|error| match error {
            CopyError::Read(error) => {
                at("sha256", format!("blob {sha256} cannot be read: {error}"))
            }
            CopyError::Write(error) => {
                Error::io(format!("an attachment could not be written: {error}"))
            }
            CopyError::Size => at("size", format!("blob {sha256} has a different size")),
            CopyError::Hash => at("sha256", format!("blob {sha256} has a different hash")),
        })
    }
}

/// The index of an entry that must be present and readable without a password.
fn find_entry<R: Read + Seek>(archive: &ZipArchive<R>, name: &str, pointer: &str) -> Result<usize> {
    let invalid = |rule: &str| Error::package_invalid(pointer, format!("entry `{name}` {rule}"));
    let index = archive
        .index_for_name_raw(name.as_bytes())
        .ok_or_else(|| invalid("is missing from the archive"))?;
    let entry = archive
        .by_index_data(index)
        .map_err(|error| unreadable(&error))?;
    if entry.encrypted() {
        return Err(invalid("must not be encrypted"));
    }
    match entry.compression() {
        CompressionMethod::Stored | CompressionMethod::Deflated => Ok(index),
        _ => Err(invalid("must be stored or deflated")),
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::package_invalid("", message)
}

fn unreadable(error: &ZipError) -> Error {
    invalid(format!("the file is not a readable ZIP archive: {error}"))
}

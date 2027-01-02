//! Reading a package that nothing is known about.

use std::collections::BTreeMap;
use std::io::{Read, Seek, Write};

use zip::{CompressionMethod, ZipArchive};

use super::blob::{CopyError, copy_verified, sha256_hex};
use super::end;
use super::manifest::{self, MAX_PARTS, Manifest, over_limit};
use super::{MANIFEST_ENTRY, MAX_MANIFEST_BYTES, blob_entry};
use crate::error::{self, Error, Result};

/// The limits of one reader. They can be lower than those of FORMAT.md, not higher.
#[derive(Debug, Clone, Copy)]
pub struct ReadLimits {
    /// The size of `manifest.json`, uncompressed.
    pub max_manifest_bytes: u64,
    /// The number of parts.
    pub max_package_parts: usize,
}

/// An opened package whose whole manifest is valid.
#[derive(Debug)]
pub struct Package<R> {
    /// The manifest, with every tolerated value already replaced.
    pub manifest: Manifest,
    /// The SHA-256 of the manifest bytes in lowercase hexadecimal.
    pub digest: String,
    /// The size of the manifest in bytes, uncompressed.
    pub manifest_size: u64,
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

const UNREADABLE_BLOB: &str = "the file of this attachment cannot be read";

impl<R: Read + Seek> Package<R> {
    /// Opens a package and validates everything but the contents of its blobs and the values of
    /// its parameters, which the importer resolves.
    pub fn open(source: R) -> Result<Self> {
        let limits = ReadLimits {
            max_manifest_bytes: MAX_MANIFEST_BYTES,
            max_package_parts: MAX_PARTS,
        };
        Self::open_with(source, limits)
    }

    /// Like `open`, with lower limits; a higher one counts as that of FORMAT.md. The error names
    /// the one exceeded in `limit` and `max`.
    pub fn open_with(mut source: R, limits: ReadLimits) -> Result<Self> {
        end::check(&mut source)?;
        // The errors of the crate can quote the file.
        let mut archive = ZipArchive::new(source)
            .map_err(|_| invalid("the file is not a readable ZIP archive"))?;
        if archive.has_duplicate_names() {
            return Err(invalid("two entries of the archive have the same name"));
        }
        // Many entries over the same bytes would make a small file cost hours to read.
        let shared = archive
            .has_overlapping_entries()
            .map_err(|_| invalid("an entry of the archive cannot be read"))?;
        if shared {
            return Err(invalid(
                "the entries of the archive must not share bytes with each other or with its \
                 directory",
            ));
        }

        let index = find_entry(&archive, MANIFEST_ENTRY, "`manifest.json`", "")?;
        let entry = archive
            .by_index(index)
            .map_err(|_| invalid("`manifest.json` cannot be read"))?;
        let max = limits.max_manifest_bytes.min(MAX_MANIFEST_BYTES);
        let mut bytes = Vec::new();
        entry
            .take(max.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| invalid("`manifest.json` cannot be read"))?;
        let manifest_size = bytes.len() as u64;
        if manifest_size > max {
            let error = invalid(format!("`manifest.json` must be at most {max} bytes"));
            return Err(over_limit(error, "max_manifest_bytes", max));
        }

        let parsed = manifest::parse(&bytes, limits.max_package_parts.min(MAX_PARTS))?;
        let mut by_hash = BTreeMap::new();
        for (sha256, blob) in parsed.blobs {
            let index = find_entry(
                &archive,
                &blob_entry(&sha256),
                "the file of this attachment",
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
            manifest_size,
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
        let at = |field: &str, message: &str| {
            error::package_invalid(&format!("{}/{field}", blob.pointer), message)
        };
        let mut entry = self
            .archive
            .by_index(blob.index)
            .map_err(|_| at("sha256", UNREADABLE_BLOB))?;
        copy_verified(&mut entry, to, blob.size, sha256).map_err(|error| match error {
            CopyError::Read(_) => at("sha256", UNREADABLE_BLOB),
            CopyError::Write(error) => {
                Error::io(format!("an attachment could not be written: {error}"))
            }
            CopyError::Size => at("size", "the file of this attachment has a different size"),
            CopyError::Hash => at("sha256", "the file of this attachment has a different hash"),
        })
    }
}

/// The index of an entry that must be present and readable without a password.
///
/// `what` stands for the name in errors: a name can come from the package.
fn find_entry<R: Read + Seek>(
    archive: &ZipArchive<R>,
    name: &str,
    what: &'static str,
    pointer: &str,
) -> Result<usize> {
    let invalid = |rule: &str| error::package_invalid(pointer, format!("{what} {rule}"));
    let index = archive
        .index_for_name_raw(name.as_bytes())
        .ok_or_else(|| invalid("is missing from the archive"))?;
    let entry = archive
        .by_index_data(index)
        .map_err(|_| invalid("cannot be read"))?;
    if entry.encrypted() {
        return Err(invalid("must not be encrypted"));
    }
    match entry.compression() {
        CompressionMethod::Stored => {}
        CompressionMethod::Deflated => {
            // Refuse deflated entries whose compressed stream exceeds their declared size plus a
            // small allowance (such as megabytes of empty deflate blocks), which no writer makes.
            if entry.compressed_size() > max_compressed_size(entry.size()) {
                return Err(invalid("has more compressed bytes than its size allows"));
            }
        }
        _ => return Err(invalid("must be stored or deflated")),
    }
    Ok(index)
}

/// Upper bound on compressed bytes for an entry of `size` uncompressed bytes.
fn max_compressed_size(size: u64) -> u64 {
    size.saturating_add(size / 1024).saturating_add(64)
}

fn invalid(message: impl Into<String>) -> Error {
    error::package_invalid("", message)
}

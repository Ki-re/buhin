//! Writing a package.

use std::io::{Read, Seek, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, System, ZipWriter};

use super::blob::{CopyError, copy_verified, sha256_hex};
use super::manifest::{self, MAX_PARTS, Manifest};
use super::{MANIFEST_ENTRY, MAX_ENTRIES, MAX_MANIFEST_BYTES, blob_entry};
use crate::error::{Error, Result};

/// Writes a package and returns its digest.
///
/// `open_blob` opens the content with a given SHA-256; it is called once for each distinct one.
/// The same input gives the same bytes. A manifest that a reader would reject is
/// `invalid_input`, and then nothing has been written. After any other error, discard `to`.
pub fn write_package<R: Read>(
    manifest: &Manifest,
    mut open_blob: impl FnMut(&str) -> Result<R>,
    to: impl Write + Seek,
) -> Result<String> {
    let bytes = serde_json::to_vec(manifest)
        .map_err(|error| Error::internal(format!("the manifest cannot be serialized: {error}")))?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(Error::invalid_input(
            MANIFEST_ENTRY,
            "manifest.json must be at most 64 MiB; export fewer parts",
        ));
    }
    // Reading it back is what guarantees that a reader accepts it.
    let blobs = manifest::parse(&bytes, MAX_PARTS)
        .map_err(into_invalid_input)?
        .blobs;
    if blobs.len() >= MAX_ENTRIES {
        return Err(Error::invalid_input(
            "attachments",
            "the package must have at most 50000 archive entries; export fewer parts",
        ));
    }

    // Everything that could depend on the machine or the moment is fixed.
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default())
        .system(System::Unix)
        .unix_permissions(0o644);
    let mut archive = ZipWriter::new(to);
    archive
        .start_file(MANIFEST_ENTRY, options)
        .map_err(unwritable)?;
    archive.write_all(&bytes).map_err(unwritable)?;
    for (sha256, blob) in &blobs {
        let mut content = open_blob(sha256)?;
        archive
            .start_file(blob_entry(sha256), options)
            .map_err(unwritable)?;
        copy_verified(&mut content, &mut archive, blob.size, sha256).map_err(
            |error| match error {
                CopyError::Read(error) => {
                    Error::internal(format!("stored blob {sha256} cannot be read: {error}"))
                }
                CopyError::Write(error) => unwritable(error),
                CopyError::Size | CopyError::Hash => Error::internal(format!(
                    "stored blob {sha256} does not match its size and hash"
                )),
            },
        )?;
    }
    let mut to = archive.finish().map_err(unwritable)?;
    to.flush().map_err(unwritable)?;
    Ok(sha256_hex(&bytes))
}

fn into_invalid_input(error: Error) -> Error {
    let pointer = error.details().get("pointer").and_then(|p| p.as_str());
    Error::invalid_input(pointer.unwrap_or_default(), error.message())
}

fn unwritable(error: impl std::fmt::Display) -> Error {
    Error::io(format!("the package could not be written: {error}"))
}

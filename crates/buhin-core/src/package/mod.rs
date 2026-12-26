//! The `.buhin` package format (docs/FORMAT.md): reading and writing archives, no database.
//!
//! A package comes from strangers. [`Package::open`] is the only way to read a manifest.

pub(crate) mod blob;
mod end;
mod json;
pub(crate) mod listing;
mod manifest;
mod reader;
mod writer;

#[cfg(test)]
mod tests;

pub use listing::{Listing, listing};
pub use manifest::{
    Extra, FORMAT, Manifest, ManifestAttachment, ManifestOffer, ManifestPart, ManifestPrice,
    ManifestStock, PackageInfo, VERSION, privacy_warnings,
};
pub use reader::{Blobs, Package, ReadLimits};
pub use writer::write_package;

const MANIFEST_ENTRY: &str = "manifest.json";
const MAX_ENTRIES: usize = 50_000;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;

/// The archive entry that holds the content with this hash.
fn blob_entry(sha256: &str) -> String {
    format!("blobs/{sha256}")
}

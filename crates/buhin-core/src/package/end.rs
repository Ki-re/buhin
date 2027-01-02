//! The check of the end of an archive, before the archive crate sees the file.
//!
//! The crate reserves memory for as many entries as a file declares and keeps all their names. It
//! also tries earlier end records when the last one does not suit it. After this check there is
//! only one record it can use, what that record makes it keep is bounded, and every entry in the
//! central directory is one that the crate sees.

use std::io::{self, Read, Seek, SeekFrom};

use super::MAX_ENTRIES;
use crate::error::{self, Error, Result};

const RECORD_BYTES: usize = 22;
/// A record with the longest comment.
const TAIL_BYTES: u64 = 65_557;
/// The entries of the largest package of FORMAT.md take about 6 MiB.
const MAX_DIRECTORY_BYTES: u64 = 8 * 1024 * 1024;

/// Refuses a file unless its last end record is sound and describes its central directory.
pub(super) fn check(source: &mut (impl Read + Seek)) -> Result<()> {
    let length = source.seek(SeekFrom::End(0)).map_err(unreadable)?;
    let tail_start = length.saturating_sub(TAIL_BYTES);
    let tail = read(source, tail_start, TAIL_BYTES)?;

    // An earlier record is never tried: it could be hidden in a comment or the name of an entry.
    let (at, record) = tail
        .windows(RECORD_BYTES)
        .enumerate()
        .rfind(|(_, bytes)| bytes.starts_with(b"PK\x05\x06"))
        .ok_or_else(|| invalid("the file is not a ZIP archive: it has no end record"))?;
    // Every field is a little-endian number of two or four bytes.
    let words: Vec<u16> = record
        .as_chunks()
        .0
        .iter()
        .map(|word| u16::from_le_bytes(*word))
        .collect();
    let &[
        _,
        _,
        disk,
        directory_disk,
        disk_count,
        count,
        size0,
        size1,
        offset0,
        offset1,
        comment,
    ] = words.as_slice()
    else {
        return Err(Error::internal("an end record has an unexpected length"));
    };
    let long = |low: u16, high: u16| u32::from(high) << 16 | u32::from(low);
    let (size, offset) = (long(size0, size1), long(offset0, offset1));

    if at + RECORD_BYTES + usize::from(comment) != tail.len() {
        return Err(invalid(
            "the end record of the archive and its comment must end where the file ends",
        ));
    }
    if disk != 0 || directory_disk != 0 {
        return Err(invalid("the archive must not span several disks"));
    }
    if disk_count != count {
        return Err(invalid(
            "the two entry counts in the end record of the archive must be equal",
        ));
    }
    if usize::from(count) > MAX_ENTRIES {
        return Err(invalid(format!(
            "the archive must have at most {MAX_ENTRIES} entries"
        )));
    }
    if size == u32::MAX || offset == u32::MAX {
        return Err(invalid("the archive must not need a ZIP64 end record"));
    }
    let (size, offset) = (u64::from(size), u64::from(offset));
    if size > MAX_DIRECTORY_BYTES {
        return Err(invalid(
            "the central directory of the archive must be at most 8 MiB",
        ));
    }
    if offset + size != tail_start + at as u64 {
        return Err(invalid(
            "the central directory must start at its declared offset and end at the end record",
        ));
    }
    // An entry behind the declared ones would be seen by other readers only.
    let directory = read(source, offset, size)?;
    let rest = (0..count).try_fold(&directory[..], |rest, _| after_record(rest));
    if rest.is_none_or(|rest| !rest.is_empty()) {
        return Err(invalid(
            "the central directory of the archive must have exactly the declared number of entries",
        ));
    }
    Ok(())
}

/// What follows the first record of a central directory; `None` when there is no whole record.
fn after_record(directory: &[u8]) -> Option<&[u8]> {
    let (header, rest) = directory.split_at_checked(46)?;
    let lengths = header.strip_prefix(b"PK\x01\x02")?.get(24..30)?;
    // The name, the extra field and the comment, each with a little-endian length.
    let length = lengths
        .as_chunks()
        .0
        .iter()
        .map(|length| usize::from(u16::from_le_bytes(*length)))
        .sum();
    rest.get(length..)
}

/// At most `count` bytes from `start` on.
fn read(source: &mut (impl Read + Seek), start: u64, count: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source.seek(SeekFrom::Start(start)).map_err(unreadable)?;
    source
        .take(count)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    Ok(bytes)
}

fn unreadable(_: io::Error) -> Error {
    invalid("the file cannot be read")
}

fn invalid(message: impl Into<String>) -> Error {
    error::package_invalid("", message)
}

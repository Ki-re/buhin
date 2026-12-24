//! Copying content while its size and SHA-256 are verified.

use std::fmt::Write as _;
use std::io::{self, ErrorKind, Read, Write};

use sha2::{Digest, Sha256};

const BUFFER_BYTES: usize = 64 * 1024;

/// Why content was not copied in full.
pub(super) enum CopyError {
    Read(io::Error),
    Write(io::Error),
    Size,
    Hash,
}

/// Copies exactly `size` bytes with this hash. Stops reading as soon as there is more.
pub(super) fn copy_verified(
    from: &mut impl Read,
    to: &mut impl Write,
    size: u64,
    sha256: &str,
) -> Result<(), CopyError> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; BUFFER_BYTES];
    let mut missing = size;
    loop {
        let count = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(CopyError::Read(error)),
        };
        let chunk = buffer.get(..count).unwrap_or_default();
        missing = missing.checked_sub(count as u64).ok_or(CopyError::Size)?;
        hasher.update(chunk);
        to.write_all(chunk).map_err(CopyError::Write)?;
    }
    if missing > 0 {
        return Err(CopyError::Size);
    }
    if hex(&hasher.finalize()) != sha256 {
        return Err(CopyError::Hash);
    }
    Ok(())
}

/// The SHA-256 of `bytes` in lowercase hexadecimal.
pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a `String` cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

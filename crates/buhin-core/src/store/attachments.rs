//! The rows that attach stored contents to parts, and getting a content out again.

use std::io::Write;

use rusqlite::{OptionalExtension, params};

use super::corrupt;
use super::ledger::archived;
use super::parts::load_part;
use crate::error::{ConflictReason, Error, Result};
use crate::id::{AttachmentId, PartId};
use crate::model::{Attachment, AttachmentKind, Part};
use crate::op::Tx;
use crate::package::blob::{CopyError, copy_verified};
use crate::validate;

/// A file to attach, already validated. Its content is in the blob store and its name is safe.
#[derive(Debug, Clone)]
pub(crate) struct NewAttachment {
    pub(crate) part_id: PartId,
    pub(crate) sha256: String,
    pub(crate) size: u64,
    pub(crate) filename: String,
    pub(crate) kind: AttachmentKind,
    pub(crate) media_type: String,
    pub(crate) notes: String,
}

/// Attaches a file by the rules of SPEC R28. Returns the attachment and whether it is new.
pub(crate) fn attach(tx: &Tx<'_>, new: NewAttachment) -> Result<(Attachment, bool)> {
    let part = load_part(tx, new.part_id)?;
    if part.archived {
        return Err(archived("part", &part.name));
    }
    let count = part.attachments.len();
    // Compares like the NOCASE of the unique index.
    let same_name = part
        .attachments
        .into_iter()
        .find(|attachment| attachment.filename.eq_ignore_ascii_case(&new.filename));
    if let Some(existing) = same_name {
        if existing.sha256 == new.sha256 {
            return Ok((existing, false));
        }
        return Err(Error::conflict(
            ConflictReason::UniqueKey,
            format!(
                "the part already has another file named `{}`",
                existing.filename
            ),
        )
        .with_hint(
            "Pass another `filename` to keep both files, or remove the old one with \
             attachment_remove first.",
        )
        .with_detail("existing", existing));
    }
    validate::attachment_count("part_id", count + 1).map_err(|error| {
        error.with_hint("Remove attachments the part no longer needs with attachment_remove.")
    })?;

    let attachment = Attachment {
        id: tx.new_id(),
        kind: new.kind,
        filename: new.filename,
        media_type: new.media_type,
        size: new.size,
        sha256: new.sha256,
        notes: new.notes,
        created_at: tx.now(),
    };
    tx.conn()
        .prepare_cached(
            "INSERT INTO attachments (id, part_id, kind, filename, media_type, size, sha256,
               notes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?
        .execute(params![
            attachment.id,
            new.part_id,
            attachment.kind,
            attachment.filename,
            attachment.media_type,
            // The limit on files keeps the size far below the largest integer.
            attachment.size.cast_signed(),
            attachment.sha256,
            attachment.notes,
            attachment.created_at,
        ])?;
    Ok((attachment, true))
}

/// The attachment with this id and its part.
pub(crate) fn find(tx: &Tx<'_>, id: AttachmentId) -> Result<(Part, Attachment)> {
    let part_id: Option<PartId> = tx
        .conn()
        .prepare_cached("SELECT part_id FROM attachments WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?;
    let part = part_id.map(|part_id| load_part(tx, part_id)).transpose()?;
    part.and_then(|part| {
        let attachment = part.attachments.iter().find(|a| a.id == id)?.clone();
        Some((part, attachment))
    })
    .ok_or_else(|| unknown(id))
}

fn unknown(id: AttachmentId) -> Error {
    Error::not_found("attachment", id)
        .with_hint("part_get lists the attachments of a part with their ids.")
}

/// Removes an attachment, of this part if one is given, and returns its part. The content stays
/// in the blob store.
pub(crate) fn remove(tx: &Tx<'_>, id: AttachmentId, of: Option<PartId>) -> Result<PartId> {
    let (part, _) = find(tx, id)?;
    if of.is_some_and(|of| of != part.id) {
        return Err(unknown(id));
    }
    if part.archived {
        return Err(archived("part", &part.name));
    }
    tx.conn()
        .prepare_cached("DELETE FROM attachments WHERE id = ?1")?
        .execute([id])?;
    Ok(part.id)
}

/// Writes the content of an attachment to `to`. Whatever was written is void after an error.
pub(crate) fn copy_content(
    tx: &Tx<'_>,
    attachment: &Attachment,
    to: &mut impl Write,
) -> Result<()> {
    let Attachment { size, sha256, .. } = attachment;
    let mut content = tx.env().blobs().open(sha256)?;
    copy_verified(&mut content, to, *size, sha256).map_err(|error| match error {
        CopyError::Read(error) => Error::io(format!("cannot read the content `{sha256}`: {error}"))
            .with_hint("Check that the disk of the store works, then send the same call again."),
        CopyError::Write(error) => Error::io(format!("cannot write the content: {error}"))
            .with_hint(
                "Check that the disk of the destination has free space, then send the same call \
                 again.",
            ),
        CopyError::Size => corrupt(format!("the content `{sha256}` does not have {size} bytes")),
        CopyError::Hash => corrupt(format!("the content `{sha256}` has another hash")),
    })
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::error::ErrorCode;
    use crate::testkit::{TestHome, add_part, assert_store_consistent, with_tx};

    #[test]
    fn a_full_destination_is_an_io_error() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let (sha256, size) = tx.env().blobs().put(b"step".as_slice(), "path").unwrap();
            let new = NewAttachment {
                part_id: add_part(tx, "a"),
                sha256,
                size,
                filename: "a.step".to_owned(),
                kind: AttachmentKind::Model3d,
                media_type: "model/step".to_owned(),
                notes: String::new(),
            };
            let (attachment, _) = attach(tx, new).unwrap();
            let error = copy_content(tx, &attachment, &mut Full).unwrap_err();
            assert_eq!(error.code(), ErrorCode::Io);
            assert!(error.hint().unwrap().contains("free space"));
        });
        assert_store_consistent(home.home());
    }
}

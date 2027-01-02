//! The rows that attach stored contents to parts, and getting a content out again.

use std::io::Write;

use rusqlite::{OptionalExtension, params};

use super::corrupt;
use super::ledger::{archived, writable_stock};
use super::parts::load_part;
use crate::Tx;
use crate::error::{ConflictReason, Error, Result};
use crate::id::{AttachmentId, PartId};
use crate::model::{Attachment, AttachmentKind, Part};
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
        return Err(name_taken(existing));
    }
    validate::attachment_count("part_id", count + 1).map_err(|error| {
        error.with_hint("Remove attachments the part no longer needs with attachment_remove.")
    })?;

    Ok((insert(tx, tx.new_id(), new)?, true))
}

/// Adds the row of a file under the id `preferred`, or under a new id when any attachment of the
/// store has that one.
///
/// The caller has checked that the part accepts writes and has room for the file, and that no
/// other of its files has the name.
pub(crate) fn insert(
    tx: &Tx<'_>,
    preferred: AttachmentId,
    new: NewAttachment,
) -> Result<Attachment> {
    let is_taken = tx
        .conn()
        .prepare_cached("SELECT 1 FROM attachments WHERE id = ?1")?
        .exists([preferred])?;
    let attachment = Attachment {
        id: if is_taken { tx.new_id() } else { preferred },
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
    Ok(attachment)
}

/// Puts another file in the place of an attachment of the part `new.part_id`, which keeps its id
/// and creation time. The old content stays in the blob store.
///
/// Only an import may do this; for a caller, another content under a name is a conflict (SPEC R28).
pub(crate) fn replace(tx: &Tx<'_>, id: AttachmentId, new: NewAttachment) -> Result<()> {
    writable_stock(tx, new.part_id)?;
    let same_name: Option<AttachmentId> = tx
        .conn()
        .prepare_cached(
            "SELECT id FROM attachments
             WHERE part_id = ?1 AND filename = ?2 COLLATE NOCASE AND id <> ?3",
        )?
        .query_row(params![new.part_id, new.filename, id], |row| row.get(0))
        .optional()?;
    if let Some(other) = same_name {
        return Err(name_taken(find(tx, other)?.1));
    }
    if !tx.env().blobs().exists(&new.sha256)? {
        return Err(corrupt(format!("the content `{}` is missing", new.sha256)));
    }
    let written = tx
        .conn()
        .prepare_cached(
            "UPDATE attachments SET kind = ?3, filename = ?4, media_type = ?5, size = ?6,
               sha256 = ?7, notes = ?8
             WHERE id = ?1 AND part_id = ?2",
        )?
        .execute(params![
            id,
            new.part_id,
            new.kind,
            new.filename,
            new.media_type,
            new.size.cast_signed(),
            new.sha256,
            new.notes,
        ])?;
    if written == 0 {
        return Err(Error::not_found("attachment", id));
    }
    Ok(())
}

fn name_taken(existing: Attachment) -> Error {
    Error::conflict(
        ConflictReason::UniqueKey.as_str(),
        format!(
            "the part already has another file named `{}`",
            existing.filename
        ),
    )
    .with_hint(
        "Pass another `filename` to keep both files, or remove the old one with \
         attachment_remove first.",
    )
    .with_detail("existing", existing)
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

    /// A file for the part, with its content in the blob store.
    fn stored(tx: &Tx<'_>, part_id: PartId, filename: &str, content: &str) -> NewAttachment {
        let blobs = tx.env().blobs();
        let (sha256, size) = blobs.put(content.as_bytes(), "path").unwrap();
        NewAttachment {
            part_id,
            sha256,
            size,
            filename: filename.to_owned(),
            kind: AttachmentKind::Other,
            media_type: "text/plain".to_owned(),
            notes: String::new(),
        }
    }

    #[test]
    fn a_preferred_id_is_kept_unless_an_attachment_of_the_store_has_it() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let (part, other) = (add_part(tx, "a"), add_part(tx, "b"));
            let (first, _) = attach(tx, stored(tx, other, "a.txt", "x")).unwrap();
            let before = load_part(tx, other).unwrap();
            let second = insert(tx, first.id, stored(tx, part, "a.txt", "y")).unwrap();
            assert_ne!(second.id, first.id);
            assert_eq!(load_part(tx, other).unwrap(), before);
            let free = tx.new_id();
            let third = insert(tx, free, stored(tx, part, "b.txt", "y")).unwrap();
            assert_eq!(third.id, free);
            assert_eq!(load_part(tx, part).unwrap().attachments.len(), 2);
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_replaced_attachment_keeps_its_id_and_creation_time() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let part = add_part(tx, "a");
            let (old, _) = attach(tx, stored(tx, part, "a.txt", "old")).unwrap();
            let earlier = "2026-01-01T00:00:00.000Z";
            tx.conn()
                .execute("UPDATE attachments SET created_at = ?1", [earlier])
                .unwrap();
            let new = NewAttachment {
                kind: AttachmentKind::Image,
                media_type: "image/png".to_owned(),
                notes: "n".to_owned(),
                ..stored(tx, part, "A.txt", "new one")
            };
            replace(tx, old.id, new.clone()).unwrap();
            let expected = Attachment {
                id: old.id,
                kind: new.kind,
                filename: new.filename,
                media_type: new.media_type,
                size: 7,
                sha256: new.sha256,
                notes: new.notes,
                created_at: earlier.parse().unwrap(),
            };
            assert_eq!(load_part(tx, part).unwrap().attachments, [expected]);
            assert!(tx.env().blobs().exists(&old.sha256).unwrap());
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_replacement_that_does_not_fit_is_refused() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let (part, other) = (add_part(tx, "a"), add_part(tx, "b"));
            let (first, _) = attach(tx, stored(tx, part, "a.txt", "x")).unwrap();
            attach(tx, stored(tx, part, "b.txt", "x")).unwrap();
            let before = load_part(tx, part).unwrap();
            let refused = |new, code| {
                let error = replace(tx, first.id, new).unwrap_err();
                assert_eq!(error.code(), code, "{error}");
            };
            refused(stored(tx, part, "B.TXT", "y"), ErrorCode::CONFLICT);
            refused(stored(tx, other, "c.txt", "y"), ErrorCode::NOT_FOUND);
            let missing = NewAttachment {
                sha256: "0".repeat(64),
                ..stored(tx, part, "a.txt", "y")
            };
            refused(missing, ErrorCode::STORE);
            let archive = "UPDATE parts SET archived_at = ?1 WHERE id = ?2";
            tx.conn().execute(archive, params![tx.now(), part]).unwrap();
            refused(stored(tx, part, "a.txt", "y"), ErrorCode::CONFLICT);
            let after = load_part(tx, part).unwrap();
            assert_eq!(after.attachments, before.attachments);
        });
        assert_store_consistent(home.home());
    }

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
            assert_eq!(error.code(), ErrorCode::IO);
            assert!(error.hint().unwrap().contains("free space"));
        });
        assert_store_consistent(home.home());
    }
}

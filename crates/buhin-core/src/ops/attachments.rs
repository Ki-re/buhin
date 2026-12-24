//! Attachments: files stored with a part.

use std::io::{self, Read};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::files;
use crate::error::{ErrorCode, Result};
use crate::id::{AttachmentId, PartId};
use crate::model::{Attachment, AttachmentKind};
use crate::normalize::safe_filename;
use crate::op::{Env, Idempotency, Op, OpKind, Paths, Tx};
use crate::store::attachments::{self, NewAttachment};
use crate::validate;

const UNKNOWN_MEDIA_TYPE: &str = "application/octet-stream";
const MEDIA_TYPES: [(&str, &str); 21] = [
    ("step", "model/step"),
    ("stp", "model/step"),
    ("stl", "model/stl"),
    ("3mf", "model/3mf"),
    ("obj", "model/obj"),
    ("iges", "model/iges"),
    ("igs", "model/iges"),
    ("gltf", "model/gltf+json"),
    ("glb", "model/gltf-binary"),
    ("pdf", "application/pdf"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("svg", "image/svg+xml"),
    ("txt", "text/plain"),
    ("md", "text/markdown"),
    ("csv", "text/csv"),
    ("json", "application/json"),
    ("zip", "application/zip"),
];

/// Attaches a file to a part.
pub struct AttachmentAdd;

/// The file to attach.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentAddInput {
    /// The part.
    pub part_id: PartId,
    /// The absolute path of the file on this machine. At most 256 MiB.
    pub path: String,
    /// What the file is.
    #[serde(default = "default_kind")]
    pub kind: AttachmentKind,
    /// The name to store it under, unique within the part. Default: the file name of `path`.
    #[serde(default)]
    pub filename: Option<String>,
    /// Media type such as `application/pdf`. Default: by the extension of the file name.
    #[serde(default)]
    pub media_type: Option<String>,
    /// Remarks, such as where the file came from.
    #[serde(default)]
    pub notes: String,
}

fn default_kind() -> AttachmentKind {
    AttachmentKind::Other
}

/// The attached file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentAddOutput {
    /// The attachment.
    pub attachment: Attachment,
    /// Its part.
    pub part_id: PartId,
    /// False when the part already had this content under this name and nothing changed.
    pub added: bool,
}

impl Op for AttachmentAdd {
    const NAME: &'static str = "attachment_add";
    const DESCRIPTION: &'static str = "Store a copy of a local file with a part: a 3D model, \
        its source, a datasheet, a picture, a footprint or a symbol. Send the absolute path of \
        a file on this machine, never its content; the file itself can be deleted afterwards. \
        Adding the same file under the same name again changes nothing and returns \
        `added: false`. When the part has another file with that name the call fails: pass \
        another `filename`, or remove the old attachment first.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::Reads;
    type Input = AttachmentAddInput;
    type Output = AttachmentAddOutput;
    /// The SHA-256 and the size of the stored content.
    type Prepared = (String, u64);

    fn prepare(env: &Env, input: &Self::Input) -> Result<Self::Prepared> {
        // First, so that bad input does not cost the reading of a large file.
        validate::long_text("notes", &input.notes)?;
        if let Some(media_type) = &input.media_type {
            validate::name("media_type", media_type)?;
        }
        let source = Source {
            reader: files::open_source(env.home(), "path", &input.path, validate::file_size)?,
            path: &input.path,
        };
        env.blobs().put(source, "path").map_err(|error| {
            if error.code() == ErrorCode::Io && error.hint().is_none() {
                return error.with_hint(
                    "Check that the file can be read and that the disk of the store has free \
                     space, then send the same call again.",
                );
            }
            error
        })
    }

    fn run(
        tx: &Tx<'_>,
        input: &Self::Input,
        (sha256, size): Self::Prepared,
    ) -> Result<Self::Output> {
        let filename = safe_filename(input.filename.as_ref().unwrap_or(&input.path));
        let media_type = match &input.media_type {
            Some(media_type) => media_type.clone(),
            None => media_type_of(&filename).to_owned(),
        };
        let (attachment, added) = attachments::attach(
            tx,
            NewAttachment {
                part_id: input.part_id,
                sha256,
                size,
                filename,
                kind: input.kind,
                media_type,
                notes: input.notes.clone(),
            },
        )?;
        Ok(AttachmentAddOutput {
            attachment,
            part_id: input.part_id,
            added,
        })
    }
}

/// A file whose read errors name it.
struct Source<'a, R> {
    reader: R,
    path: &'a str,
}

impl<R: Read> Read for Source<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reader
            .read(buffer)
            .map_err(|error| io::Error::new(error.kind(), format!("`{}`: {error}", self.path)))
    }
}

fn media_type_of(filename: &str) -> &'static str {
    filename
        .rsplit_once('.')
        .and_then(|(_, extension)| {
            MEDIA_TYPES
                .iter()
                .find(|(known, _)| extension.eq_ignore_ascii_case(known))
        })
        .map_or(UNKNOWN_MEDIA_TYPE, |(_, media_type)| media_type)
}

/// Copies an attachment to a file.
pub struct AttachmentExport;

/// Which attachment, and where to.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentExportInput {
    /// The attachment, from part_get or a search row.
    pub attachment_id: AttachmentId,
    /// The absolute path on this machine to write to: an existing directory, which gets the file
    /// under its stored name, or a file name in an existing directory.
    pub dest: String,
    /// Replace the file when it exists.
    #[serde(default)]
    pub overwrite: bool,
}

/// The written file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentExportOutput {
    /// The absolute path of the written file.
    pub path: String,
    /// The name the attachment is stored under.
    pub filename: String,
    /// Bytes.
    pub size: u64,
    /// The SHA-256 of the content in lowercase hexadecimal.
    pub sha256: String,
    /// What the file is.
    pub kind: AttachmentKind,
}

impl Op for AttachmentExport {
    const NAME: &'static str = "attachment_export";
    const DESCRIPTION: &'static str = "Copy an attachment to a file on this machine and return \
        the absolute path written; the content itself is never returned. To give a 3D model to \
        a CAD tool, take the id of the attachment from part_get or a search row and export it \
        to the folder of the project. `dest` is an absolute path: an existing directory or a \
        new file name in one. An existing file is replaced only with `overwrite: true`.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::Writes;
    type Input = AttachmentExportInput;
    type Output = AttachmentExportOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let (_, attachment) = attachments::find(tx, input.attachment_id)?;
        let path = files::write_dest(
            tx.env().home(),
            &input.dest,
            // The row may have been changed by another program.
            &safe_filename(&attachment.filename),
            input.overwrite,
            |file| attachments::copy_content(tx, &attachment, file),
        )?;
        Ok(AttachmentExportOutput {
            path: path.display().to_string(),
            filename: attachment.filename,
            size: attachment.size,
            sha256: attachment.sha256,
            kind: attachment.kind,
        })
    }
}

/// Removes an attachment.
pub struct AttachmentRemove;

/// Which attachment.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentRemoveInput {
    /// The attachment, from part_get or a search row.
    pub attachment_id: AttachmentId,
    /// The part the attachment has to be of. One of another part is then `not_found`.
    // Left out when absent, so that calls recorded before the field existed still replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_id: Option<PartId>,
}

/// What was removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentRemoveOutput {
    /// The removed attachment.
    pub attachment_id: AttachmentId,
    /// The part it belonged to.
    pub part_id: PartId,
}

impl Op for AttachmentRemove {
    const NAME: &'static str = "attachment_remove";
    const DESCRIPTION: &'static str = "Remove a file from a part, for example to replace it \
        with a newer version under the same name. Take the id of the attachment from part_get. \
        Send `part_id` too to be sure that only a file of this part is removed. \
        Copies that were exported stay where they are.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = AttachmentRemoveInput;
    type Output = AttachmentRemoveOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let part_id = attachments::remove(tx, input.attachment_id, input.part_id)?;
        Ok(AttachmentRemoveOutput {
            attachment_id: input.attachment_id,
            part_id,
        })
    }
}

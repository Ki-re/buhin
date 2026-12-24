//! The files of a part: "Add file", the download and the page that removes one (DESIGN sections 4.3 and 5.4).

use std::path::Path;

use axum::response::Response;
use buhin_core::Error;
use buhin_core::model::{Attachment, AttachmentKind, Part};
use buhin_core::ops::attachments::{
    AttachmentAdd, AttachmentAddInput, AttachmentExport, AttachmentExportInput, AttachmentRemove,
    AttachmentRemoveInput,
};
use maud::Html;

use super::{Fields, Question, confirm, first_choice, href, load, parents, plain, size_limit};
use crate::download::download_file;
use crate::format::kind_label;
use crate::page::{Failure, Notice, PageRequest, Values, redirect};
use crate::problem::{ControlPlace, Problem};
use crate::temp::TempFile;
use crate::ui::button::{Variant, button};
use crate::ui::controls::{Choice, Control};
use crate::ui::form::{self, Form, Prefix, Submit};
use crate::ui::join;
use crate::upload::Upload;

/// The kind of record that an address names.
const KIND: &str = "attachment";

pub(super) const CONTROLS: &[ControlPlace<'_>] = &[
    ControlPlace::new(Prefix::File, "kind", "Kind"),
    ControlPlace::new(Prefix::File, "notes", "Notes"),
    ControlPlace {
        path: Some("path"),
        is_file: true,
        ..ControlPlace::new(Prefix::File, "file", "File")
    },
];

pub(super) fn form(request: &PageRequest, part: &Part, again: Option<(&Values, &Problem)>) -> Html {
    let empty = Values::default();
    let fields = Fields {
        controls: CONTROLS,
        values: again.map_or(&empty, |(values, _)| values),
        problem: again.map(|(_, problem)| problem),
        stored: None,
    };
    let kinds: Vec<_> = [first_choice(kind_label(AttachmentKind::Other))]
        .into_iter()
        .chain(named_kinds().map(|kind| Choice {
            text: kind_label(kind),
            ..plain(kind.as_str())
        }))
        .collect();
    let hint = format!("Any type, at most {}.", size_limit());
    form::form(&Form {
        prefix: Prefix::File,
        action: &format!("{}/attachments", href(part)),
        submit: Submit::Upload {
            csrf: request.csrf(),
        },
        hidden: &[],
        values: None,
        fields: &[
            fields.select("kind", false, None, &kinds),
            fields.textarea("notes"),
            fields.field(
                "file",
                true,
                Some(join(&[&hint])),
                Control::File { accept: None },
            ),
        ],
        actions: &[button("Add file", Variant::Secondary)],
    })
}

/// The kinds with a value of their own. "Other" is what the operation takes without one.
fn named_kinds() -> impl Iterator<Item = AttachmentKind> {
    let kinds = AttachmentKind::ALL.iter().copied();
    kinds.filter(|kind| *kind != AttachmentKind::Other)
}

pub(super) fn add(
    request: &PageRequest,
    values: &Values,
    upload: &Upload,
) -> Result<Response, Failure> {
    let part_id = request.id("id", "part")?;
    let kind = match values.get("kind") {
        "" => AttachmentKind::Other,
        text => named_kinds()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(|| Error::invalid_input("kind", super::NOT_AN_OPTION))?,
    };
    let added = request.run::<AttachmentAdd>(AttachmentAddInput {
        part_id,
        path: text_of(upload.path())?.to_owned(),
        kind,
        filename: Some(upload.filename().to_owned()),
        media_type: None,
        notes: values.get("notes").to_owned(),
    })?;
    let target = format!("/parts/{}", added.output.part_id);
    Ok(redirect(target, Notice::Saved)?)
}

/// The part in the address and its file.
fn load_file(request: &PageRequest) -> Result<(Part, Attachment), Failure> {
    let part = load(request)?;
    let id = request.id("attachment_id", KIND)?;
    let mut files = part.attachments.iter();
    let file = files.find(|file| file.id == id).cloned();
    let file = file.ok_or_else(|| Error::not_found(KIND, id))?;
    Ok((part, file))
}

fn remove_page(request: &PageRequest, failure: Option<&Failure>) -> Result<Response, Failure> {
    let (part, file) = load_file(request)?;
    let question = Question {
        before: "Remove ",
        name: &file.filename,
        after: "?",
        sentence: "The file is no longer attached to this part. To undo this you need the \
                   original file.",
        button: "Remove file",
        not_done: "the file was not removed",
        parents: parents(&part),
    };
    confirm(request, &part, question, failure)
}

pub(super) fn show_remove(request: &PageRequest) -> Result<Response, Failure> {
    remove_page(request, None)
}

pub(super) fn remove_again(
    request: &PageRequest,
    _: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    remove_page(request, Some(failure))
}

pub(super) fn remove(request: &PageRequest, _: &Values) -> Result<Response, Failure> {
    let part_id = request.id("id", "part")?;
    request.run::<AttachmentRemove>(AttachmentRemoveInput {
        attachment_id: request.id("attachment_id", KIND)?,
        part_id: Some(part_id),
    })?;
    Ok(redirect(format!("/parts/{part_id}"), Notice::Removed)?)
}

/// Hands the file out.
pub(super) fn download(request: &PageRequest) -> Result<Response, Failure> {
    let (_, file) = load_file(request)?;
    let temp = TempFile::new(request.home())?;
    request.run::<AttachmentExport>(AttachmentExportInput {
        attachment_id: file.id,
        dest: text_of(temp.path())?.to_owned(),
        overwrite: false,
    })?;
    Ok(download_file(temp, &file.filename, &file.media_type)?)
}

/// The path of a temporary file, as an operation takes it.
fn text_of(path: &Path) -> Result<&str, Error> {
    path.to_str().ok_or_else(|| {
        Error::io("the path of the store has characters that cannot be written as text")
    })
}

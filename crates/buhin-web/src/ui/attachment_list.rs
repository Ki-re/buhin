//! Attachment list, DESIGN section 3.23.

use buhin_core::model::{Attachment, AttachmentKind};
use maud::{Html, html};

use super::button::link_button_small;
use super::hidden_text::hidden_text;
use super::link::download_link;
use super::time::date;
use super::{join, recorded_text};

/// The name of a kind of file, for the list and for the select of the form that adds a file.
pub fn kind_label(kind: AttachmentKind) -> &'static str {
    match kind {
        AttachmentKind::Model3d => "3D model",
        AttachmentKind::Source => "Model source",
        AttachmentKind::Datasheet => "Datasheet",
        AttachmentKind::Image => "Image",
        AttachmentKind::Footprint => "Footprint",
        AttachmentKind::Symbol => "Symbol",
        AttachmentKind::Other => "Other",
    }
}

/// The files of the part at `part_href`. Those of an archived part are not removable.
pub fn attachment_list(part_href: &str, files: &[Attachment], removable: bool) -> Html {
    html! {
        ul class="attachment-list" {
            @for file in files {
                li { (item(&format!("{part_href}/attachments/{}", file.id), file, removable)) }
            }
        }
    }
}

fn item(href: &str, file: &Attachment, removable: bool) -> Html {
    let name = &file.filename;
    html! {
        @if has_preview(file) {
            img class="attachment-preview" src=(href) alt={ "Preview of " (name) } loading="lazy";
        }
        div {
            p { (download_link(href, recorded_text::line(name))) }
            p class="attachment-meta" {
                (kind_label(file.kind)) ", " (file_size(file.size)) ", added " (date(file.created_at))
            }
            @if !file.notes.is_empty() { (recorded_text::block(&file.notes)) }
            @if removable {
                (link_button_small(
                    join(&[&"Remove file", &hidden_text(&format!(" {name}"))]),
                    &format!("{href}/remove"),
                ))
            }
        }
    }
}

/// Only pictures that cannot contain a script are shown.
fn has_preview(file: &Attachment) -> bool {
    file.kind == AttachmentKind::Image
        && matches!(
            file.media_type.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        )
}

/// A file size in powers of 1000: `999 B`, `18.2 kB`, `1.5 MB`.
fn file_size(bytes: u64) -> String {
    let (unit, name) = match bytes {
        0..1_000 => return format!("{bytes} B"),
        // From here on kB would round to 1000.0.
        1_000..999_950 => (1_000, "kB"),
        _ => (1_000_000, "MB"),
    };
    let tenth = unit / 10;
    let tenths = bytes / tenth + u64::from(bytes % tenth >= tenth / 2);
    format!("{}.{} {name}", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, elements, example, text};

    const PART: &str = "/parts/0193f1c0-0000-7000-8000-000000000001";

    fn label() -> Attachment {
        Attachment {
            id: "0193f1c3-0000-7000-8000-000000000001".parse().unwrap(),
            kind: AttachmentKind::Image,
            filename: "reel-label.png".to_owned(),
            media_type: "image/png".to_owned(),
            size: 18_200,
            sha256: "0".repeat(64),
            notes: String::new(),
            created_at: "2026-12-24T10:00:00.000Z".parse().unwrap(),
        }
    }

    #[test]
    fn renders_the_example() {
        assert_same(
            &attachment_list(PART, &[label()], true),
            &example("3.23", 0),
        );
    }

    #[test]
    fn shows_only_safe_pictures() {
        let shown = |kind, media_type: &str| {
            let file = Attachment {
                kind,
                media_type: media_type.to_owned(),
                ..label()
            };
            elements(&attachment_list(PART, &[file], true), "img") == 1
        };
        for media_type in ["image/png", "image/jpeg", "image/gif", "image/webp"] {
            assert!(shown(AttachmentKind::Image, media_type), "{media_type}");
        }
        for media_type in ["image/svg+xml", "application/pdf", "text/html", ""] {
            assert!(!shown(AttachmentKind::Image, media_type), "{media_type}");
        }
        assert!(!shown(AttachmentKind::Datasheet, "image/png"));
    }

    #[test]
    fn an_archived_part_keeps_its_files() {
        let list = attachment_list(PART, &[label()], false);
        assert_eq!(elements(&list, "a[download]"), 1);
        assert_eq!(elements(&list, ".button"), 0);
    }

    #[test]
    fn notes_follow_the_details() {
        let file = Attachment {
            notes: "Front\nBack".to_owned(),
            ..label()
        };
        let list = attachment_list(PART, &[file], true);
        assert_eq!(
            text(&list, ".attachment-meta + .recorded-text"),
            "Front\nBack"
        );
        assert_eq!(elements(&list, ".recorded-text + .button"), 1);
    }

    #[test]
    fn names_every_kind() {
        for (kind, name) in [
            (AttachmentKind::Model3d, "3D model"),
            (AttachmentKind::Source, "Model source"),
            (AttachmentKind::Datasheet, "Datasheet"),
            (AttachmentKind::Image, "Image"),
            (AttachmentKind::Footprint, "Footprint"),
            (AttachmentKind::Symbol, "Symbol"),
            (AttachmentKind::Other, "Other"),
        ] {
            assert_eq!(kind_label(kind), name);
        }
    }

    #[test]
    fn writes_sizes_with_one_decimal() {
        for (bytes, size) in [
            (0, "0 B"),
            (999, "999 B"),
            (1_000, "1.0 kB"),
            (18_249, "18.2 kB"),
            (18_250, "18.3 kB"),
            (999_949, "999.9 kB"),
            (999_950, "1.0 MB"),
            (268_435_456, "268.4 MB"),
        ] {
            assert_eq!(file_size(bytes), size);
        }
    }

    #[test]
    fn escapes_every_text() {
        let file = Attachment {
            filename: HOSTILE.to_owned(),
            notes: HOSTILE.to_owned(),
            ..label()
        };
        // Three addresses, the alternative text, the name twice and the notes.
        assert_escaped(&attachment_list(HOSTILE, &[file], true), 7);
    }
}

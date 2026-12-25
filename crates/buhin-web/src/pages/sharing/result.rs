//! The pages after an import and after a check (DESIGN section 5.3).

use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::id::PartId;
use buhin_core::ops::package::{
    ImportAction, ImportReason, InspectedPart, LocalPart, PackageImportOutput, PackageInspectOutput,
};
use maud::Html;

use super::{TITLE, header, site_page};
use crate::format::{counted, quantity};
use crate::pages::parts::{column, maker};
use crate::ui::alert::{Alert, alert};
use crate::ui::breadcrumbs::breadcrumbs;
use crate::ui::button::{Variant, actions, link_button};
use crate::ui::description_list::description_list;
use crate::ui::empty_state::empty_state;
use crate::ui::link::link;
use crate::ui::panel::panel;
use crate::ui::sentence::sentence;
use crate::ui::table::{ColumnKind, table};
use crate::ui::time::date;
use crate::ui::{join, recorded_text};

/// A result page: its alert and content, and the way on.
fn page(title: &str, alert: Html, content: Vec<Html>, (text, href): (&str, &str)) -> Response {
    let path = breadcrumbs(&[("/sharing", join(&[&TITLE]))], join(&[&title]));
    let on = actions(&[link_button(text, href, Variant::Secondary)]);
    let start = [path, alert, header(title)];
    let blocks = start.into_iter().chain(content).chain([on]);
    site_page(StatusCode::OK, title, blocks.map(Some).collect())
}

/// The warnings of an operation as items of the alert.
fn items(warnings: &[String]) -> Vec<Html> {
    let warnings = warnings.iter();
    warnings
        .map(|warning| recorded_text::line(warning))
        .collect()
}

// The import.

pub(super) fn imported(output: &PackageImportOutput) -> Response {
    page(
        "Import finished",
        counts(output),
        outcomes(output),
        ("Show parts", "/parts"),
    )
}

/// The alert with the number of parts of each outcome.
fn counts(output: &PackageImportOutput) -> Html {
    let created = counted(output.created.len() as u64, "part", "parts");
    let (replaced, skipped) = (output.replaced.len(), output.skipped.len());
    let conflicts = output.conflicts.len();
    let counts = format!(
        "{created} created, {replaced} replaced, {skipped} skipped, {conflicts} in conflict."
    );
    if conflicts == 0 && output.warnings.is_empty() {
        let title = format!("Import finished: {counts}");
        return alert(Alert::Success, join(&[&title]), &[]);
    }
    let title = format!("import finished: {counts}");
    alert(Alert::Warning, join(&[&title]), &items(&output.warnings))
}

/// A panel for each outcome that has parts.
fn outcomes(output: &PackageImportOutput) -> Vec<Html> {
    let no_reason = |part: &LocalPart| vec![part_cell(Some(part.part_id), &part.name)];
    let created = output.created.iter().map(no_reason).collect();
    let replaced = output.replaced.iter().map(no_reason).collect();
    let skipped = output.skipped.iter().map(|part| {
        let name = part_cell(Some(part.part_id), &part.name);
        vec![name, reason(part.reason, &[])]
    });
    let conflicts = output.conflicts.iter().map(|part| {
        let name = part_cell(part.part_id, &part.name);
        vec![name, reason(part.reason, &part.local)]
    });
    let all: [(&str, Vec<_>); 4] = [
        ("Created", created),
        ("Replaced", replaced),
        ("Skipped", skipped.collect()),
        ("Conflicts", conflicts.collect()),
    ];
    let columns = ["Part", "Reason"].map(|header| column(header, ColumnKind::Text));
    all.into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(title, rows)| panel(title, &[], &[table(title, &columns, &rows)]))
        .collect()
}

/// The name of a part, as a link when the store has it.
fn part_cell(id: Option<PartId>, name: &str) -> Html {
    let name = recorded_text::line(name);
    match id {
        Some(id) => link(&format!("/parts/{id}"), name),
        None => name,
    }
}

/// Comma-separated quoted links to matching stored parts.
fn linked_names(stored: &[LocalPart]) -> Html {
    let mut names = Vec::new();
    for part in stored {
        let comma = if names.is_empty() { "" } else { ", " };
        let name = part_cell(Some(part.part_id), &part.name);
        names.push(join(&[&comma, &"“", &name, &"”"]));
    }
    let names: Vec<_> = names.iter().map(|name| name as _).collect();
    join(&names)
}

/// Why a part was left out and what to do. `stored` are the parts that it matches.
fn reason(reason: ImportReason, stored: &[LocalPart]) -> Html {
    let (before, after) = match reason {
        ImportReason::Exists => return join(&[&"You already have this part."]),
        ImportReason::Similar => (
            "It looks like ",
            ". If all such parts of the file are different components, import it again with \
             “Import parts that may be duplicates”.",
        ),
        ImportReason::SeveralTargets => (
            "It matches different parts of yours: ",
            ". Correct their manufacturer or MPN, then import again.",
        ),
        ImportReason::SharedTarget => (
            "Another part of the file matches the same part of yours: ",
            ". Edit that part or fix the duplicate in the file, then import again.",
        ),
        ImportReason::Archived => ("", " is archived. Restore it, then import again."),
        ImportReason::StockUnit => (
            "",
            " has another stock unit, which cannot be changed. Keep the existing part, or add a \
             separate part with the other stock unit.",
        ),
        ImportReason::OfferLimit => (
            "",
            " would have too many offers. Remove some, then import again.",
        ),
        ImportReason::AttachmentLimit => (
            "",
            " would have too many files. Remove some, then import again.",
        ),
    };
    join(&[&before, &linked_names(stored), &after])
}

// The check.

pub(super) fn checked(output: &PackageInspectOutput) -> Response {
    let alert = match output.warnings.as_slice() {
        [] => alert(Alert::Success, join(&[&"The file is valid."]), &[]),
        warnings => alert(
            Alert::Warning,
            join(&[&"check these points."]),
            &items(warnings),
        ),
    };
    let content = contents(output);
    page("Contents of the file", alert, content, (TITLE, "/sharing"))
}

fn contents(output: &PackageInspectOutput) -> Vec<Html> {
    let package = &output.package;
    let author = (!package.author.is_empty()).then(|| recorded_text::line(&package.author));
    let about: Vec<_> = [
        ("Name", Some(recorded_text::line(&package.name))),
        ("Author", author),
        ("Created", Some(date(package.created_at))),
    ]
    .into_iter()
    .filter_map(|(term, value)| Some((join(&[&term]), value?)))
    .collect();
    let says = "Nothing was imported. The table shows what importing with these options would do.";
    vec![
        sentence(join(&[&says])),
        description_list(&about),
        parts(&output.parts),
    ]
}

fn action_label(action: ImportAction) -> &'static str {
    match action {
        ImportAction::Create => "Create",
        ImportAction::Replace => "Replace",
        ImportAction::Skip => "Skip",
        ImportAction::Conflict => "Conflict",
    }
}

fn inspect_reason(part: &InspectedPart) -> Html {
    match part.action {
        ImportAction::Create => join(&[]),
        ImportAction::Replace if part.local.is_empty() => join(&[]),
        ImportAction::Replace => join(&[&"Replaces ", &linked_names(&part.local), &"."]),
        ImportAction::Skip if part.local.is_empty() => join(&[&"You already have this part."]),
        ImportAction::Skip => join(&[&"You already have ", &linked_names(&part.local), &"."]),
        ImportAction::Conflict => match part.reason {
            Some(why) => reason(why, &part.local),
            None => join(&[]),
        },
    }
}

fn parts(parts: &[InspectedPart]) -> Html {
    if parts.is_empty() {
        return empty_state(&[
            join(&[&"The file contains no parts."]),
            join(&[&"Choose another file."]),
        ]);
    }
    let columns = [
        column("Part", ColumnKind::Text),
        column("Action", ColumnKind::Text),
        column("Reason", ColumnKind::Text),
        column("Category", ColumnKind::Text),
        column("Package", ColumnKind::Text),
        column("Manufacturer and MPN", ColumnKind::Text),
        column("Offers", ColumnKind::Number),
        column("Files", ColumnKind::Number),
        column("Stock", ColumnKind::Number),
    ];
    let rows: Vec<_> = parts
        .iter()
        .map(|part| {
            let package = part.package.as_deref().map(recorded_text::line);
            let stock = part.stock.map(|stock| quantity(stock, &part.stock_unit));
            vec![
                recorded_text::line(&part.name),
                join(&[&action_label(part.action)]),
                inspect_reason(part),
                recorded_text::line(&part.category),
                package.unwrap_or_else(|| join(&[])),
                maker(part.manufacturer.as_deref(), part.mpn.as_deref()),
                join(&[&part.offers]),
                join(&[&part.attachments.len()]),
                join(&[&stock.unwrap_or_default()]),
            ]
        })
        .collect();
    table("Parts in the file", &columns, &rows)
}

#[cfg(test)]
mod tests {
    use buhin_core::ops::package::{ConflictingPart, SkippedPart};
    use serde_json::json;

    use super::*;
    use crate::ui::layout::stack;
    use crate::ui::testing::{attribute, elements, text};

    fn stored(number: u8, name: &str) -> LocalPart {
        LocalPart {
            part_id: format!("0193f1c0-0000-7000-8000-00000000000{number}")
                .parse()
                .unwrap(),
            name: name.to_owned(),
        }
    }

    #[test]
    fn each_reason_is_the_text_of_the_design() {
        // A copy of the table in DESIGN section 5.3.
        let table = [
            (ImportReason::Exists, "You already have this part."),
            (
                ImportReason::Similar,
                "It looks like “X”, “Y”. If all such parts of the file are different \
                 components, import it again with “Import parts that may be duplicates”.",
            ),
            (
                ImportReason::SeveralTargets,
                "It matches different parts of yours: “X”, “Y”. Correct their manufacturer or \
                 MPN, then import again.",
            ),
            (
                ImportReason::SharedTarget,
                "Another part of the file matches the same part of yours: “X”. Edit that part or \
                 fix the duplicate in the file, then import again.",
            ),
            (
                ImportReason::Archived,
                "“X” is archived. Restore it, then import again.",
            ),
            (
                ImportReason::StockUnit,
                "“X” has another stock unit, which cannot be changed. Keep the existing part, or \
                 add a separate part with the other stock unit.",
            ),
            (
                ImportReason::OfferLimit,
                "“X” would have too many offers. Remove some, then import again.",
            ),
            (
                ImportReason::AttachmentLimit,
                "“X” would have too many files. Remove some, then import again.",
            ),
        ];
        assert_eq!(table.map(|(reason, _)| reason), *ImportReason::ALL);
        let both = [stored(1, "X"), stored(2, "Y")];
        for (why, expected) in table {
            let stored = if expected.contains("“Y”") {
                &both[..]
            } else {
                &both[..1]
            };
            let markup = sentence(reason(why, stored));
            assert_eq!(text(&markup, "p"), expected);
            let links = ["“X”", "“Y”"].map(|name| expected.matches(name).count());
            assert_eq!(
                elements(&markup, "a"),
                links.iter().sum::<usize>(),
                "{expected}"
            );
        }
    }

    #[test]
    fn an_outcome_without_parts_has_no_panel() {
        let mut output = PackageImportOutput::default();
        assert!(outcomes(&output).is_empty());
        assert_eq!(
            text(&counts(&output), ".alert-success"),
            "Import finished: 0 parts created, 0 replaced, 0 skipped, 0 in conflict."
        );

        output.conflicts.push(ConflictingPart {
            part_id: None,
            name: "new".to_owned(),
            reason: ImportReason::Similar,
            local: vec![stored(1, "X")],
        });
        output.skipped.push(SkippedPart {
            part_id: stored(2, "").part_id,
            name: "old".to_owned(),
            reason: ImportReason::Exists,
        });
        output.created.push(stored(3, "first"));
        let page = stack(&outcomes(&output));
        assert_eq!(elements(&page, ".panel"), 3);
        for (number, title) in [(1, "Created"), (2, "Skipped"), (3, "Conflicts")] {
            let panel = format!(".panel:nth-child({number})");
            assert_eq!(text(&page, &format!("{panel} h2")), title);
            assert_eq!(text(&page, &format!("{panel} caption")), title);
        }
        // Without an id there is no page to link.
        assert_eq!(elements(&page, "th a"), 2);
        assert_eq!(
            attribute(&page, ".panel:nth-child(3) td a", "href").unwrap(),
            format!("/parts/{}", stored(1, "").part_id)
        );
        assert_eq!(
            text(&counts(&output), ".alert-warning"),
            "Warning: import finished: 1 part created, 0 replaced, 1 skipped, 1 in conflict."
        );
    }

    #[test]
    fn a_file_without_parts_says_so() {
        let output = json!({
            "package": {
                "id": "0193f1c2-0000-7000-8000-000000000001", "name": "Lamp", "description": "",
                "author": "", "created_at": "2026-12-24T10:00:00.000Z", "generator": "x",
            },
            "digest": "", "counts": {"parts": 0, "attachments": 0},
        });
        let page = stack(&contents(&serde_json::from_value(output).unwrap()));
        assert_eq!(elements(&page, "table"), 0);
        assert_eq!(
            text(&page, ".empty-state"),
            "The file contains no parts.Choose another file."
        );
        assert_eq!(elements(&page, "dt"), 2);
    }

    #[test]
    fn check_renders_action_local_part_and_reason() {
        let local = stored(1, "Local resistor");
        let make = |action, local: Vec<LocalPart>, reason| InspectedPart {
            id: stored(2, "").part_id,
            name: "File resistor".to_owned(),
            category: "resistor".to_owned(),
            package: None,
            manufacturer: None,
            mpn: None,
            stock_unit: "pcs".to_owned(),
            offers: 0,
            attachments: Vec::new(),
            stock: None,
            action,
            local,
            reason,
        };
        let rows = [
            make(ImportAction::Create, Vec::new(), None),
            make(ImportAction::Replace, vec![local.clone()], None),
            make(
                ImportAction::Skip,
                vec![local.clone()],
                Some(ImportReason::Exists),
            ),
            make(ImportAction::Skip, Vec::new(), Some(ImportReason::Exists)),
            make(
                ImportAction::Conflict,
                vec![local.clone()],
                Some(ImportReason::StockUnit),
            ),
        ];
        let table = parts(&rows);
        assert_eq!(elements(&table, "tbody th a"), 0);
        assert_eq!(elements(&table, "tbody td a"), 3);
        let expected = [
            "",
            "Replaces “Local resistor”.",
            "You already have “Local resistor”.",
            "You already have this part.",
            "“Local resistor” has another stock unit, which cannot be changed. Keep the existing \
             part, or add a separate part with the other stock unit.",
        ];
        for (index, want) in expected.iter().enumerate() {
            let cell = format!("tbody tr:nth-child({}) td:nth-of-type(2)", index + 1);
            assert_eq!(text(&table, &cell), *want, "row {index}");
        }
    }
}

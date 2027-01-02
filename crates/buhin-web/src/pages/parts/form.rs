//! The form that adds and edits a part (DESIGN section 4.4).

use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::Error;
use buhin_core::catalog::CatalogDescription;
use buhin_core::error;
use buhin_core::model::Part;
use buhin_core::ops::catalog::{CatalogDescribe, CatalogDescribeInput};
use buhin_core::ops::parts::{PartCreate, PartSavedOutput, PartUpdate, PartUpdateInput};
use maud::Html;

use super::fields::{self, Changes};
use super::{Fields, Page, explain, first_choice, href, load, parents, plain, refusal};
use crate::page::{Failure, Notice, PageRequest, Values, redirect};
use crate::problem::{Answer, ControlPlace, FormPlace, Problem, answer, error_page};
use crate::ui::alert::{Alert, alert};
use crate::ui::button::{Variant, actions, button, link_button};
use crate::ui::controls::{Checkbox, Control, checkbox};
use crate::ui::form::{Form, Prefix, Submit, field_group, form};
use crate::ui::sentence::sentence;
use crate::ui::{join, recorded_text};

const ADD: &str = "Add part";
const EDIT: &str = "Edit part";
const REVISION: &str = "expected_revision";

const fn place(name: &'static str, label: &'static str) -> ControlPlace<'static> {
    ControlPlace::new(Prefix::Part, name, label)
}

const CONTROLS: &[ControlPlace<'_>] = &[
    place("name", "Name"),
    place("category", "Category"),
    place(
        "allow_duplicate",
        "This is a different component. Save it anyway.",
    ),
    place("stock_unit", "Stock unit"),
    place("initial_stock", "Quantity in stock"),
    place("location", "Location"),
    place("manufacturer", "Manufacturer"),
    place("mpn", "MPN"),
    place("package", "Package"),
    place("params", "Parameters"),
    place("dimensions-length_mm", "Length in mm"),
    place("dimensions-width_mm", "Width in mm"),
    place("dimensions-height_mm", "Height in mm"),
    place("dimensions-diameter_mm", "Diameter in mm"),
    place("dimensions-pin_pitch_mm", "Pin pitch in mm"),
    place("dimensions-pin_count", "Pin count"),
    place("dimensions-row_spacing_mm", "Row spacing in mm"),
    place("dimensions-weight_g", "Weight in g"),
    place("dimensions-mounting_holes", "Mounting holes"),
    place("dimensions-notes", "Notes on dimensions"),
    place("tags", "Tags"),
    place("description", "Description"),
    place("notes", "Notes"),
    place("extra", "Extra data"),
];

/// How the form comes back after a failure.
struct Again<'a> {
    problem: &'a Problem,
    /// After a revision conflict, what is stored now and the names of the controls that differ.
    stored: Option<(&'a Values, &'a [&'a str])>,
}

pub(super) fn show_new(request: &PageRequest) -> Result<Response, Failure> {
    let values = vec![("stock_unit".to_owned(), "pcs".to_owned())];
    render(request, None, &values.into(), None)
}

pub(super) fn create(request: &PageRequest, values: &Values) -> Result<Response, Failure> {
    let input = fields::create(values).map_err(Failure::Invalid)?;
    let saved = request.run::<PartCreate>(input)?.output;
    let above = vec![
        ("/parts".to_owned(), join(&[&"Parts"])),
        ("/parts/new".to_owned(), join(&[&ADD])),
    ];
    after(&saved, above)
}

pub(super) fn create_again(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    let tags = fields::tag_lines(values);
    let place = FormPlace {
        not_done: "the part was not saved",
        controls: CONTROLS,
        lines: &[("tags", &tags)],
        ..FormPlace::default()
    };
    match answer(request, failure, &place) {
        Answer::Form(problem) => {
            let again = Again {
                problem: &problem,
                stored: None,
            };
            render(request, None, values, Some(again))
        }
        Answer::Page(response) => Ok(response),
        // There is no record in the address.
        Answer::Record { .. } => Ok(error_page(failure, request.at())),
    }
}

pub(super) fn show_edit(request: &PageRequest) -> Result<Response, Failure> {
    let part = load(request)?;
    if let Some(answer) = refusal(request, &part)? {
        return Ok(answer);
    }
    render(request, Some(&part), &fields::shown(&part), None)
}

pub(super) fn update(request: &PageRequest, values: &Values) -> Result<Response, Failure> {
    let part = load(request)?;
    let Changes {
        patch,
        differing,
        mut errors,
    } = fields::changes(&part, values);
    let expected_revision = values.get(REVISION).parse().ok();
    if expected_revision.is_none() {
        let text = "the form is not complete. Open it again.";
        errors.push(Error::invalid_input(REVISION, text));
    }
    if !errors.is_empty() {
        return Err(Failure::Invalid(errors));
    }
    // Also the second of two submits, whose changes are already there.
    if differing.is_empty() && !part.archived {
        return Ok(redirect(href(&part), Notice::Saved)?);
    }
    let saved = request.run::<PartUpdate>(PartUpdateInput {
        part_id: part.id,
        expected_revision,
        patch,
    })?;
    let saved = saved.output;
    let mut above = parents(&saved.part);
    above.push((format!("{}/edit", href(&part)), join(&[&EDIT])));
    after(&saved, above)
}

pub(super) fn update_again(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    let part = load(request)?;
    let is_changed =
        matches!(failure, Failure::Op(error) if error.code() == error::REVISION_CONFLICT);
    let stored = fields::shown(&part);
    let differing = match is_changed {
        true => fields::changes(&part, values).differing,
        false => Vec::new(),
    };
    let tags = fields::tag_lines(values);
    let place = FormPlace {
        not_done: "the part was not saved",
        controls: CONTROLS,
        differing: &differing,
        lines: &[("tags", &tags)],
        ..FormPlace::default()
    };
    match explain(request, &part, failure, place)? {
        Ok(problem) => {
            let again = Again {
                problem: &problem,
                stored: is_changed.then_some((&stored, &differing)),
            };
            render(request, Some(&part), values, Some(again))
        }
        Err(answer) => Ok(answer),
    }
}

/// The way on after a success: the part, or a page with the warnings.
fn after(saved: &PartSavedOutput, above: Vec<(String, Html)>) -> Result<Response, Failure> {
    let href = href(&saved.part);
    if saved.warnings.is_empty() {
        return Ok(redirect(href, Notice::Saved)?);
    }
    let warnings: Vec<_> = saved.warnings.iter().map(|text| join(&[text])).collect();
    let title = join(&[&"check these points."]);
    let open = link_button("Open part", &href, Variant::Secondary);
    Ok(Page {
        title: "Part saved",
        parents: above,
        alert: Some(alert(Alert::Warning, title, &warnings)),
        content: vec![actions(&[open])],
        ..Page::EMPTY
    }
    .answer())
}

/// The page with the form: for a new part, or for `part`.
fn render(
    request: &PageRequest,
    part: Option<&Part>,
    values: &Values,
    again: Option<Again<'_>>,
) -> Result<Response, Failure> {
    let problem = again.as_ref().map(|again| again.problem);
    let stored = again.as_ref().and_then(|again| again.stored);
    let shown = Fields {
        controls: CONTROLS,
        values,
        problem,
        stored,
    };
    let catalog = request.run::<CatalogDescribe>(CatalogDescribeInput {})?;
    let key = match problem {
        Some(_) => request.submitted_key().to_owned(),
        None => request.new_key()?,
    };
    // The next submit is about what the page shows now.
    let revision = part.map(|part| match (problem, stored) {
        (Some(_), None) => values.get(REVISION).to_owned(),
        _ => part.revision.to_string(),
    });
    let hidden = revision.as_deref().map(|revision| (REVISION, revision));
    let target = part.map_or_else(|| "/parts".to_owned(), href);
    let form = form(&Form {
        prefix: Prefix::Part,
        action: &target,
        submit: Submit::Post {
            csrf: request.csrf(),
            idempotency_key: Some(&key),
        },
        hidden: hidden.as_slice(),
        values: None,
        fields: &controls(&shown, part, &catalog.output),
        actions: &[
            button("Save part", Variant::Primary),
            link_button("Cancel", &target, Variant::Secondary),
        ],
    });
    let list = || vec![("/parts".to_owned(), join(&[&"Parts"]))];
    Ok(Page {
        status: problem.map_or(StatusCode::OK, |problem| problem.status),
        title: if part.is_some() { EDIT } else { ADD },
        parents: part.map_or_else(list, parents),
        alert: problem.map(|problem| problem.alert.clone()),
        content: vec![form],
        ..Page::EMPTY
    }
    .answer())
}

fn controls(fields: &Fields<'_>, part: Option<&Part>, catalog: &CatalogDescription) -> Vec<Html> {
    let name = Control::Text {
        value: fields.value("name"),
        suggestions: &[],
    };
    let hint = "What you would search for, for example “10k 0805 1% resistor”.";
    let categories = catalog
        .categories
        .iter()
        .map(|category| plain(&category.id));
    let categories: Vec<_> = [first_choice("Choose a category")]
        .into_iter()
        .chain(categories)
        .collect();
    let mut all = vec![
        fields.field("name", true, Some(join(&[&hint])), name),
        fields.select("category", true, None, &categories),
    ];
    let tick = fields.value("allow_duplicate");
    let is_offered = fields
        .problem
        .is_some_and(|problem| problem.allow_duplicate);
    if part.is_none() && (is_offered || !tick.is_empty()) {
        all.push(checkbox(&Checkbox {
            prefix: Prefix::Part,
            name: "allow_duplicate",
            value: "true",
            label: "This is a different component. Save it anyway.",
            checked: tick == "true",
            error: fields.error("allow_duplicate"),
        }));
    }
    if part.is_none() {
        let units: Vec<_> = catalog.stock_units.iter().map(|unit| plain(unit)).collect();
        let hint = Some(join(&[&"It cannot be changed later."]));
        all.push(fields.select("stock_unit", false, hint, &units));
        all.push(fields.number("initial_stock", true));
    }
    all.extend(["location", "manufacturer", "mpn", "package"].map(|name| fields.text(name, false)));
    let (params, tags) = part.map(fields::kept).unwrap_or_default();
    all.push(fields.lines("params", "One per line, for example “resistance: 4k7”."));
    all.extend(kept(&params));
    let holes = "One per line: x, y and diameter in mm, for example “3.5, 3.5, 3.2”.";
    all.push(field_group(
        "Dimensions",
        &[
            fields.number("dimensions-length_mm", false),
            fields.number("dimensions-width_mm", false),
            fields.number("dimensions-height_mm", false),
            fields.number("dimensions-diameter_mm", false),
            fields.number("dimensions-pin_pitch_mm", false),
            fields.number("dimensions-pin_count", true),
            fields.number("dimensions-row_spacing_mm", false),
            fields.number("dimensions-weight_g", false),
            fields.lines("dimensions-mounting_holes", holes),
            fields.textarea("dimensions-notes"),
        ],
    ));
    all.push(fields.lines("tags", "One per line, for example “smd”."));
    all.extend(kept(&tags));
    all.push(fields.textarea("description"));
    all.push(fields.textarea("notes"));
    all.push(fields.lines("extra", "One JSON object, for example {\"reel\": 7}."));
    all
}

/// The entries that a line list cannot show, below its field.
fn kept(entries: &[String]) -> Vec<Html> {
    let text = "Not shown above, because it has a line break. Saving keeps it:";
    let entry = |entry: &String| [sentence(join(&[&text])), recorded_text::block(entry)];
    entries.iter().flat_map(entry).collect()
}

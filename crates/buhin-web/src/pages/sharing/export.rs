//! The export of `/sharing` (DESIGN section 4.9), and the download of one part as a `.buhin` file.

use axum::response::Response;
use buhin_core::normalize::safe_filename;
use buhin_core::ops::package::{PackageExport, PackageExportInput};
use buhin_core::ops::parts::{PartSearch, PartSearchInput};
use buhin_core::ops::projects::{ProjectGet, ProjectGetInput};
use buhin_core::{Error, ErrorCode};
use maud::Html;

use super::{Again, Failed, fields, projects, radio_group, read_tick, render, tick};
use crate::download::download_file;
use crate::page::{Failure, PageRequest, Values};
use crate::pages::parts::{NOT_AN_OPTION, all_parts, load};
use crate::pages::project_select::ProjectSelect;
use crate::problem::{Answer, ControlPlace, FormPlace, answer};
use crate::temp::TempFile;
use crate::ui::button::{Variant, button};
use crate::ui::empty_state::empty_state;
use crate::ui::form::{Form, Prefix, Submit, form};
use crate::ui::sentence::sentence;
use crate::ui::{join, panel};

const NO_PARTS: &str = "There are no parts to export yet.";

const PARTS: ControlPlace<'_> = ControlPlace {
    first_radio: Some("all"),
    ..ControlPlace::new(Prefix::Export, "parts", "Parts to export")
};
const PROJECT: ControlPlace<'_> = ControlPlace {
    selects: Some("project"),
    ..ControlPlace::new(Prefix::Export, "project", "Project")
};
const INCLUDE_STOCK: ControlPlace<'_> = ControlPlace::new(
    Prefix::Export,
    "include_stock",
    "Include stock and location",
);
const EXPORT: &[ControlPlace<'_>] = &[PARTS, PROJECT, INCLUDE_STOCK];

pub(super) fn panel(
    request: &PageRequest,
    projects: &ProjectSelect,
    again: Again<'_>,
) -> Result<Html, Failure> {
    const HEADING: &str = "Export a .buhin file";
    // The errors link to the controls, so the form stays also when there is nothing to export.
    if again.is_none() && !has_parts(request)? {
        return Ok(panel::panel(
            HEADING,
            &[],
            &[empty_state(&[join(&[&NO_PARTS])])],
        ));
    }
    let empty = Values::default();
    let fields = fields(EXPORT, again, &empty);
    let options = [("all", "All parts"), ("project", "The parts of a project")];
    let hint = projects.more().map(|more| join(&[&more]));
    let form = form(&Form {
        prefix: Prefix::Export,
        action: "/sharing/export",
        submit: Submit::Get,
        hidden: &[],
        values: None,
        fields: &[
            radio_group(fields, PARTS, &options),
            fields.select(PROJECT.name, false, hint, &projects.options()),
            tick(fields, INCLUDE_STOCK, "true"),
        ],
        actions: &[button("Download .buhin file", Variant::Secondary)],
    });
    let warning = "The file contains names, notes, extra data and listing links as they are \
                   stored. Read them before you share it.";
    Ok(panel::panel(
        HEADING,
        &[],
        &[sentence(join(&[&warning])), form],
    ))
}

/// Whether there is a part that is not archived.
fn has_parts(request: &PageRequest) -> Result<bool, Failure> {
    let input = PartSearchInput {
        limit: 1,
        ..all_parts()
    };
    Ok(request.run::<PartSearch>(input)?.output.total > 0)
}

pub(super) fn show(request: &PageRequest) -> Result<Response, Failure> {
    let query = request.query();
    parts(request, query).or_else(|failure| again(request, query, &failure))
}

fn parts(request: &PageRequest, query: &Values) -> Result<Response, Failure> {
    let mut errors = Vec::new();
    let mut refuse = |place: ControlPlace<'_>, text| {
        errors.push(Error::invalid_input(place.name, text));
    };
    let chosen = query.optional(PROJECT.name);
    match (query.get(PARTS.name), chosen) {
        ("" | "all", None) | ("project", Some(_)) => {}
        ("" | "all", Some(_)) => refuse(
            PROJECT,
            "“All parts” does not use a project. Choose “None”, or choose “The parts of a \
             project”.",
        ),
        ("project", None) => refuse(PROJECT, "choose the project."),
        _ => refuse(PARTS, NOT_AN_OPTION),
    }
    let include_stock = read_tick(query, INCLUDE_STOCK.name, "true");
    let include_stock = include_stock.map_err(|error| errors.push(error));
    let (true, Ok(include_stock)) = (errors.is_empty(), include_stock) else {
        return Err(Failure::Invalid(errors));
    };

    let nothing = PackageExportInput {
        include_stock,
        ..nothing()
    };
    let (name, input) = match chosen {
        None => {
            let all = PackageExportInput {
                all: true,
                ..nothing
            };
            ("Buhin parts".to_owned(), all)
        }
        Some(slug) => {
            let project = slug.to_owned();
            let found = request.run::<ProjectGet>(ProjectGetInput { project })?;
            let project = found.output.project;
            // The operation also takes an id, which the select does not offer.
            if project.slug != slug {
                return Err(Error::not_found("project", slug).into());
            }
            let of_project = PackageExportInput {
                project: Some(project.slug),
                ..nothing
            };
            (project.name, of_project)
        }
    };
    send(request, &name, input).map_err(|failure| match failure {
        Failure::Op(error) => explain_empty(error).into(),
        other => other,
    })
}

/// Says in the words of the page that a selection has no parts. Any other error stays.
fn explain_empty(error: Error) -> Error {
    if error.code() != ErrorCode::INVALID_INPUT {
        return error;
    }
    match error
        .details()
        .get("field")
        .and_then(|field| field.as_str())
    {
        Some("all") => Error::invalid_input("all", NO_PARTS),
        Some("project") => Error::invalid_input(
            "project",
            "this project has no parts to export. Choose another one.",
        ),
        _ => error,
    }
}

/// An export that selects nothing yet.
fn nothing() -> PackageExportInput {
    PackageExportInput {
        part_ids: Vec::new(),
        project: None,
        all: false,
        dest: String::new(),
        overwrite: false,
        name: None,
        description: String::new(),
        author: String::new(),
        include_stock: false,
    }
}

fn again(request: &PageRequest, query: &Values, failure: &Failure) -> Result<Response, Failure> {
    let projects = projects(request, query.optional(PROJECT.name))?;
    let gone = projects.is_gone().then_some(PROJECT.name);
    let form = FormPlace {
        not_done: "nothing was exported",
        controls: EXPORT,
        gone: gone.as_slice(),
        ..FormPlace::default()
    };
    match answer(request, failure, &form) {
        Answer::Form(problem) => render(request, &projects, Some(Failed::Export(query, &problem))),
        // No address of this page names a record.
        Answer::Record { .. } => Err(failure.clone()),
        Answer::Page(response) => Ok(response),
    }
}

/// Hands one part out, also an archived one.
pub(super) fn part(request: &PageRequest) -> Result<Response, Failure> {
    let part = load(request)?;
    let input = PackageExportInput {
        part_ids: vec![part.id],
        ..nothing()
    };
    send(request, &part.name, input)
}

/// Exports these parts to a file with this name.
fn send(request: &PageRequest, name: &str, input: PackageExportInput) -> Result<Response, Failure> {
    let temp = TempFile::new(request.home())?;
    // Made safe first, or a name that ends with a slash would lose all but the extension.
    let filename = format!("{}.buhin", safe_filename(name));
    let input = PackageExportInput {
        dest: filename.clone(),
        name: Some(name.to_owned()),
        ..input
    };
    request.run_with_file::<PackageExport>(temp.path(), input)?;
    let media_type = "application/vnd.buhin.package+zip";
    Ok(download_file(temp, &filename, media_type)?)
}

//! `/sharing`: the page, the import and the check of `.buhin` files (DESIGN section 4.9).

mod export;
mod result;

use axum::Router;
use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::Error;
use buhin_core::ops::package::{
    OnConflict, PackageImport, PackageImportInput, PackageInspect, StockMode,
};
use buhin_core::ops::projects::ProjectStatusFilter;
use maud::Html;

use super::parts::{Fields, NOT_A_TICK, NOT_AN_OPTION, size_limit};
use super::project_select::ProjectSelect;
use crate::app::App;
use crate::page::{self, Failure, PageRequest, Values, html};
use crate::problem::{Answer, ControlPlace, FormPlace, Problem, answer};
use crate::ui::button::{Variant, button, button_to};
use crate::ui::controls::{Checkbox, Control, Radios, checkbox, radios};
use crate::ui::form::{Form, Prefix, Submit, form};
use crate::ui::join;
use crate::ui::layout::split;
use crate::ui::page_header::{PageHeader, page_header};
use crate::ui::panel::panel;
use crate::ui::shell::{Frame, NavEntry, Shell, shell};
use crate::upload::{Upload, upload};

const TITLE: &str = "Import and export";

const ON_CONFLICT: ControlPlace<'_> = ControlPlace {
    first_radio: Some("skip"),
    ..ControlPlace::new(Prefix::Import, "on_conflict", "Parts that already exist")
};
const ALLOW_DUPLICATES: ControlPlace<'_> = ControlPlace::new(
    Prefix::Import,
    "allow_duplicates",
    "Import parts that may be duplicates",
);
const STOCK: ControlPlace<'_> = ControlPlace::new(
    Prefix::Import,
    "stock",
    "Add the stock in the file (new parts only)",
);
const FILE: ControlPlace<'_> = ControlPlace {
    path: Some("path"),
    is_file: true,
    ..ControlPlace::new(Prefix::Import, "file", "File")
};
const IMPORT: &[ControlPlace<'_>] = &[ON_CONFLICT, ALLOW_DUPLICATES, STOCK, FILE];

/// The routes of these pages. An imported file has at most `max_file_bytes`.
pub fn routes(max_file_bytes: u64) -> Router<App> {
    Router::new()
        .route("/sharing", page::get(show))
        .route(
            "/sharing/import",
            upload(max_file_bytes, import, import_again),
        )
        .route("/sharing/check", upload(max_file_bytes, check, check_again))
        .route("/sharing/export", page::get(export::show))
        .route("/parts/{id}/package", page::get(export::part))
}

/// The form of the page that failed: its values and what it shows.
#[derive(Clone, Copy)]
enum Failed<'a> {
    Import(&'a Values, &'a Problem),
    Export(&'a Values, &'a Problem),
}

fn show(request: &PageRequest) -> Result<Response, Failure> {
    render(request, &projects(request, None)?, None)
}

fn projects(request: &PageRequest, chosen: Option<&str>) -> Result<ProjectSelect, Failure> {
    ProjectSelect::load(request, ProjectStatusFilter::All, chosen)
}

fn render(
    request: &PageRequest,
    projects: &ProjectSelect,
    failed: Option<Failed<'_>>,
) -> Result<Response, Failure> {
    let (import, export) = match failed {
        Some(Failed::Import(values, problem)) => (Some((values, problem)), None),
        Some(Failed::Export(values, problem)) => (None, Some((values, problem))),
        None => (None, None),
    };
    let problem = import.or(export).map(|(_, problem)| problem);
    let content = split(
        &[import_panel(request, import)],
        &[export::panel(request, projects, export)?],
    );
    Ok(site_page(
        problem.map_or(StatusCode::OK, |problem| problem.status),
        TITLE,
        vec![
            problem.map(|problem| problem.alert.clone()),
            Some(header(TITLE)),
            Some(content),
        ],
    ))
}

/// A page of this section. Only a page with an error summary has another status than 200.
fn site_page(status: StatusCode, title: &str, blocks: Vec<Option<Html>>) -> Response {
    let frame = Shell {
        title,
        error: status != StatusCode::OK,
        frame: Frame::Site(Some(NavEntry::Sharing)),
    };
    let blocks: Vec<_> = blocks.into_iter().flatten().collect();
    html(status, shell(&frame, &blocks))
}

fn header(title: &str) -> Html {
    page_header(&PageHeader {
        title: join(&[&title]),
        badges: &[],
        list_count: None,
        actions: &[],
    })
}

type Again<'a> = Option<(&'a Values, &'a Problem)>;

fn fields<'a>(controls: &'a [ControlPlace<'a>], again: Again<'a>, empty: &'a Values) -> Fields<'a> {
    Fields {
        controls,
        values: again.map_or(empty, |(values, _)| values),
        problem: again.map(|(_, problem)| problem),
        stored: None,
    }
}

fn radio_group(fields: Fields<'_>, place: ControlPlace<'_>, options: &[(&str, &str)]) -> Html {
    radios(&Radios {
        prefix: place.prefix,
        name: place.name,
        legend: place.label,
        options,
        selected: fields.value(place.name),
        error: fields.error(place.name),
    })
}

fn tick(fields: Fields<'_>, place: ControlPlace<'_>, value: &str) -> Html {
    checkbox(&Checkbox {
        prefix: place.prefix,
        name: place.name,
        value,
        label: place.label,
        checked: fields.value(place.name) == value,
        error: fields.error(place.name),
    })
}

/// Reads a checkbox that sends `value`.
fn read_tick(values: &Values, name: &str, value: &str) -> Result<bool, Error> {
    match values.get(name) {
        "" => Ok(false),
        sent if sent == value => Ok(true),
        _ => Err(Error::invalid_input(name, NOT_A_TICK)),
    }
}

// The import.

fn import_panel(request: &PageRequest, again: Again<'_>) -> Html {
    let empty = Values::default();
    let fields = fields(IMPORT, again, &empty);
    let options = [
        ("skip", "Keep my version"),
        (
            "replace",
            "Replace the description, parameters and notes with those in the file. This cannot \
             be undone.",
        ),
    ];
    let hint = format!(
        "At most {}. After “Check file”, choose the file again to import it.",
        size_limit()
    );
    let accept = Some(".buhin");
    let form = form(&Form {
        prefix: Prefix::Import,
        action: "/sharing/import",
        submit: Submit::Upload {
            csrf: request.csrf(),
        },
        hidden: &[],
        values: None,
        fields: &[
            radio_group(fields, ON_CONFLICT, &options),
            tick(fields, ALLOW_DUPLICATES, "true"),
            tick(fields, STOCK, StockMode::Apply.as_str()),
            fields.field(
                FILE.name,
                true,
                Some(join(&[&hint])),
                Control::File { accept },
            ),
        ],
        actions: &[
            button("Import file", Variant::Primary),
            button_to("Check file", "/sharing/check"),
        ],
    });
    panel("Import a .buhin file", &[], &[form])
}

/// Reads the form of an import, which a check sends too.
fn read_import(values: &Values, filename: &str) -> Result<PackageImportInput, Failure> {
    let on_conflict = OnConflict::from_name(values.get(ON_CONFLICT.name))
        .ok_or_else(|| Error::invalid_input(ON_CONFLICT.name, NOT_AN_OPTION));
    let allow_duplicates = read_tick(values, ALLOW_DUPLICATES.name, "true");
    let stock = read_tick(values, STOCK.name, StockMode::Apply.as_str());
    match (on_conflict, allow_duplicates, stock) {
        (Ok(on_conflict), Ok(allow_duplicates), Ok(stock)) => Ok(PackageImportInput {
            path: filename.to_owned(),
            on_conflict,
            allow_duplicates,
            stock: match stock {
                true => StockMode::Apply,
                false => StockMode::Ignore,
            },
        }),
        (on_conflict, allow_duplicates, stock) => {
            let errors = [on_conflict.err(), allow_duplicates.err(), stock.err()];
            Err(Failure::Invalid(errors.into_iter().flatten().collect()))
        }
    }
}

fn import(request: &PageRequest, values: &Values, upload: &Upload) -> Result<Response, Failure> {
    let input = read_import(values, upload.filename())?;
    let imported = request.run_with_file::<PackageImport>(upload.path(), input)?;
    Ok(result::imported(&imported.output))
}

fn check(request: &PageRequest, values: &Values, upload: &Upload) -> Result<Response, Failure> {
    let input = read_import(values, upload.filename())?;
    let checked = request.run_with_file::<PackageInspect>(upload.path(), input)?;
    Ok(result::checked(&checked.output))
}

fn import_again(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    upload_again(request, values, failure, "nothing was imported")
}

fn check_again(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    upload_again(request, values, failure, "the file was not checked")
}

fn upload_again(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
    not_done: &str,
) -> Result<Response, Failure> {
    let form = FormPlace {
        not_done,
        controls: IMPORT,
        ..FormPlace::default()
    };
    match answer(request, failure, &form) {
        Answer::Form(problem) => {
            let failed = Failed::Import(values, &problem);
            render(request, &projects(request, None)?, Some(failed))
        }
        // No address of this page names a record.
        Answer::Record { .. } => Err(failure.clone()),
        Answer::Page(response) => Ok(response),
    }
}

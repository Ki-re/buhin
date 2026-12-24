//! A project with its BOM (DESIGN section 4.7), its archive and taking its parts from stock.

use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::Error;
use buhin_core::model::{Project, ProjectStatus};
use buhin_core::ops::bom::{BomAllocate, BomAllocateInput, BomShortage};
use buhin_core::ops::projects::{
    ProjectGetOutput, ProjectPatch, ProjectUpdate, ProjectUpdateInput,
};
use maud::Html;

use super::bom;
use super::projects::{
    ARCHIVED, Page, address, again, column, crumbs, is_archived, keep, load, of_active,
    plain_header, site_page,
};
use crate::format::{parse_whole, quantity};
use crate::page::{Failure, Notice, PageRequest, Values, notice_alert, redirect};
use crate::problem::{Answer, ControlPlace, FormPlace, Problem, Record, answer};
use crate::ui::alert::{Alert, alert};
use crate::ui::badge::{Badge, badge};
use crate::ui::button::{Variant, actions, button, link_button};
use crate::ui::confirmation::{Confirmation, confirmation};
use crate::ui::controls::{Checkbox, Control, checkbox};
use crate::ui::form::{ButtonForm, Field, Form, Prefix, Submit, button_form, field, form};
use crate::ui::link::link;
use crate::ui::page_header::{PageHeader, page_header};
use crate::ui::panel::panel;
use crate::ui::table::{ColumnKind, table};
use crate::ui::{join, recorded_text};

/// Which form of the page failed. It keeps its idempotency key; every other one gets a new key.
#[derive(Clone, Copy)]
enum Failed<'a> {
    Restore,
    Take(&'a Values, &'a Problem),
}

/// What the page shows besides the project.
#[derive(Default)]
struct Shown<'a> {
    /// The filter and the order of the BOM. Empty when the page answers for another address, whose
    /// query is not about the BOM.
    query: Values,
    /// The status and the error summary of a write that failed.
    refused: Option<(StatusCode, Html)>,
    failed: Option<Failed<'a>>,
    /// What is wrong with the address of a download.
    export: Option<Error>,
}

pub(super) fn show(request: &PageRequest) -> Page {
    let shown = Shown {
        query: request.query().clone(),
        ..Shown::default()
    };
    page(request, shown)
}

/// The page after a write that an archived project refused.
pub(super) fn refused_page(request: &PageRequest, status: StatusCode, alert: Html) -> Page {
    let shown = Shown {
        refused: Some((status, alert)),
        ..Shown::default()
    };
    page(request, shown)
}

/// The page after a download that was not possible.
pub(super) fn export_page(request: &PageRequest, error: Option<Error>) -> Page {
    let shown = Shown {
        query: request.query().clone(),
        export: error,
        ..Shown::default()
    };
    page(request, shown)
}

fn page(request: &PageRequest, shown: Shown<'_>) -> Page {
    let found = load(request)?;
    let project = &found.project;
    let is_archived = is_archived(project);
    let (view, bom) = bom::read(request, &shown.query, shown.export)?;
    let invalid = bom.as_ref().err();
    let error = shown
        .refused
        .or_else(|| invalid.map(|problem| (problem.status, problem.alert.clone())));
    let (status, alert) = match error {
        Some((status, alert)) => (status, Some(alert)),
        None => {
            let archived = || is_archived.then(|| alert(Alert::Info, join(&[&ARCHIVED]), &[]));
            (
                StatusCode::OK,
                notice_alert(request.query()).or_else(archived),
            )
        }
    };

    let mut buttons = Vec::new();
    if is_archived {
        buttons.push(restore_form(request, project, shown.failed)?);
    } else {
        let to = |text, page: &str, variant| {
            let href = format!("{}{page}", address(project));
            link_button(text, &href, variant)
        };
        buttons.push(to("Add BOM line", "/bom/new", Variant::Primary));
        buttons.push(to("Edit project", "/edit", Variant::Secondary));
        buttons.push(to(ARCHIVE, "/archive", Variant::Secondary));
    }
    let archived_badge = is_archived.then(|| badge(Badge::Archived));
    let count = bom.as_ref().ok().map(bom::status_line);
    let header = page_header(&PageHeader {
        title: recorded_text::line(&project.name),
        badges: archived_badge.as_slice(),
        list_count: count.as_deref(),
        actions: &buttons,
    });

    let htmx = status == StatusCode::OK;
    let region = bom::region(project, &view, bom.as_ref(), htmx);
    let description = &project.description;
    let take = match shown.failed {
        _ if is_archived => None,
        // Its errors link to its controls, so it stays also when the last line is gone.
        Some(Failed::Take(values, problem)) => Some(Some((values, problem))),
        _ => (found.bom_lines > 0).then_some(None),
    };
    let take = take
        .map(|again| take_panel(request, project, again))
        .transpose()?;
    let blocks = vec![
        Some(crumbs(None, &[], recorded_text::line(&project.name))),
        alert,
        Some(header),
        (!description.is_empty()).then(|| recorded_text::block(description)),
        Some(panel("Bill of materials", &[], &[region])),
        take,
        allocated(&found),
    ];
    Ok(site_page(status, &project.name, blocks))
}

fn allocated(found: &ProjectGetOutput) -> Option<Html> {
    if found.allocations.is_empty() {
        return None;
    }
    let columns = [
        column("Part", ColumnKind::Text),
        column("Quantity", ColumnKind::Number),
    ];
    let rows: Vec<_> = found
        .allocations
        .iter()
        .map(|part| {
            let href = format!("/parts/{}", part.part_id);
            vec![
                link(&href, recorded_text::line(&part.name)),
                join(&[&quantity(part.quantity, &part.stock_unit)]),
            ]
        })
        .collect();
    let title = "Allocated parts";
    Some(panel(title, &[], &[table(title, &columns, &rows)]))
}

// Archive and restore.

const ARCHIVE: &str = "Archive project";

fn set_status(request: &PageRequest, status: ProjectStatus, notice: Notice) -> Page {
    let input = ProjectUpdateInput {
        project: request.param("slug").to_owned(),
        expected_revision: None,
        patch: ProjectPatch {
            status: Some(status),
            ..ProjectPatch::default()
        },
    };
    let project = request.run::<ProjectUpdate>(input)?.output.project;
    Ok(redirect(address(&project), notice)?)
}

pub(super) fn archive_page(request: &PageRequest) -> Page {
    of_active(request, |found| {
        let key = request.new_key()?;
        Ok(archive_confirmation(request, &found.project, &key, None))
    })
}

pub(super) fn archive(request: &PageRequest, _: &Values) -> Page {
    set_status(request, ProjectStatus::Archived, Notice::Archived)
}

pub(super) fn archive_again(request: &PageRequest, _: &Values, failure: &Failure) -> Page {
    let project = load(request)?.project;
    let form = FormPlace {
        not_done: "the project was not archived",
        ..FormPlace::default()
    };
    again(request, Some(&project), failure, form, |problem| {
        let key = request.submitted_key();
        Ok(archive_confirmation(request, &project, key, Some(problem)))
    })
}

fn archive_confirmation(
    request: &PageRequest,
    project: &Project,
    key: &str,
    problem: Option<&Problem>,
) -> Response {
    let cancel = address(project);
    let content = confirmation(&Confirmation {
        sentence: join(&[
            &"It cannot be changed until you restore it. Its BOM and the parts taken for it are \
              kept.",
        ]),
        action: &format!("{cancel}/archive"),
        csrf: request.csrf(),
        idempotency_key: key,
        text: ARCHIVE,
        cancel: &cancel,
    });
    let name = recorded_text::line(&project.name);
    let blocks = vec![
        Some(crumbs(Some(project), &[], join(&[&ARCHIVE]))),
        problem.map(|problem| problem.alert.clone()),
        Some(plain_header(join(&[&"Archive “", &name, &"”?"]))),
        Some(content),
    ];
    let status = problem.map_or(StatusCode::OK, |problem| problem.status);
    site_page(status, &format!("Archive “{}”?", project.name), blocks)
}

fn restore_form(
    request: &PageRequest,
    project: &Project,
    failed: Option<Failed<'_>>,
) -> Result<Html, Failure> {
    let key = match failed {
        Some(Failed::Restore) => request.submitted_key().to_owned(),
        _ => request.new_key()?,
    };
    Ok(button_form(&ButtonForm {
        action: &format!("{}/restore", address(project)),
        csrf: request.csrf(),
        idempotency_key: &key,
        text: "Restore project",
    }))
}

pub(super) fn restore(request: &PageRequest, _: &Values) -> Page {
    set_status(request, ProjectStatus::Active, Notice::Restored)
}

/// The one write of an archived project, so its failure is not that the project is archived.
pub(super) fn restore_again(request: &PageRequest, _: &Values, failure: &Failure) -> Page {
    let project = load(request)?.project;
    let form = FormPlace {
        not_done: "the project was not restored",
        record: Some(Record {
            name: &project.name,
            archived: is_archived(&project),
        }),
        ..FormPlace::default()
    };
    match answer(request, failure, &form) {
        Answer::Form(Problem { status, alert, .. }) | Answer::Record { status, alert } => page(
            request,
            Shown {
                refused: Some((status, alert)),
                failed: Some(Failed::Restore),
                ..Shown::default()
            },
        ),
        Answer::Page(response) => Ok(response),
    }
}

// Taking the parts.

const BUILDS: ControlPlace<'_> = ControlPlace::new(Prefix::Take, "builds", "Builds");
const PARTIAL: ControlPlace<'_> = ControlPlace::new(
    Prefix::Take,
    "partial",
    "Take what is available when stock is short",
);

fn take_panel(
    request: &PageRequest,
    project: &Project,
    again: Option<(&Values, &Problem)>,
) -> Result<Html, Failure> {
    let error = |name| again.and_then(|(_, problem)| problem.error(name));
    let entered = |name| again.map(|(values, _)| values.get(name));
    let key = match again {
        Some(_) => request.submitted_key().to_owned(),
        None => request.new_key()?,
    };
    let builds = field(&Field {
        prefix: BUILDS.prefix,
        name: BUILDS.name,
        label: BUILDS.label,
        required: true,
        hint: None,
        stored: None,
        error: error(BUILDS.name),
        control: Control::Number {
            value: entered(BUILDS.name).unwrap_or("1"),
            whole: true,
        },
    });
    let partial = checkbox(&Checkbox {
        prefix: PARTIAL.prefix,
        name: PARTIAL.name,
        value: "true",
        label: PARTIAL.label,
        checked: entered(PARTIAL.name) == Some("true"),
        error: error(PARTIAL.name),
    });
    let form = form(&Form {
        prefix: Prefix::Take,
        action: &format!("{}/take", address(project)),
        submit: Submit::Post {
            csrf: request.csrf(),
            idempotency_key: Some(&key),
        },
        hidden: &[],
        values: None,
        fields: &[builds, partial],
        actions: &[button("Take from stock", Variant::Secondary)],
    });
    Ok(panel("Take parts from stock", &[], &[form]))
}

pub(super) fn take(request: &PageRequest, values: &Values) -> Page {
    let mut errors = Vec::new();
    let builds = keep(parse_whole("builds", values.get("builds")), &mut errors);
    let partial = match values.get("partial") {
        "" => Ok(false),
        "true" => Ok(true),
        _ => {
            let message = "this value is not valid. Tick the box or leave it empty.";
            Err(Error::invalid_input("partial", message))
        }
    };
    let (Some(builds), Some(partial)) = (builds, keep(partial, &mut errors)) else {
        return Err(Failure::Invalid(errors));
    };
    let input = BomAllocateInput {
        project: request.param("slug").to_owned(),
        builds,
        partial,
    };
    // Before the write: a failure after it would say that nothing was taken.
    let project = load(request)?.project;
    let taken = request.run::<BomAllocate>(input)?.output;
    if taken.shortages.is_empty() {
        return Ok(redirect(address(&project), Notice::Allocated)?);
    }
    Ok(shortage_page(&project, &taken.shortages))
}

pub(super) fn take_again(request: &PageRequest, values: &Values, failure: &Failure) -> Page {
    let project = load(request)?.project;
    let form = FormPlace {
        not_done: "nothing was taken",
        controls: &[BUILDS, PARTIAL],
        ..FormPlace::default()
    };
    again(request, Some(&project), failure, form, |problem| {
        page(
            request,
            Shown {
                refused: Some((problem.status, problem.alert.clone())),
                failed: Some(Failed::Take(values, problem)),
                ..Shown::default()
            },
        )
    })
}

/// The result of taking less than the BOM needs (DESIGN section 5.3).
fn shortage_page(project: &Project, shortages: &[BomShortage]) -> Response {
    let title = "Not all parts were taken";
    let items: Vec<_> = shortages
        .iter()
        .map(|part| {
            let short = quantity(part.shortage, &part.stock_unit);
            let name = recorded_text::line(&part.name);
            join(&[&"“", &name, &"”: ", &short, &" short"])
        })
        .collect();
    let blocks = vec![
        Some(crumbs(Some(project), &[], join(&[&title]))),
        Some(alert(
            Alert::Warning,
            join(&[&"check these points."]),
            &items,
        )),
        Some(plain_header(join(&[&title]))),
        Some(actions(&[link_button(
            "Open project",
            &address(project),
            Variant::Secondary,
        )])),
    ];
    site_page(StatusCode::OK, title, blocks)
}

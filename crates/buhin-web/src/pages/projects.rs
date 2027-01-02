//! The list of projects (DESIGN section 4.6), and what the pages of a project share.

use axum::Router;
use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::error::ConflictReason;
use buhin_core::model::{Project, ProjectStatus};
use buhin_core::money::Currency;
use buhin_core::ops::projects::{
    ProjectGet, ProjectGetInput, ProjectGetOutput, ProjectList, ProjectListInput,
    ProjectListOutput, ProjectStatusFilter,
};
use buhin_core::{Error, ErrorCode, Result};
use maud::Html;

use super::{bom, bom_line, new_line, project, project_form};
use crate::app::App;
use crate::format::counted;
use crate::page::{Failure, PageRequest, Paging, Values, get, href, html, post};
use crate::problem::{Answer, ControlPlace, FormPlace, Problem, Record, answer};
use crate::ui::badge::{Badge, badge};
use crate::ui::breadcrumbs::breadcrumbs;
use crate::ui::button::{Variant, link_button};
use crate::ui::controls::{Choice, Control};
use crate::ui::empty_state::empty_state;
use crate::ui::filter_form::{FilterForm, filter_form};
use crate::ui::form::{Field, Prefix, field};
use crate::ui::link::link;
use crate::ui::list::list;
use crate::ui::page_header::{PageHeader, page_header};
use crate::ui::shell::{Frame, NavEntry, Shell, shell};
use crate::ui::table::{Column, ColumnKind, table};
use crate::ui::time::date;
use crate::ui::{join, recorded_text};

pub(super) const LIST: &str = "/projects";

/// The alert of an archived project.
pub(super) const ARCHIVED: &str = "This project is archived. Restore it to change it.";

/// What a page answers with.
pub(super) type Page = Result<Response, Failure>;

pub(crate) fn routes() -> Router<App> {
    let to_project = "/projects/{slug}";
    let below = |rest: &str| format!("{to_project}{rest}");
    Router::new()
        .route(
            LIST,
            get(show_list).merge(post(project_form::create, project_form::create_again)),
        )
        .route("/new-project", get(project_form::add_page))
        .route(
            to_project,
            get(project::show).merge(post(project_form::update, project_form::update_again)),
        )
        .route(&below("/edit"), get(project_form::edit_page))
        .route(
            &below("/archive"),
            get(project::archive_page).merge(post(project::archive, project::archive_again)),
        )
        .route(
            &below("/restore"),
            post(project::restore, project::restore_again),
        )
        .route(&below("/take"), post(project::take, project::take_again))
        .route(&below("/bom"), post(new_line::add, new_line::add_again))
        .route(&below("/bom/export"), get(bom::export))
        .route(&below("/bom/new"), get(new_line::add_page))
        .route(
            &below("/bom/{part_id}"),
            get(bom_line::edit_page).merge(post(bom_line::edit, bom_line::edit_again)),
        )
        .route(
            &below("/bom/{part_id}/remove"),
            get(bom_line::remove_page).merge(post(bom_line::remove, bom_line::remove_again)),
        )
}

// What the pages share.

/// The address of a project.
pub(super) fn address(project: &Project) -> String {
    format!("{LIST}/{}", project.slug)
}

pub(super) fn is_archived(project: &Project) -> bool {
    project.status == ProjectStatus::Archived
}

/// The project in the address.
pub(super) fn load(request: &PageRequest) -> Result<ProjectGetOutput> {
    let project = request.param("slug").to_owned();
    Ok(request
        .run::<ProjectGet>(ProjectGetInput { project })?
        .output)
}

/// Shows a page that leads to a change. An archived project answers like a refused write.
pub(super) fn of_active(
    request: &PageRequest,
    show: impl FnOnce(&ProjectGetOutput) -> Page,
) -> Page {
    let found = load(request)?;
    if is_archived(&found.project) {
        let form = FormPlace::default();
        return again(request, Some(&found.project), &refused(), form, |_| {
            Err(refused())
        });
    }
    show(&found)
}

fn refused() -> Failure {
    Error::conflict(
        ConflictReason::Archived.as_str(),
        "this project is archived",
    )
    .into()
}

/// Answers a write that failed. `show` is the page with the form. When the project is archived by
/// now, its page comes instead, because nothing else on it can be written.
pub(super) fn again(
    request: &PageRequest,
    project: Option<&Project>,
    failure: &Failure,
    form: FormPlace<'_>,
    show: impl FnOnce(&Problem) -> Page,
) -> Page {
    let form = FormPlace {
        record: project.map(|project| Record {
            name: &project.name,
            archived: is_archived(project),
        }),
        ..form
    };
    let answer = match answer(request, failure, &form) {
        Answer::Form(_) if project.is_some_and(is_archived) => answer(request, &refused(), &form),
        other => other,
    };
    match answer {
        Answer::Form(problem) => show(&problem),
        Answer::Record { status, alert } => project::refused_page(request, status, alert),
        Answer::Page(response) => Ok(response),
    }
}

/// What is wrong with the filter of a page. Any other failure becomes the error page.
pub(super) fn filter_problem(
    request: &PageRequest,
    failure: Failure,
    not_done: &str,
    controls: &[ControlPlace<'_>],
) -> Result<Problem, Failure> {
    let form = FormPlace {
        not_done,
        controls,
        ..FormPlace::default()
    };
    match &failure {
        Failure::Op(error) if error.code() != ErrorCode::INVALID_INPUT => Err(failure),
        _ => match answer(request, &failure, &form) {
            Answer::Form(problem) => Ok(problem),
            _ => Err(failure),
        },
    }
}

/// The value, or its error for the list of all that are wrong with a form.
pub(super) fn keep<T>(result: Result<T>, errors: &mut Vec<Error>) -> Option<T> {
    result.map_err(|error| errors.push(error)).ok()
}

/// The field `currency` of a form or a filter.
pub(super) fn currency(values: &Values) -> Result<Option<Currency>> {
    values.optional("currency").map(str::parse).transpose()
}

/// A page of the section "Projects". Only a page with an error summary has another status than
/// 200.
pub(super) fn site_page(status: StatusCode, title: &str, blocks: Vec<Option<Html>>) -> Response {
    let frame = Shell {
        title,
        error: status != StatusCode::OK,
        frame: Frame::Site(Some(NavEntry::Projects)),
    };
    let blocks: Vec<_> = blocks.into_iter().flatten().collect();
    html(status, shell(&frame, &blocks))
}

/// A page header with a title only.
pub(super) fn plain_header(title: Html) -> Html {
    page_header(&PageHeader {
        title,
        badges: &[],
        list_count: None,
        actions: &[],
    })
}

/// The path to a page below a project, or to one beside them.
pub(super) fn crumbs(project: Option<&Project>, more: &[(&str, Html)], current: Html) -> Html {
    let named = project.map(|project| (address(project), recorded_text::line(&project.name)));
    let mut parents = vec![(LIST, join(&[&"Projects"]))];
    parents.extend(
        named
            .iter()
            .map(|(href, name)| (href.as_str(), name.clone())),
    );
    parents.extend_from_slice(more);
    breadcrumbs(&parents, current)
}

/// A column that cannot be sorted.
pub(super) fn column(header: &str, kind: ColumnKind) -> Column<'_> {
    Column {
        header,
        kind,
        optional: false,
        sort: None,
    }
}

// The list.

const STATUS: ControlPlace<'_> = ControlPlace::new(Prefix::Filter, "status", "Status");

fn show_list(request: &PageRequest) -> Page {
    // The select offers the default as the empty value.
    let status = match request.query().get("status") {
        "active" => "",
        status => status,
    };
    let paging = Paging::of(request.query());
    let filter = match status.trim() {
        "" => Some(ProjectStatusFilter::default()),
        _ => ProjectStatusFilter::from_name(status),
    };
    let (found, problem) = match filter {
        Some(status) => {
            let input = ProjectListInput {
                status,
                query: None,
                limit: Paging::ROWS,
                offset: paging.offset(),
            };
            (Some(request.run::<ProjectList>(input)?.output), None)
        }
        None => {
            let message = "this value is not one of the options. Choose one of them.";
            let failure = Error::invalid_input("status", message).into();
            let problem = filter_problem(request, failure, "the list is not shown", &[STATUS])?;
            (None, Some(problem))
        }
    };

    let mut region = vec![list_filter(status, problem.as_ref())];
    if let Some(found) = &found {
        region.extend(rows(found, status, paging));
    }
    let count = found
        .as_ref()
        .map(|found| counted(found.total.unsigned_abs(), "project", "projects"));
    let header = page_header(&PageHeader {
        title: join(&[&"Projects"]),
        badges: &[],
        list_count: count.as_deref(),
        actions: &[link_button("Add project", "/new-project", Variant::Primary)],
    });
    let page_status = problem.as_ref().map_or(StatusCode::OK, |one| one.status);
    let alert = problem.map(|problem| problem.alert);
    let blocks = vec![alert, Some(header), Some(list(&region))];
    Ok(site_page(page_status, "Projects", blocks))
}

fn list_filter(status: &str, problem: Option<&Problem>) -> Html {
    let choice = |value, text| Choice {
        value,
        text,
        recorded: false,
    };
    let select = field(&Field {
        prefix: Prefix::Filter,
        name: STATUS.name,
        label: STATUS.label,
        required: false,
        hint: None,
        stored: None,
        error: problem.and_then(|problem| problem.error(STATUS.name)),
        control: Control::Select {
            options: &[
                choice("", "Active"),
                choice("archived", "Archived"),
                choice("all", "All"),
            ],
            selected: status,
        },
    });
    filter_form(&FilterForm {
        action: LIST,
        hidden: &[],
        values: None,
        fields: &[select],
        disclosure: None,
        search: false,
        clear: (!status.is_empty()).then_some(LIST),
        htmx: problem.is_none(),
    })
}

/// The table with its pagination, or the empty state.
fn rows(found: &ProjectListOutput, status: &str, paging: Paging) -> Vec<Html> {
    let filters = [("status", status)];
    if found.items.is_empty() {
        let sentences = if found.total > 0 {
            let first = href(LIST, &filters);
            [
                join(&[&"There are no projects on this page."]),
                join(&[&link(&first, join(&[&"Open the first page"])), &"."]),
            ]
        } else if status.is_empty() {
            [
                join(&[&"No projects yet."]),
                join(&[
                    &link("/new-project", join(&[&"Add a project"])),
                    &" to plan its parts.",
                ]),
            ]
        } else {
            [
                join(&[&"No project matches."]),
                join(&[&link(LIST, join(&[&"Clear the filters"])), &"."]),
            ]
        };
        return vec![empty_state(&sentences)];
    }
    let columns = ["Name", "Status", "Currency", "Updated"];
    let columns = columns.map(|header| column(header, ColumnKind::Text));
    let rows: Vec<_> = found
        .items
        .iter()
        .map(|project| {
            let status = match project.status {
                ProjectStatus::Active => join(&[&"Active"]),
                ProjectStatus::Archived => badge(Badge::Archived),
            };
            let currency = project.currency.as_ref().map_or("", Currency::as_str);
            vec![
                link(&address(project), recorded_text::line(&project.name)),
                status,
                join(&[&currency]),
                date(project.updated_at),
            ]
        })
        .collect();
    vec![
        table("Projects", &columns, &rows),
        paging.links(LIST, &filters, found.total),
    ]
}

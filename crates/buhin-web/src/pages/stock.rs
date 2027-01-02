//! `/stock` (DESIGN section 4.5).

use axum::Router;
use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::id::PartId;
use buhin_core::model::Part;
use buhin_core::ops::parts::{PartGet, PartGetInput};
use buhin_core::ops::projects::ProjectStatusFilter;
use buhin_core::ops::stock::{StockLog, StockLogEntry, StockLogInput, StockLogOutput};
use buhin_core::{Error, ErrorCode};
use maud::Html;

use super::parts::{column, project_link};
use super::project_select::ProjectSelect;
use crate::app::App;
use crate::format::{change, counted, quantity, reason_label};
use crate::page::{Failure, PageRequest, Paging, get, href, html};
use crate::problem::{Answer, ControlPlace, FormPlace, Problem, answer};
use crate::ui::controls::Control;
use crate::ui::description_list::description_list;
use crate::ui::empty_state::empty_state;
use crate::ui::filter_form::{FilterForm, filter_form};
use crate::ui::form::{Field, Prefix, field};
use crate::ui::link::link;
use crate::ui::list::list;
use crate::ui::page_header::{PageHeader, page_header};
use crate::ui::sentence::sentence;
use crate::ui::shell::{Frame, NavEntry, Shell, shell};
use crate::ui::table::{ColumnKind, table};
use crate::ui::time::date_time;
use crate::ui::{join, recorded_text};

const PATH: &str = "/stock";
const TITLE: &str = "Stock movements";
const NOTE: &str = "To correct the stock of a part, open the part and record a count.";

const PROJECT: ControlPlace<'_> = ControlPlace {
    selects: Some("project"),
    ..ControlPlace::new(Prefix::Filter, "project", "Project")
};
const CONTROLS: &[ControlPlace<'_>] = &[PROJECT];

/// The routes of this page.
pub fn routes() -> Router<App> {
    Router::new().route(PATH, get(show))
}

fn show(request: &PageRequest) -> Result<Response, Failure> {
    let values = request.query();
    let paging = Paging::of(values);
    let raw_part = values.optional("part");
    let raw_project = values.optional("project");

    let mut errors = Vec::new();
    let part = match raw_part {
        None => None,
        Some(text) => match text.parse::<PartId>() {
            Ok(part_id) => Some(
                request
                    .run::<PartGet>(PartGetInput { part_id })?
                    .output
                    .part,
            ),
            Err(_) => {
                errors.push(Error::invalid_input(
                    "part",
                    "this part address is not valid. Clear the filters, or open the part and \
                     follow “All movements of this part”.",
                ));
                None
            }
        },
    };
    let projects = ProjectSelect::load(request, ProjectStatusFilter::All, raw_project)?;
    let gone: &[&str] = if projects.is_gone() {
        &[PROJECT.name]
    } else {
        &[]
    };

    let found = if errors.is_empty() && !projects.is_gone() {
        let input = StockLogInput {
            part_id: part.as_ref().map(|part| part.id),
            project: raw_project.map(str::to_owned),
            reason: None,
            limit: Paging::ROWS,
            offset: paging.offset(),
        };
        request
            .run::<StockLog>(input)
            .map(|reply| reply.output)
            .map_err(Failure::from)
    } else {
        Err(Failure::Invalid(errors))
    };

    let filtered = raw_part.is_some() || raw_project.is_some();
    let selected = if projects.is_gone() {
        ""
    } else {
        raw_project.unwrap_or("")
    };
    let render_filter =
        |problem: Option<&Problem>| filters(part.as_ref(), &projects, selected, filtered, problem);
    let note = sentence(join(&[&NOTE]));

    match found {
        Ok(found) => {
            let count = counted(found.total.unsigned_abs(), "movement", "movements");
            let header = page_header(&PageHeader {
                title: join(&[&TITLE]),
                badges: &[],
                list_count: Some(&count),
                actions: &[],
            });
            let mut region = vec![render_filter(None)];
            region.extend(rows(&found, part.as_ref(), raw_project, paging));
            let frame = Shell {
                title: TITLE,
                error: false,
                frame: Frame::Site(Some(NavEntry::Stock)),
            };
            Ok(html(
                StatusCode::OK,
                shell(&frame, &[header, note, list(&region)]),
            ))
        }
        Err(failure) => {
            if let Failure::Op(error) = &failure
                && !matches!(
                    error.code(),
                    ErrorCode::INVALID_INPUT | ErrorCode::NOT_FOUND
                )
            {
                return Err(failure);
            }
            let place = FormPlace {
                not_done: "the list cannot be shown with this filter",
                controls: CONTROLS,
                gone,
                ..FormPlace::default()
            };
            match answer(request, &failure, &place) {
                Answer::Form(problem) => {
                    let header = page_header(&PageHeader {
                        title: join(&[&TITLE]),
                        badges: &[],
                        list_count: None,
                        actions: &[],
                    });
                    let region = [render_filter(Some(&problem))];
                    let frame = Shell {
                        title: TITLE,
                        error: true,
                        frame: Frame::Site(Some(NavEntry::Stock)),
                    };
                    Ok(html(
                        problem.status,
                        shell(&frame, &[problem.alert, header, note, list(&region)]),
                    ))
                }
                Answer::Page(response) => Ok(response),
                Answer::Record { .. } => Err(failure),
            }
        }
    }
}

fn filters(
    part: Option<&Part>,
    projects: &ProjectSelect,
    selected: &str,
    filtered: bool,
    problem: Option<&Problem>,
) -> Html {
    let part_id = part.map(|part| part.id.to_string());
    let hidden: Vec<_> = part_id.iter().map(|id| ("part", id.as_str())).collect();
    let values = part.map(|part| {
        let to_part = link(
            &format!("/parts/{}", part.id),
            recorded_text::line(&part.name),
        );
        description_list(&[(join(&[&"Part"]), to_part)])
    });
    let options = projects.options_with("Any project");
    let project = field(&Field {
        prefix: PROJECT.prefix,
        name: PROJECT.name,
        label: PROJECT.label,
        required: false,
        hint: projects.more().map(|more| join(&[&more])),
        stored: None,
        error: problem.and_then(|problem| problem.error(PROJECT.name)),
        control: Control::Select {
            options: &options,
            selected,
        },
    });
    filter_form(&FilterForm {
        action: PATH,
        hidden: &hidden,
        values,
        fields: &[project],
        disclosure: None,
        search: false,
        clear: filtered.then_some(PATH),
        htmx: problem.is_none(),
    })
}

fn rows(
    found: &StockLogOutput,
    part: Option<&Part>,
    project: Option<&str>,
    paging: Paging,
) -> Vec<Html> {
    let part_id = part.map(|part| part.id.to_string());
    let filters = [
        ("part", part_id.as_deref().unwrap_or("")),
        ("project", project.unwrap_or("")),
    ];
    if found.items.is_empty() {
        let filtered = part.is_some() || project.is_some();
        let empty = match found.total {
            0 if !filtered => empty_state(&[join(&[&"No stock movements yet."])]),
            0 => empty_state(&[
                join(&[&"No movement matches."]),
                join(&[&link(PATH, join(&[&"Clear the filters"])), &"."]),
            ]),
            _ => empty_state(&[
                join(&[&"This page is after the last one."]),
                link(&href(PATH, &filters), join(&[&"Show the first page"])),
            ]),
        };
        return vec![empty];
    }
    let columns = [
        column("When", ColumnKind::Text),
        column("Part", ColumnKind::Text),
        column("Change", ColumnKind::Number),
        column("Reason", ColumnKind::Text),
        column("On hand after", ColumnKind::Number),
        column("Project", ColumnKind::Text),
        column("By", ColumnKind::Text),
        column("Note", ColumnKind::Text),
    ];
    let rows: Vec<_> = found.items.iter().map(row).collect();
    vec![
        table("Stock movements, newest first", &columns, &rows),
        paging.links(PATH, &filters, found.total),
    ]
}

fn row(entry: &StockLogEntry) -> Vec<Html> {
    let movement = &entry.movement;
    vec![
        date_time(movement.created_at),
        link(
            &format!("/parts/{}", movement.part_id),
            recorded_text::line(&entry.part_name),
        ),
        join(&[&change(movement.quantity, &entry.stock_unit)]),
        join(&[&reason_label(movement.reason)]),
        join(&[&quantity(movement.balance_after, &entry.stock_unit)]),
        project_link(entry.project_slug.as_deref()),
        recorded_text::line(&movement.actor),
        recorded_text::line(&movement.note),
    ]
}

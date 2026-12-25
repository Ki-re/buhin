//! `/` (DESIGN section 4.1).

use axum::Router;
use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::ops::parts::{PartSearch, PartSearchInput};
use buhin_core::ops::projects::{
    ProjectList, ProjectListInput, ProjectListOutput, ProjectStatusFilter,
};
use buhin_core::ops::stock::{StockLog, StockLogEntry, StockLogInput};
use maud::Html;

use super::parts::{all_parts, column, empty_inventory, project_link};
use crate::app::App;
use crate::format::{change, reason_label};
use crate::page::{Failure, PageRequest, get, html};
use crate::ui::controls::Control;
use crate::ui::empty_state::empty_state;
use crate::ui::filter_form::{FilterForm, filter_form};
use crate::ui::form::{Field, Prefix, field};
use crate::ui::link::link;
use crate::ui::page_header::{PageHeader, page_header};
use crate::ui::panel::panel;
use crate::ui::shell::{Frame, NavEntry, Shell, shell};
use crate::ui::stats::{Stat, stats};
use crate::ui::table::{ColumnKind, table};
use crate::ui::time::{date, date_time};
use crate::ui::{join, recorded_text};

const TITLE: &str = "Dashboard";

/// The newest movements and the first projects that the page shows.
const ROWS: u32 = 10;

/// The routes of this page.
pub fn routes() -> Router<App> {
    Router::new().route("/", get(show))
}

fn show(request: &PageRequest) -> Result<Response, Failure> {
    let count = |in_stock| -> Result<u64, Failure> {
        let input = PartSearchInput {
            in_stock,
            limit: 1,
            ..all_parts()
        };
        Ok(request
            .run::<PartSearch>(input)?
            .output
            .total
            .unsigned_abs())
    };
    let header = page_header(&PageHeader {
        title: join(&[&TITLE]),
        badges: &[],
        list_count: None,
        actions: &[],
    });
    let mut blocks = vec![header, search()];
    match count(None)? {
        0 => blocks.push(empty_inventory(None)),
        parts => {
            let projects = request.run::<ProjectList>(ProjectListInput {
                status: ProjectStatusFilter::Active,
                query: None,
                limit: ROWS,
                offset: 0,
            })?;
            let movements = request.run::<StockLog>(StockLogInput {
                part_id: None,
                project: None,
                reason: None,
                limit: ROWS,
                offset: 0,
            })?;
            blocks.push(stats(&[
                Stat {
                    term: "Parts",
                    count: parts,
                    href: "/parts",
                },
                Stat {
                    term: "Out of stock",
                    count: count(Some(false))?,
                    href: "/parts?in_stock=false",
                },
                Stat {
                    term: "Active projects",
                    count: projects.output.total.unsigned_abs(),
                    href: "/projects",
                },
            ]));
            blocks.push(recent_movements(&movements.output.items));
            blocks.push(active_projects(&projects.output));
        }
    }
    let frame = Shell {
        title: TITLE,
        error: false,
        frame: Frame::Site(Some(NavEntry::Dashboard)),
    };
    Ok(html(StatusCode::OK, shell(&frame, &blocks)))
}

fn search() -> Html {
    let query = field(&Field {
        prefix: Prefix::Filter,
        name: "query",
        label: "Search",
        required: false,
        hint: None,
        stored: None,
        error: None,
        control: Control::Search { value: "" },
    });
    filter_form(&FilterForm {
        action: "/parts",
        hidden: &[],
        values: None,
        fields: &[query],
        disclosure: None,
        search: true,
        clear: None,
        htmx: false,
    })
}

fn recent_movements(movements: &[StockLogEntry]) -> Html {
    let rows: Vec<_> = movements
        .iter()
        .map(|entry| {
            let movement = &entry.movement;
            vec![
                link(
                    &format!("/parts/{}", movement.part_id),
                    recorded_text::line(&entry.part_name),
                ),
                join(&[&change(movement.quantity, &entry.stock_unit)]),
                join(&[&reason_label(movement.reason)]),
                date_time(movement.created_at),
                project_link(entry.project_slug.as_deref()),
                recorded_text::line(&movement.actor),
            ]
        })
        .collect();
    let content = if rows.is_empty() {
        empty_state(&[join(&[&"No stock movements yet."])])
    } else {
        let columns = [
            column("Part", ColumnKind::Text),
            column("Change", ColumnKind::Number),
            column("Reason", ColumnKind::Text),
            column("When", ColumnKind::Text),
            column("Project", ColumnKind::Text),
            column("By", ColumnKind::Text),
        ];
        table("Recent stock movements, newest first", &columns, &rows)
    };
    let all = link("/stock", join(&[&"All movements"]));
    panel("Recent stock movements", &[all], &[content])
}

fn active_projects(projects: &ProjectListOutput) -> Html {
    let rows: Vec<_> = projects
        .items
        .iter()
        .map(|project| {
            let name = recorded_text::line(&project.name);
            vec![
                link(&format!("/projects/{}", project.slug), name),
                date(project.updated_at),
            ]
        })
        .collect();
    let content = if rows.is_empty() {
        let add = link("/new-project", join(&[&"Add a project"]));
        empty_state(&[join(&[&"No active projects."]), join(&[&add, &"."])])
    } else {
        let columns = [
            column("Project", ColumnKind::Text),
            column("Updated", ColumnKind::Text),
        ];
        table("Active projects", &columns, &rows)
    };
    let all = link("/projects", join(&[&"All projects"]));
    panel("Active projects", &[all], &[content])
}

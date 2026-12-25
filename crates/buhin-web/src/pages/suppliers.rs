//! `/suppliers` (DESIGN section 4.8).

use axum::Router;
use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::ops::offers::{SupplierList, SupplierListInput, SupplierListOutput};
use maud::Html;

use super::parts::column;
use crate::app::App;
use crate::format::counted;
use crate::page::{Failure, PageRequest, Paging, get, href, html};
use crate::ui::empty_state::empty_state;
use crate::ui::link::{link, row_link};
use crate::ui::list::list;
use crate::ui::page_header::{PageHeader, page_header};
use crate::ui::sentence::sentence;
use crate::ui::shell::{Frame, NavEntry, Shell, shell};
use crate::ui::table::{ColumnKind, table};
use crate::ui::{join, recorded_text};

const PATH: &str = "/suppliers";
const TITLE: &str = "Suppliers";
const NOTE: &str = "A supplier is created when you add an offer to a part and cannot be edited.";

/// The routes of this page.
pub fn routes() -> Router<App> {
    Router::new().route(PATH, get(show))
}

fn show(request: &PageRequest) -> Result<Response, Failure> {
    let paging = Paging::of(request.query());
    let found = request
        .run::<SupplierList>(SupplierListInput {
            query: None,
            limit: Paging::ROWS,
            offset: paging.offset(),
        })?
        .output;
    let count = counted(found.total.unsigned_abs(), "supplier", "suppliers");
    let header = page_header(&PageHeader {
        title: join(&[&TITLE]),
        badges: &[],
        list_count: Some(&count),
        actions: &[],
    });
    let note = sentence(join(&[&NOTE]));
    let region = rows(&found, paging);
    let frame = Shell {
        title: TITLE,
        error: false,
        frame: Frame::Site(Some(NavEntry::Suppliers)),
    };
    Ok(html(
        StatusCode::OK,
        shell(&frame, &[header, note, list(&region)]),
    ))
}

fn rows(found: &SupplierListOutput, paging: Paging) -> Vec<Html> {
    if found.items.is_empty() {
        let empty = match found.total {
            0 => empty_state(&[
                join(&[&"No suppliers yet."]),
                join(&[&"A supplier appears when you add an offer to a part."]),
            ]),
            _ => empty_state(&[
                join(&[&"This page is after the last one."]),
                link(PATH, join(&[&"Show the first page"])),
            ]),
        };
        return vec![empty];
    }
    let columns = [
        column("Supplier", ColumnKind::Text),
        column("Actions", ColumnKind::Actions),
    ];
    let rows: Vec<_> = found
        .items
        .iter()
        .map(|supplier| {
            let to_parts = href("/parts", &[("supplier", &supplier.name)]);
            vec![
                recorded_text::line(&supplier.name),
                row_link(&to_parts, "Show parts", &supplier.name),
            ]
        })
        .collect();
    vec![
        table("Suppliers", &columns, &rows),
        paging.links(PATH, &[], found.total),
    ]
}

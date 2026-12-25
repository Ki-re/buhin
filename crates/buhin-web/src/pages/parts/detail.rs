//! `/parts/{id}` (DESIGN section 4.3), also as the answer to a write of this page that failed.

use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::model::{Dimensions, Offer, Part};
use buhin_core::ops::stock::{StockLog, StockLogEntry, StockLogInput};
use maud::Html;

use super::{ARCHIVED, Page, column, explain, href, load, parents, project_link, record, stock};
use crate::format::{change, dimension, money, offer_text, quantity, reason_label};
use crate::page::{self, Failure, PageRequest, Values, notice_alert};
use crate::problem::{Answer, FormPlace, Problem, answer};
use crate::ui::alert::{Alert, alert};
use crate::ui::attachment_list::attachment_list;
use crate::ui::badge::{Badge, badge};
use crate::ui::button::{Variant, download_button, link_button, link_button_small};
use crate::ui::code::{code, code_block};
use crate::ui::description_list::description_list;
use crate::ui::empty_state::empty_state;
use crate::ui::form::{ButtonForm, button_form};
use crate::ui::layout::split;
use crate::ui::link::{external_link, link, row_link};
use crate::ui::panel::panel;
use crate::ui::sentence::sentence;
use crate::ui::table::{ColumnKind, table};
use crate::ui::time::{date, date_time};
use crate::ui::{join, recorded_text};

/// The movements that the page shows.
const MOVEMENTS: u32 = 10;

/// A form of the page that failed: its values and what it shows.
type Again<'a> = Option<(&'a Values, &'a Problem)>;

/// What the page shows besides the part.
#[derive(Default)]
struct Shown<'a> {
    status: StatusCode,
    alert: Option<Html>,
    stock: Again<'a>,
    file: Again<'a>,
}

pub(super) fn show(request: &PageRequest) -> Result<Response, Failure> {
    let part = load(request)?;
    let archived = || {
        part.archived
            .then(|| alert(Alert::Info, join(&[&ARCHIVED]), &[]))
    };
    let shown = Shown {
        alert: notice_alert(request.query()).or_else(archived),
        ..Shown::default()
    };
    render(request, &part, shown)
}

/// The page of an archived part that refused a write.
pub(super) fn refused(
    request: &PageRequest,
    part: &Part,
    status: StatusCode,
    alert: Html,
) -> Result<Response, Failure> {
    let shown = Shown {
        status,
        alert: Some(alert),
        ..Shown::default()
    };
    render(request, part, shown)
}

pub(super) fn restore_again(
    request: &PageRequest,
    _: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    let part = load(request)?;
    let form = FormPlace {
        not_done: "the part was not restored",
        record: Some(record(&part)),
        ..FormPlace::default()
    };
    match answer(request, failure, &form) {
        Answer::Form(problem) => refused(request, &part, problem.status, problem.alert),
        Answer::Record { status, alert } => refused(request, &part, status, alert),
        Answer::Page(response) => Ok(response),
    }
}

pub(super) fn stock_again(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    let part = load(request)?;
    let gone = stock::Choices::load(request, &part, values)?.gone();
    let form = FormPlace {
        not_done: "the stock was not changed",
        controls: stock::CONTROLS,
        parts: &[(part.id, &part.name, &part.stock_unit)],
        gone: &gone,
        ..FormPlace::default()
    };
    match explain(request, &part, failure, form)? {
        Ok(problem) => {
            let shown = Shown {
                status: problem.status,
                alert: Some(problem.alert.clone()),
                stock: Some((values, &problem)),
                ..Shown::default()
            };
            render(request, &part, shown)
        }
        Err(answer) => Ok(answer),
    }
}

pub(super) fn file_again(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    let part = load(request)?;
    let form = FormPlace {
        not_done: "the file was not added",
        controls: super::files::CONTROLS,
        ..FormPlace::default()
    };
    match explain(request, &part, failure, form)? {
        Ok(problem) => {
            let shown = Shown {
                status: problem.status,
                alert: Some(problem.alert.clone()),
                file: Some((values, &problem)),
                ..Shown::default()
            };
            render(request, &part, shown)
        }
        Err(answer) => Ok(answer),
    }
}

fn render(request: &PageRequest, part: &Part, shown: Shown<'_>) -> Result<Response, Failure> {
    let movements = request.run::<StockLog>(StockLogInput {
        part_id: Some(part.id),
        project: None,
        reason: None,
        limit: MOVEMENTS,
        offset: 0,
    })?;
    let mut aside = Vec::new();
    if !part.archived {
        aside.push(stock::panel(request, part, shown.stock)?);
    }
    aside.push(files(request, part, shown.file));
    let content = vec![
        split(&facts(part), &aside),
        offers(part),
        stock_movements(part, &movements.output.items),
    ];
    let mut parents = parents(part);
    parents.pop();
    let badges = part.archived.then(|| badge(Badge::Archived));
    Ok(Page {
        status: shown.status,
        title: &part.name,
        heading: Some(recorded_text::line(&part.name)),
        parents,
        alert: shown.alert,
        badges: badges.as_slice(),
        actions: &header_actions(request, part, shown.status)?,
        content,
        ..Page::EMPTY
    }
    .answer())
}

fn header_actions(
    request: &PageRequest,
    part: &Part,
    status: StatusCode,
) -> Result<Vec<Html>, Failure> {
    let href = href(part);
    let package = download_button("Download .buhin file", &format!("{href}/package"));
    if !part.archived {
        let to = |text, end| link_button(text, &format!("{href}/{end}"), Variant::Secondary);
        return Ok(vec![
            to("Edit part", "edit"),
            package,
            to("Archive part", "archive"),
        ]);
    }
    let restore = format!("{href}/restore");
    // The form that failed keeps its key.
    let is_again = !status.is_success() && request.at().path == restore;
    let key = match is_again {
        true => request.submitted_key().to_owned(),
        false => request.new_key()?,
    };
    let restore = button_form(&ButtonForm {
        action: &restore,
        csrf: request.csrf(),
        idempotency_key: &key,
        text: "Restore part",
    });
    Ok(vec![package, restore])
}

/// The panels that say what the part is. One without content is left out.
fn facts(part: &Part) -> Vec<Html> {
    let mut panels = vec![stock_panel(part), specifications(part)];
    let dimensions = dimensions(&part.dimensions);
    if !dimensions.is_empty() {
        let list = description_list(&dimensions);
        panels.push(panel("Dimensions", &[], &[list]));
    }
    if !part.notes.is_empty() {
        let notes = recorded_text::block(&part.notes);
        panels.push(panel("Notes", &[], &[notes]));
    }
    if !part.extra.is_empty() {
        let json = code_block(&super::fields::extra_text(&part.extra));
        panels.push(panel("Extra data", &[], &[json]));
    }
    panels
}

fn stock_panel(part: &Part) -> Html {
    let on_hand = match part.on_hand {
        0 => badge(Badge::OutOfStock),
        on_hand => join(&[&quantity(on_hand, &part.stock_unit)]),
    };
    let place = part.location.as_deref().map_or_else(
        || join(&[]),
        |location| join(&[&" in ", &recorded_text::line(location)]),
    );
    let mut content = vec![sentence(join(&[&on_hand, &place]))];
    if !part.allocations.is_empty() {
        let allocations: Vec<_> = part
            .allocations
            .iter()
            .map(|allocation| {
                let project = project_link(Some(&allocation.slug));
                let quantity = quantity(allocation.quantity, &part.stock_unit);
                (join(&[&"Allocated to ", &project]), join(&[&quantity]))
            })
            .collect();
        content.push(description_list(&allocations));
    }
    let to_form = link_button_small(join(&[&"Change stock"]), "#change-stock-title");
    let actions = (!part.archived).then_some(to_form);
    panel("Stock", actions.as_slice(), &content)
}

fn specifications(part: &Part) -> Html {
    let mut items = vec![(join(&[&"Category"]), badge(Badge::Category(&part.category)))];
    let mut add = |term: &str, value: Option<Html>| {
        items.extend(value.map(|value| (join(&[&term]), value)));
    };
    let line = |text: &Option<String>| text.as_deref().map(recorded_text::line);
    add("Manufacturer", line(&part.manufacturer));
    add("MPN", part.mpn.as_deref().map(code));
    add("Package", line(&part.package));
    let tags = (!part.tags.is_empty()).then(|| recorded_text::line(&part.tags.join(", ")));
    add("Tags", tags);
    let description = Some(&part.description).filter(|text| !text.is_empty());
    add(
        "Description",
        description.map(|text| recorded_text::block(text)),
    );
    let params = part.params.iter();
    items.extend(params.map(|(key, value)| (code(key), recorded_text::line(&value.text))));
    panel("Specifications", &[], &[description_list(&items)])
}

fn dimensions(size: &Dimensions) -> Vec<(Html, Html)> {
    let measures = [
        ("Length", size.length_mm, "mm"),
        ("Width", size.width_mm, "mm"),
        ("Height", size.height_mm, "mm"),
        ("Diameter", size.diameter_mm, "mm"),
        ("Pin pitch", size.pin_pitch_mm, "mm"),
        ("Pin count", size.pin_count.map(f64::from), ""),
        ("Row spacing", size.row_spacing_mm, "mm"),
        ("Weight", size.weight_g, "g"),
    ];
    let mut items: Vec<_> = measures
        .into_iter()
        .filter_map(|(term, value, unit)| {
            let value = match unit {
                "" => value?.to_string(),
                unit => dimension(value?, unit),
            };
            Some((join(&[&term]), join(&[&value])))
        })
        .collect();
    if !size.mounting_holes.is_empty() {
        let holes: Vec<_> = size
            .mounting_holes
            .iter()
            .map(|hole| {
                let place = format!("{}, {}, ", hole.x_mm, hole.y_mm);
                place + &dimension(hole.diameter_mm, "mm")
            })
            .collect();
        let term = join(&[&"Mounting holes (x, y, diameter)"]);
        items.push((term, join(&[&holes.join("; ")])));
    }
    if !size.notes.is_empty() {
        items.push((join(&[&"Notes"]), recorded_text::block(&size.notes)));
    }
    items
}

fn files(request: &PageRequest, part: &Part, again: Again<'_>) -> Html {
    let list = if part.attachments.is_empty() {
        empty_state(&[join(&[&"No files yet."])])
    } else {
        attachment_list(&href(part), &part.attachments, !part.archived)
    };
    let form = (!part.archived).then(|| super::files::form(request, part, again));
    let content: Vec<_> = [list].into_iter().chain(form).collect();
    panel("Files", &[], &content)
}

fn offers(part: &Part) -> Html {
    let href = format!("{}/offers", href(part));
    let new = format!("{href}/new");
    let add = link_button_small(join(&[&"Add offer"]), &new);
    let actions = (!part.archived).then_some(add);
    if part.offers.is_empty() {
        let add = link(&new, join(&[&"Add an offer"]));
        let add = join(&[&add, &" to record a supplier and price."]);
        let mut sentences = vec![join(&[&"No offers yet."])];
        sentences.extend((!part.archived).then_some(add));
        return panel("Offers", actions.as_slice(), &[empty_state(&sentences)]);
    }
    let columns = [
        column("Supplier", ColumnKind::Text),
        column("From quantity", ColumnKind::Number),
        column("Pack price", ColumnKind::Number),
        column("Unit price (calculated)", ColumnKind::Number),
        column("SKU", ColumnKind::Text),
        column("Checked", ColumnKind::Text),
        column("Actions", ColumnKind::Actions),
    ];
    let rows: Vec<_> = part
        .offers
        .iter()
        .flat_map(|offer| offer_rows(part, offer, &format!("{href}/{}", offer.id)))
        .collect();
    let table = table("Offers, oldest first, retired offers last", &columns, &rows);
    panel("Offers", actions.as_slice(), &[table])
}

/// One row for each price, so that each stands alone.
fn offer_rows(part: &Part, offer: &Offer, href: &str) -> Vec<Vec<Html>> {
    let retired = match offer.retired {
        true => join(&[&" ", &badge(Badge::Retired)]),
        false => join(&[]),
    };
    let row = |prices: [Html; 3]| {
        let action = if part.archived { "View" } else { "Edit" };
        let sku = offer.sku.as_deref().map(code);
        let mut row = vec![join(&[&listing(offer), &retired])];
        row.extend(prices);
        row.extend([
            sku.unwrap_or_else(|| join(&[])),
            offer.checked_at.map_or_else(|| join(&[]), date),
            row_link(href, action, &offer_text(offer)),
        ]);
        row
    };
    if offer.prices.is_empty() {
        return vec![row([join(&[]), join(&[]), join(&[])])];
    }
    offer
        .prices
        .iter()
        .map(|price| {
            row([
                join(&[&quantity(price.min_qty, &part.stock_unit)]),
                join(&[&money(price.pack_price, &offer.currency)]),
                join(&[&money(price.unit_price, &offer.currency)]),
            ])
        })
        .collect()
}

/// The supplier, as a link to the listing when its URL is valid.
fn listing(offer: &Offer) -> Html {
    let supplier = recorded_text::line(&offer.supplier);
    match offer.url.as_deref() {
        None => supplier,
        Some(url) => external_link(url, supplier.clone())
            .unwrap_or_else(|| join(&[&supplier, &", ", &recorded_text::line(url)])),
    }
}

fn stock_movements(part: &Part, movements: &[StockLogEntry]) -> Html {
    let rows: Vec<_> = movements
        .iter()
        .map(|entry| {
            let movement = &entry.movement;
            vec![
                date_time(movement.created_at),
                join(&[&change(movement.quantity, &entry.stock_unit)]),
                join(&[&reason_label(movement.reason)]),
                join(&[&quantity(movement.balance_after, &entry.stock_unit)]),
                project_link(entry.project_slug.as_deref()),
                recorded_text::line(&movement.actor),
                recorded_text::line(&movement.note),
            ]
        })
        .collect();
    let content = if rows.is_empty() {
        empty_state(&[join(&[&"No stock movements yet."])])
    } else {
        let columns = [
            column("When", ColumnKind::Text),
            column("Change", ColumnKind::Number),
            column("Reason", ColumnKind::Text),
            column("On hand after", ColumnKind::Number),
            column("Project", ColumnKind::Text),
            column("By", ColumnKind::Text),
            column("Note", ColumnKind::Text),
        ];
        table("Stock movements, newest first", &columns, &rows)
    };
    let all = page::href("/stock", &[("part", &part.id.to_string())]);
    let all = link(&all, join(&[&"All movements of this part"]));
    panel("Stock movements", &[all], &[content])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ui::testing::text;

    #[test]
    fn a_listing_url_that_is_not_valid_is_text() {
        for (url, expected) in [
            ("https://example.com/1", "Example Parts on example.com"),
            ("javascript:alert(1)", "Example Parts, javascript:alert(1)"),
        ] {
            let offer = json!({
                "id": "0193f1c1-0000-7000-8000-000000000001", "supplier": "Example Parts",
                "url": url, "currency": "USD", "pack_qty": 1, "moq": 1, "prices": [],
                "notes": "", "retired": false,
            });
            let listing = listing(&serde_json::from_value(offer).unwrap());
            assert_eq!(text(&sentence(listing), "p"), expected);
        }
    }
}

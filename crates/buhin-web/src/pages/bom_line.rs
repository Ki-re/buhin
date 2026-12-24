//! A line of a BOM: the form that changes it, and its removal (DESIGN section 4.7).

use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::Error;
use buhin_core::bom::CostedLine;
use buhin_core::model::{Offer, Project};
use buhin_core::money::Money;
use buhin_core::ops::bom::{BomLineInput, BomRemoveLines, BomRemoveLinesInput};
use maud::Html;

use super::bom::{Figures, part_link, selected_offer};
use super::line_form::{
    Entered, NOT_SAVED, NOTES, OFFER, Options, QUANTITY, REFS, line, part, save, with_gone_choice,
};
use super::projects::{
    ARCHIVED, Page, address, again, column, crumbs, is_archived, keep, load, of_active,
    plain_header, site_page,
};
use crate::format::{money, offer_text, parse_quantity, quantity};
use crate::page::{Failure, Notice, PageRequest, Values, redirect};
use crate::problem::{FormPlace, GONE, Problem};
use crate::ui::alert::{Alert, alert};
use crate::ui::button::{Variant, actions, link_button};
use crate::ui::code::code;
use crate::ui::confirmation::{Confirmation, confirmation};
use crate::ui::description_list::description_list;
use crate::ui::link::external_link;
use crate::ui::panel::panel;
use crate::ui::table::{ColumnKind, table};
use crate::ui::{join, recorded_text};

const EDIT: &str = "Edit BOM line";

pub(super) fn edit_page(request: &PageRequest) -> Page {
    let project = load(request)?.project;
    let line = line(request)?;
    let offers = part(request, line.part_id)?.offers;
    if is_archived(&project) {
        return Ok(archived_line(&project, &line, &offers));
    }
    let pinned = line.pinned_offer_id.map(|id| id.to_string());
    let stored = [
        (QUANTITY, line.quantity.to_string()),
        (REFS, line.refs.clone()),
        (OFFER, pinned.unwrap_or_default()),
        (NOTES, line.notes.clone()),
    ];
    let stored = stored.map(|(place, value)| (place.name.to_owned(), value));
    let entered = Entered {
        values: &Vec::from(stored).into(),
        problem: None,
    };
    edit_form(request, &project, &line, &offers, &entered)
}

pub(super) fn edit(request: &PageRequest, values: &Values) -> Page {
    // A line that somebody removed meanwhile is not added again.
    let line = line(request)?;
    let mut errors = Vec::new();
    let text = values.get(QUANTITY.name);
    let quantity = parse_quantity(QUANTITY.name, text, &line.stock_unit);
    let quantity = keep(quantity, &mut errors);
    let offer = values.optional(OFFER.name).map(str::parse).transpose();
    let offer = offer.map_err(|_| Error::invalid_input(OFFER.name, GONE));
    let (Some(quantity), Some(offer_id)) = (quantity, keep(offer, &mut errors)) else {
        return Err(Failure::Invalid(errors));
    };
    save(
        request,
        BomLineInput {
            part_id: line.part_id,
            quantity,
            refs: values.get(REFS.name).to_owned(),
            offer_id,
            notes: values.get(NOTES.name).to_owned(),
        },
    )
}

pub(super) fn edit_again(request: &PageRequest, values: &Values, failure: &Failure) -> Page {
    let project = load(request)?.project;
    let line = line(request)?;
    let offers = part(request, line.part_id)?.offers;
    let options = offer_options(&line, &offers);
    let is_gone = values
        .optional(OFFER.name)
        .is_some_and(|sent| options.recorded.iter().all(|(id, _)| id != sent));
    let gone = is_gone.then(|| with_gone_choice(failure, OFFER.name));
    let form = FormPlace {
        not_done: NOT_SAVED,
        controls: &[QUANTITY, REFS, OFFER, NOTES],
        ..FormPlace::default()
    };
    let failure = gone.as_ref().unwrap_or(failure);
    again(request, Some(&project), failure, form, |problem| {
        let problem = Some(problem);
        let entered = Entered { values, problem };
        edit_form(request, &project, &line, &offers, &entered)
    })
}

/// The offer that a line is pinned to, exactly as it is stored.
fn pinned<'a>(line: &CostedLine, offers: &'a [Offer]) -> Option<&'a Offer> {
    let pinned = line.pinned_offer_id?;
    offers.iter().find(|offer| offer.id == pinned)
}

/// The offers to pin the line to: those in use, and a retired one that it is pinned to.
fn offer_options(line: &CostedLine, offers: &[Offer]) -> Options {
    let in_use = offers.iter().filter(|offer| !offer.retired);
    let retired = pinned(line, offers).filter(|offer| offer.retired);
    let recorded = in_use
        .chain(retired)
        .map(|offer| (offer.id.to_string(), offer_text(offer)))
        .collect();
    let first = "Cheapest";
    Options { first, recorded }
}

fn edit_form(
    request: &PageRequest,
    project: &Project,
    line: &CostedLine,
    offers: &[Offer],
    entered: &Entered<'_>,
) -> Page {
    let action = format!("{}/bom/{}", address(project), line.part_id);
    let is_retired = pinned(line, offers).is_some_and(|offer| offer.retired);
    let hint = is_retired.then_some(
        "The pinned offer is retired, so costs use the cheapest one. Saving keeps the pin unless \
         you choose something else.",
    );
    let fields = [
        entered.number(QUANTITY),
        entered.text(REFS),
        entered.select(OFFER, hint, &offer_options(line, offers)),
        entered.text(NOTES),
    ];
    let values = Some(description_list(&figures(line)));
    let remove = format!("{action}/remove");
    let blocks = vec![
        Some(crumbs(Some(project), &[], join(&[&EDIT]))),
        entered.problem.map(|problem| problem.alert.clone()),
        Some(plain_header(join(&[&EDIT]))),
        Some(entered.form(request, project, &action, values, &fields)?),
        alternatives(line),
        Some(actions(&[link_button(REMOVE, &remove, Variant::Secondary)])),
    ];
    let status = entered
        .problem
        .map_or(StatusCode::OK, |problem| problem.status);
    Ok(site_page(status, EDIT, blocks))
}

/// The part and the values of the row that are no fields.
fn figures(line: &CostedLine) -> Vec<(Html, Html)> {
    let figures = Figures::of(line);
    // Where to look for the price that is missing.
    let supplier = if line.unpriced {
        selected_offer(line)
    } else {
        join(&[])
    };
    let items = [
        ("Part", part_link(line)),
        ("On hand", figures.on_hand),
        ("Short", figures.short),
        ("Allocated", figures.allocated),
        ("Supplier", supplier),
        ("Unit price", figures.unit_price),
        ("Line cost", figures.line_cost),
        ("Buy", figures.buy),
        ("Buy cost", figures.buy_cost),
    ];
    described(items)
}

/// The items of a description list without those that have no value.
fn described<const N: usize>(items: [(&str, Html); N]) -> Vec<(Html, Html)> {
    items
        .into_iter()
        .map(|(term, value)| (join(&[&term]), value))
        .filter(|(_, value)| !value.clone().into_string().is_empty())
        .collect()
}

fn alternatives(line: &CostedLine) -> Option<Html> {
    if line.alternatives.is_empty() {
        return None;
    }
    let columns = [
        column("Supplier", ColumnKind::Text),
        column("SKU", ColumnKind::Text),
        column("Unit price (calculated)", ColumnKind::Number),
        column("Line cost (calculated)", ColumnKind::Number),
        column("Buy", ColumnKind::Number),
        column("Buy cost (calculated)", ColumnKind::Number),
    ];
    let rows: Vec<_> = line
        .alternatives
        .iter()
        .map(|quote| {
            let supplier = recorded_text::line(&quote.supplier);
            let listing = quote.url.as_deref();
            let listing = listing.and_then(|url| external_link(url, supplier.clone()));
            let amount = |amount: Option<Money>| match amount {
                Some(amount) => join(&[&money(amount, &quote.currency)]),
                None => join(&[]),
            };
            let mut cells = vec![
                listing.unwrap_or(supplier),
                quote.sku.as_deref().map_or_else(|| join(&[]), code),
                amount(quote.unit_price),
                amount(quote.line_cost),
            ];
            if quote.buy_qty > 0 {
                cells.push(join(&[&quantity(quote.buy_qty, &line.stock_unit)]));
                cells.push(amount(quote.buy_cost));
            }
            cells
        })
        .collect();
    let title = "Alternative offers";
    Some(panel(title, &[], &[table(title, &columns, &rows)]))
}

/// The page of a line that cannot be changed: its values without a form.
fn archived_line(project: &Project, line: &CostedLine, offers: &[Offer]) -> Response {
    let title = "BOM line";
    let block = |text: &str| match text {
        "" => join(&[]),
        text => recorded_text::block(text),
    };
    let offer = match pinned(line, offers) {
        Some(offer) => recorded_text::line(&offer_text(offer)),
        None => join(&[&"Cheapest"]),
    };
    let needed = quantity(line.quantity, &line.stock_unit);
    let mut items = figures(line);
    items.extend(described([
        (QUANTITY.label, join(&[&needed])),
        (REFS.label, block(&line.refs)),
        (OFFER.label, offer),
        (NOTES.label, block(&line.notes)),
    ]));
    let blocks = vec![
        Some(crumbs(Some(project), &[], join(&[&title]))),
        Some(alert(Alert::Info, join(&[&ARCHIVED]), &[])),
        Some(plain_header(join(&[&title]))),
        Some(description_list(&items)),
    ];
    site_page(StatusCode::OK, title, blocks)
}

// Removing a line.

const REMOVE: &str = "Remove line";

pub(super) fn remove_page(request: &PageRequest) -> Page {
    of_active(request, |found| {
        let key = request.new_key()?;
        let line = line(request)?;
        Ok(removal(request, &found.project, &line, &key, None))
    })
}

pub(super) fn remove(request: &PageRequest, _: &Values) -> Page {
    let input = BomRemoveLinesInput {
        project: request.param("slug").to_owned(),
        part_ids: vec![request.id("part_id", "bom_line")?],
    };
    let left = request.run::<BomRemoveLines>(input)?.output;
    Ok(redirect(
        format!("/projects/{}", left.slug),
        Notice::Removed,
    )?)
}

pub(super) fn remove_again(request: &PageRequest, _: &Values, failure: &Failure) -> Page {
    let project = load(request)?.project;
    let form = FormPlace {
        not_done: "the line was not removed",
        ..FormPlace::default()
    };
    again(request, Some(&project), failure, form, |problem| {
        let key = request.submitted_key();
        let line = line(request)?;
        Ok(removal(request, &project, &line, key, Some(problem)))
    })
}

fn removal(
    request: &PageRequest,
    project: &Project,
    line: &CostedLine,
    key: &str,
    problem: Option<&Problem>,
) -> Response {
    let cancel = format!("{}/bom/{}", address(project), line.part_id);
    let content = confirmation(&Confirmation {
        sentence: join(&[
            &"The line is deleted with its references and notes, which cannot be undone. Stock \
              already taken stays with the project.",
        ]),
        action: &format!("{cancel}/remove"),
        csrf: request.csrf(),
        idempotency_key: key,
        text: REMOVE,
        cancel: &cancel,
    });
    let edit = [(cancel.as_str(), join(&[&EDIT]))];
    let name = recorded_text::line(&line.name);
    let blocks = vec![
        Some(crumbs(Some(project), &edit, join(&[&REMOVE]))),
        problem.map(|problem| problem.alert.clone()),
        Some(plain_header(join(&[
            &"Remove “",
            &name,
            &"” from the BOM?",
        ]))),
        Some(content),
    ];
    let status = problem.map_or(StatusCode::OK, |problem| problem.status);
    let title = format!("Remove “{}” from the BOM?", line.name);
    site_page(status, &title, blocks)
}

//! The offer form and the page that removes an offer (DESIGN sections 4.4 and 5.4).

use axum::Router;
use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::model::{Offer, Part};
use buhin_core::ops::offers::{
    OfferRemove, OfferRemoveInput, OfferSet, OfferSetInput, PriceInput, RemoveOutcome,
    SupplierList, SupplierListInput,
};
use buhin_core::{Error, validate};
use maud::Html;

use super::parts::{
    ARCHIVED, Fields, Page, Question, confirm, explain, href, load, parents, refusal,
};
use crate::app::App;
use crate::format::{
    entries, money, parse_date, parse_money, parse_quantity, quantity, supplier_text,
};
use crate::page::{Failure, Notice, PageRequest, Values, get, post, redirect};
use crate::problem::{ControlPlace, FormPlace, LineNumbers, Problem};
use crate::ui::alert::{Alert, alert};
use crate::ui::button::{Variant, actions, button, link_button};
use crate::ui::code::code;
use crate::ui::controls::Control;
use crate::ui::description_list::description_list;
use crate::ui::form::{Form, Prefix, Submit, form};
use crate::ui::link::external_link;
use crate::ui::sentence::sentence;
use crate::ui::time::date;
use crate::ui::{join, recorded_text};

const EDIT: &str = "Edit offer";

const fn place(name: &'static str, label: &'static str) -> ControlPlace<'static> {
    ControlPlace::new(Prefix::Offer, name, label)
}

const CONTROLS: &[ControlPlace<'_>] = &[
    place("supplier", "Supplier"),
    place("sku", "SKU"),
    place("url", "Listing URL"),
    place("currency", "Currency"),
    place("pack_qty", "Pack quantity"),
    place("moq", "Minimum order"),
    place("prices", "Price breaks"),
    place("notes", "Notes"),
    place("checked_at", "Last checked"),
];

/// The routes of these pages.
pub fn routes() -> Router<App> {
    Router::new()
        .route("/parts/{id}/offers", post(submit, add_again))
        .route("/parts/{id}/offers/new", get(show_new))
        .route(
            "/parts/{id}/offers/{offer_id}",
            get(show_edit).merge(post(submit, edit_again)),
        )
        .route(
            "/parts/{id}/offers/{offer_id}/remove",
            get(show_remove).merge(post(remove, remove_again)),
        )
}

/// The part and the offer in the address.
fn load_offer(request: &PageRequest) -> Result<(Part, Offer), Failure> {
    const KIND: &str = "offer";
    let part = load(request)?;
    let id = request.id("offer_id", KIND)?;
    let offer = part.offers.iter().find(|offer| offer.id == id).cloned();
    let offer = offer.ok_or_else(|| Error::not_found(KIND, id))?;
    Ok((part, offer))
}

/// What the form shows for a stored offer.
fn shown(offer: &Offer) -> Values {
    let prices = offer.prices.iter();
    let prices = prices.map(|price| format!("{}: {}", price.min_qty, price.pack_price));
    let prices: Vec<_> = prices.collect();
    let text = |text: &Option<String>| text.clone().unwrap_or_default();
    let values = [
        ("supplier", offer.supplier.clone()),
        ("sku", text(&offer.sku)),
        ("url", text(&offer.url)),
        ("currency", offer.currency.to_string()),
        ("pack_qty", offer.pack_qty.to_string()),
        ("moq", offer.moq.to_string()),
        ("prices", prices.join("\n")),
        ("notes", offer.notes.clone()),
        ("checked_at", checked_on(offer)),
    ];
    values
        .map(|(name, value)| (name.to_owned(), value))
        .to_vec()
        .into()
}

fn checked_on(offer: &Offer) -> String {
    let at = offer.checked_at.map(|at| at.to_string());
    let day = at.as_deref().and_then(|at| at.get(..10));
    day.unwrap_or_default().to_owned()
}

fn show_new(request: &PageRequest) -> Result<Response, Failure> {
    let part = load(request)?;
    match refusal(request, &part)? {
        Some(answer) => Ok(answer),
        None => render(request, &part, None, &Values::default(), None),
    }
}

fn show_edit(request: &PageRequest) -> Result<Response, Failure> {
    let (part, offer) = load_offer(request)?;
    match part.archived {
        true => Ok(view(&part, &offer)),
        false => render(request, &part, Some(&offer), &shown(&offer), None),
    }
}

/// The link to the listing, or its URL as text when that is not valid.
fn listing(offer: &Offer) -> Option<Html> {
    let url = offer.url.as_deref()?;
    let link = external_link(url, recorded_text::line(&offer.supplier));
    Some(link.unwrap_or_else(|| recorded_text::line(url)))
}

/// The offer of an archived part.
fn view(part: &Part, offer: &Offer) -> Response {
    let in_units = |number| quantity(number, &part.stock_unit);
    let block = |text: &str| (!text.is_empty()).then(|| recorded_text::block(text));
    let prices = offer.prices.iter().map(|price| {
        let pack_price = money(price.pack_price, &offer.currency);
        format!("{}: {pack_price}", in_units(price.min_qty))
    });
    let prices: Vec<_> = prices.collect();
    // In the order of the controls.
    let values = [
        Some(recorded_text::line(&offer.supplier)),
        offer.sku.as_deref().map(code),
        listing(offer),
        Some(join(&[&offer.currency.as_str()])),
        Some(join(&[&in_units(offer.pack_qty)])),
        Some(join(&[&in_units(offer.moq)])),
        block(&prices.join("\n")),
        block(&offer.notes),
        offer.checked_at.map(date),
    ];
    let items = CONTROLS.iter().zip(values);
    let items = items.filter_map(|(control, value)| Some((join(&[&control.label]), value?)));
    let items: Vec<_> = items.collect();
    Page {
        title: "Offer",
        parents: parents(part),
        alert: Some(alert(Alert::Info, join(&[&ARCHIVED]), &[])),
        content: vec![description_list(&items)],
        ..Page::EMPTY
    }
    .answer()
}

fn add_again(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    again(request, &load(request)?, None, values, failure)
}

fn edit_again(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    let (part, offer) = load_offer(request)?;
    again(request, &part, Some(&offer), values, failure)
}

fn again(
    request: &PageRequest,
    part: &Part,
    offer: Option<&Offer>,
    values: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    let lines: LineNumbers = entries(values.get("prices"))
        .enumerate()
        .map(|(index, (line, _))| (index.to_string(), line))
        .collect();
    let place = FormPlace {
        not_done: "the offer was not saved",
        controls: CONTROLS,
        lines: &[("prices", &lines)],
        ..FormPlace::default()
    };
    match explain(request, part, failure, place)? {
        Ok(problem) => render(request, part, offer, values, Some(&problem)),
        Err(answer) => Ok(answer),
    }
}

/// The page with the form: for a new offer, or for `offer`.
fn render(
    request: &PageRequest,
    part: &Part,
    offer: Option<&Offer>,
    values: &Values,
    problem: Option<&Problem>,
) -> Result<Response, Failure> {
    let fields = Fields {
        controls: CONTROLS,
        values,
        problem,
        stored: None,
    };
    let suppliers = request.run::<SupplierList>(SupplierListInput {
        query: None,
        limit: validate::MAX_LIMIT,
        offset: 0,
    })?;
    let suppliers = suppliers.output.items;
    let suppliers: Vec<_> = suppliers.iter().map(|known| known.name.as_str()).collect();
    let supplier = Control::Text {
        value: fields.value("supplier"),
        suggestions: &suppliers,
    };
    let url = Control::Url {
        value: fields.value("url"),
    };
    let date = Control::Text {
        value: fields.value("checked_at"),
        suggestions: &[],
    };
    let hint = |text: &str| Some(join(&[&text]));
    let key = match problem {
        Some(_) => request.submitted_key().to_owned(),
        None => request.new_key()?,
    };
    let cancel = href(part);
    let list = format!("{cancel}/offers");
    let action = offer.map(|offer| format!("{list}/{}", offer.id));
    let form = form(&Form {
        prefix: Prefix::Offer,
        action: action.as_ref().unwrap_or(&list),
        submit: Submit::Post {
            csrf: request.csrf(),
            idempotency_key: Some(&key),
        },
        hidden: &[],
        values: None,
        fields: &[
            fields.field("supplier", true, None, supplier),
            fields.text("sku", false),
            fields.field("url", false, None, url),
            fields.text("currency", true),
            fields.number("pack_qty", true),
            fields.number("moq", true),
            fields.lines(
                "prices",
                "One per line: smallest quantity and price of a pack, for example “100: 0.21”.",
            ),
            fields.textarea("notes"),
            fields.field("checked_at", false, hint("For example 2026-12-24."), date),
        ],
        actions: &[
            button("Save offer", Variant::Primary),
            link_button("Cancel", &cancel, Variant::Secondary),
        ],
    });
    let about = match offer {
        None => Some(
            "A part has one offer per supplier and SKU, or per supplier and listing URL when \
             there is no SKU. If this offer already exists, saving replaces it.",
        ),
        Some(offer) => offer
            .retired
            .then_some("This offer is retired. Saving makes it active again."),
    };
    let about = about.map(|text| sentence(join(&[&text])));
    let remove = action.map(|action| {
        let remove = format!("{action}/remove");
        actions(&[link_button("Remove offer", &remove, Variant::Secondary)])
    });
    Ok(Page {
        status: problem.map_or(StatusCode::OK, |problem| problem.status),
        title: if offer.is_some() { EDIT } else { "Add offer" },
        parents: parents(part),
        alert: problem.map(|problem| problem.alert.clone()),
        content: about.into_iter().chain([form]).chain(remove).collect(),
        ..Page::EMPTY
    }
    .answer())
}

/// Saves a new offer, or the one in the address.
fn submit(request: &PageRequest, values: &Values) -> Result<Response, Failure> {
    let part = load(request)?;
    let offer_id = match request.param("offer_id") {
        "" => None,
        _ => Some(request.id("offer_id", "offer")?),
    };
    let mut offers = part.offers.iter();
    let offer = offers.find(|offer| Some(offer.id) == offer_id);
    let input = read(&part, offer, values).map_err(Failure::Invalid)?;
    request.run::<OfferSet>(OfferSetInput { offer_id, ..input })?;
    Ok(redirect(href(&part), Notice::Saved)?)
}

fn read(part: &Part, offer: Option<&Offer>, values: &Values) -> Result<OfferSetInput, Vec<Error>> {
    let mut errors = Vec::new();
    let mut keep = |error: Error| errors.push(error);
    let text = |name| values.optional(name).map(str::to_owned);

    let supplier = text("supplier");
    if supplier.is_none() {
        keep(Error::invalid_input("supplier", "enter a supplier."));
    }
    let code = values.get("currency").trim();
    let currency = match code {
        "" => Err("enter a currency code, for example USD.".to_owned()),
        code => code
            .parse()
            .map_err(|error: Error| error.message().to_owned()),
    };
    let currency = currency.map_err(|text| keep(Error::invalid_input("currency", text)));
    let quantity = |name| {
        let text = values.optional(name);
        text.map_or(Ok(1), |text| parse_quantity(name, text, &part.stock_unit))
    };
    let pack_qty = quantity("pack_qty").map_err(&mut keep);
    let moq = quantity("moq").map_err(&mut keep);
    let mut prices = Vec::new();
    for (line, entry) in entries(values.get("prices")) {
        match price(entry, &part.stock_unit) {
            Ok(price) => prices.push(price),
            Err(text) => {
                let text = format!("line {line}: {text}");
                keep(Error::invalid_input("prices", text));
            }
        }
    }
    // The form has the day only. Without another one the stored time stays.
    let stored = offer.filter(|offer| checked_on(offer) == values.get("checked_at").trim());
    let checked_at = match (stored, values.optional("checked_at")) {
        (Some(offer), _) => offer.checked_at,
        (None, Some(text)) => parse_date("checked_at", text).map_err(&mut keep).ok(),
        (None, None) => None,
    };
    match (currency, pack_qty, moq) {
        (Ok(currency), Ok(pack_qty), Ok(moq)) if errors.is_empty() => Ok(OfferSetInput {
            part_id: part.id,
            offer_id: None,
            supplier,
            sku: text("sku"),
            url: text("url"),
            currency,
            pack_qty,
            moq,
            prices,
            notes: text("notes").unwrap_or_default(),
            checked_at,
        }),
        _ => Err(errors),
    }
}

/// Reads one price break, or says what is wrong with its line.
fn price(entry: &str, unit: &str) -> Result<PriceInput, String> {
    let (min_qty, pack_price) = entry.split_once(':').ok_or(
        "write the smallest quantity, a colon and the price of a pack, for example “100: 0.21”.",
    )?;
    let text = |error: Error| error.message().to_owned();
    Ok(PriceInput {
        min_qty: parse_quantity("prices", min_qty, unit).map_err(text)?,
        pack_price: Some(parse_money("prices", pack_price).map_err(text)?),
        unit_price: None,
    })
}

fn remove_page(request: &PageRequest, failure: Option<&Failure>) -> Result<Response, Failure> {
    let (part, offer) = load_offer(request)?;
    let mut parents = parents(&part);
    parents.push((
        format!("{}/offers/{}", href(&part), offer.id),
        join(&[&EDIT]),
    ));
    let question = Question {
        before: "Remove the offer ",
        name: &supplier_text(&offer.supplier, offer.sku.as_deref(), offer.url.as_deref()),
        after: "?",
        sentence: "The offer and its prices are deleted, which cannot be undone. If a stock \
                   movement or a BOM line refers to the offer, it is kept as retired instead.",
        button: "Remove offer",
        not_done: "the offer was not removed",
        parents,
    };
    confirm(request, &part, question, failure)
}

fn show_remove(request: &PageRequest) -> Result<Response, Failure> {
    remove_page(request, None)
}

fn remove_again(request: &PageRequest, _: &Values, failure: &Failure) -> Result<Response, Failure> {
    remove_page(request, Some(failure))
}

fn remove(request: &PageRequest, _: &Values) -> Result<Response, Failure> {
    let part_id = request.id("id", "part")?;
    let removed = request.run::<OfferRemove>(OfferRemoveInput {
        offer_id: request.id("offer_id", "offer")?,
        part_id: Some(part_id),
    })?;
    let notice = match removed.output.outcome {
        RemoveOutcome::Removed => Notice::Removed,
        RemoveOutcome::Retired => Notice::Retired,
    };
    Ok(redirect(format!("/parts/{part_id}"), notice)?)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ui::testing::{elements, text};

    #[test]
    fn a_listing_url_that_is_not_valid_is_text() {
        for (url, expected, links) in [
            ("https://example.com/1", "Example Parts on example.com", 1),
            ("javascript:alert(1)", "javascript:alert(1)", 0),
        ] {
            let offer = json!({
                "id": "0193f1c1-0000-7000-8000-000000000001", "supplier": "Example Parts",
                "url": url, "currency": "USD", "pack_qty": 1, "moq": 1, "prices": [],
                "notes": "", "retired": false,
            });
            let listing = listing(&serde_json::from_value(offer).unwrap()).unwrap();
            let shown = sentence(listing);
            assert_eq!(text(&shown, "p"), expected);
            assert_eq!(elements(&shown, "a"), links);
        }
    }
}

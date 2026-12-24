//! `/parts` (DESIGN section 4.2).

use axum::response::Response;
use buhin_core::catalog::{CatalogDescription, UnitKind};
use buhin_core::model::PartSummary;
use buhin_core::ops::catalog::{CatalogDescribe, CatalogDescribeInput};
use buhin_core::ops::offers::{SupplierList, SupplierListInput, SupplierListOutput};
use buhin_core::ops::parts::{PartSearch, PartSearchInput, PartSearchOutput};
use buhin_core::params::ParamFilter;
use buhin_core::{Error, validate};
use maud::Html;

use super::{Fields, Page, all_parts, column, empty_inventory, first_choice, plain};
use crate::format::{amounts, counted, parse_param, quantity};
use crate::page::{self, Failure, PageRequest, Values};
use crate::problem::{Answer, ControlPlace, FormPlace, Problem, answer};
use crate::ui::badge::{Badge, badge};
use crate::ui::button::{Variant, link_button};
use crate::ui::code::code;
use crate::ui::controls::{Checkbox, Choice, Control, checkbox};
use crate::ui::disclosure::disclosure;
use crate::ui::empty_state::empty_state;
use crate::ui::filter_form::{FilterForm, filter_form};
use crate::ui::form::Prefix;
use crate::ui::link::link;
use crate::ui::list::list;
use crate::ui::pagination::{Pagination, pagination};
use crate::ui::table::{Column, ColumnKind, table};
use crate::ui::{join, recorded_text};

/// The rows of one page.
pub(super) const PAGE: u32 = 50;

const PATH: &str = "/parts";

/// The name of a control, its label and the path of its value.
const fn place(
    name: &'static str,
    label: &'static str,
    path: &'static str,
) -> ControlPlace<'static> {
    ControlPlace {
        path: Some(path),
        ..ControlPlace::new(Prefix::Filter, name, label)
    }
}

/// The controls. Their names are the query parameters of section 4.13.
const CONTROLS: &[ControlPlace<'_>] = &[
    place("query", "Search", "query"),
    place("category", "Category", "category"),
    place("in_stock", "Stock", "in_stock"),
    place("supplier", "Supplier", "supplier"),
    place("tag", "Tag", "tags"),
    place("param", "Parameter", "params"),
    place("min", "From", "min"),
    place("max", "To", "max"),
    place("archived", "Include archived parts", "include_archived"),
];

/// The controls inside "More filters".
const MORE: [&str; 6] = ["supplier", "tag", "param", "min", "max", "archived"];

pub(super) fn show(request: &PageRequest) -> Result<Response, Failure> {
    let values = request.query();
    let catalog = request.run::<CatalogDescribe>(CatalogDescribeInput {})?;
    let catalog = &catalog.output;
    let suppliers = request.run::<SupplierList>(SupplierListInput {
        query: None,
        limit: validate::MAX_LIMIT,
        offset: 0,
    })?;
    let suppliers = &suppliers.output;
    let page: u64 = match values.get("page").parse() {
        Ok(0) | Err(_) => 1,
        Ok(page) => page,
    };
    let found = filter(values, catalog)
        .map_err(Failure::Invalid)
        .and_then(|input| {
            let offset = (page - 1).saturating_mul(PAGE.into());
            let offset = u32::try_from(offset).unwrap_or(u32::MAX);
            let input = PartSearchInput { offset, ..input };
            Ok(request.run::<PartSearch>(input)?.output)
        });
    let form = |problem: Option<&Problem>| {
        let fields = Fields {
            controls: CONTROLS,
            values,
            problem,
            stored: None,
        };
        filters(&fields, catalog, suppliers)
    };
    let add = link_button("Add part", "/parts/new", Variant::Primary);
    let shown = Page {
        title: "Parts",
        actions: &[add],
        ..Page::EMPTY
    };
    match found {
        Ok(found) => Ok(Page {
            list_count: Some(&counted(found.total.unsigned_abs(), "part", "parts")),
            content: vec![list(
                &[&[form(None)], &rows(values, page, &found)[..]].concat(),
            )],
            ..shown
        }
        .answer()),
        Err(failure) => {
            let place = FormPlace {
                not_done: "the list cannot be shown with this filter",
                controls: CONTROLS,
                ..FormPlace::default()
            };
            match answer(request, &failure, &place) {
                Answer::Form(problem) => Ok(Page {
                    status: problem.status,
                    content: vec![list(&[form(Some(&problem))])],
                    alert: Some(problem.alert),
                    ..shown
                }
                .answer()),
                Answer::Page(response) => Ok(response),
                Answer::Record { .. } => Err(failure),
            }
        }
    }
}

/// The filter of the address, or everything that is wrong with it.
fn filter(values: &Values, catalog: &CatalogDescription) -> Result<PartSearchInput, Vec<Error>> {
    let mut errors = Vec::new();
    let mut refuse = |field: &str, text: &str| errors.push(Error::invalid_input(field, text));

    let category = values.optional("category");
    if category.is_some_and(|id| catalog.categories.iter().all(|known| known.id != id)) {
        refuse("category", super::NOT_AN_OPTION);
    }
    let in_stock = match values.get("in_stock") {
        "" => None,
        "true" => Some(true),
        "false" => Some(false),
        _ => {
            refuse("in_stock", super::NOT_AN_OPTION);
            None
        }
    };
    let include_archived = match values.get("archived") {
        "" => false,
        "true" => true,
        _ => {
            refuse("include_archived", super::NOT_A_TICK);
            false
        }
    };

    let mut input = PartSearchInput {
        query: values.optional("query").map(str::to_owned),
        category: category.map(str::to_owned),
        in_stock,
        supplier: values.optional("supplier").map(str::to_owned),
        tags: values
            .optional("tag")
            .map(str::to_owned)
            .into_iter()
            .collect(),
        include_archived,
        ..all_parts()
    };
    let (min, max) = (values.optional("min"), values.optional("max"));
    match values.optional("param") {
        None if min.is_some() || max.is_some() => refuse("params", "choose what the range is of."),
        None => {}
        Some(key) if ranges(catalog).all(|known| known != key) => {
            refuse("params", super::NOT_AN_OPTION);
        }
        Some(_) if min.is_none() && max.is_none() => {
            refuse("params", "enter a value in “From”, in “To” or in both.");
        }
        Some(key) => {
            let mut bound = |field: &str, text: Option<&str>| {
                let param = parse_param(field, key, text?);
                param.map_err(|error| errors.push(error)).ok()?.value.num
            };
            if let (Some(low), Some(high)) = (bound("min", min), bound("max", max))
                && low > high
            {
                let text = "“From” is above “To”. Swap the two values.";
                errors.push(Error::invalid_input("params", text));
            }
            let range = ParamFilter {
                eq: None,
                min: min.map(Into::into),
                max: max.map(Into::into),
            };
            input.params.insert(key.to_owned(), range);
        }
    }
    if errors.is_empty() {
        Ok(input)
    } else {
        Err(errors)
    }
}

/// The parameters that can have a range.
fn ranges(catalog: &CatalogDescription) -> impl Iterator<Item = &str> {
    let params = catalog.params.iter();
    params
        .filter(|param| param.kind != UnitKind::Text)
        .map(|param| param.key.as_str())
}

fn filters(
    fields: &Fields<'_>,
    catalog: &CatalogDescription,
    suppliers: &SupplierListOutput,
) -> Html {
    let first = |text| [first_choice(text)].into_iter();
    let stock = |value, text| Choice {
        text,
        ..plain(value)
    };
    let categories = catalog
        .categories
        .iter()
        .map(|category| plain(&category.id));
    let search = Control::Search {
        value: fields.value("query"),
    };
    let visible = [
        fields.field("query", false, None, search),
        fields.select(
            "category",
            false,
            None,
            &first("Any category").chain(categories).collect::<Vec<_>>(),
        ),
        fields.select(
            "in_stock",
            false,
            None,
            &[
                first_choice("Any stock"),
                stock("true", "In stock"),
                stock("false", "Out of stock"),
            ],
        ),
    ];

    let supplier = fields.value("supplier");
    let is_listed = suppliers.items.iter().any(|known| known.name == supplier);
    // The name is the value, so a supplier beyond the limit needs no loading.
    let submitted = (!is_listed && !supplier.trim().is_empty()).then_some(supplier);
    let names = suppliers.items.iter().map(|known| known.name.as_str());
    let names = names.chain(submitted).map(|name| Choice {
        recorded: true,
        ..plain(name)
    });
    let (listed, total) = (suppliers.items.len(), suppliers.total.unsigned_abs());
    let more = (total > listed as u64).then(|| {
        let text = format!(
            "Only the first {listed} of {total} suppliers are listed. For another one, use “Show \
             parts” on the page “Suppliers”."
        );
        join(&[&text])
    });
    let text = |name| {
        let control = Control::Text {
            value: fields.value(name),
            suggestions: &[],
        };
        fields.field(name, false, None, control)
    };
    let hidden = [
        fields.select(
            "supplier",
            false,
            more,
            &first("Any supplier").chain(names).collect::<Vec<_>>(),
        ),
        text("tag"),
        fields.select(
            "param",
            false,
            None,
            &first("Any parameter")
                .chain(ranges(catalog).map(plain))
                .collect::<Vec<_>>(),
        ),
        text("min"),
        text("max"),
        checkbox(&Checkbox {
            prefix: Prefix::Filter,
            name: "archived",
            value: "true",
            label: "Include archived parts",
            checked: fields.value("archived") == "true",
            error: fields.error("archived"),
        }),
    ];
    let is_active = |name: &str| fields.values.optional(name).is_some();
    let active = MORE.into_iter().filter(|name| is_active(name)).count();
    let summary = match active {
        0 => "More filters (none active)".to_owned(),
        active => format!("More filters ({active} active)"),
    };
    filter_form(&FilterForm {
        action: PATH,
        hidden: &[],
        values: None,
        fields: &visible,
        disclosure: Some(disclosure(&summary, active > 0, &hidden)),
        search: true,
        clear: is_filtered(fields.values).then_some(PATH),
        htmx: fields.problem.is_none(),
    })
}

fn is_filtered(values: &Values) -> bool {
    let mut names = CONTROLS.iter().map(|control| control.name);
    names.any(|name| values.optional(name).is_some())
}

/// The table and the way to the other pages, or what takes their place.
fn rows(values: &Values, page: u64, found: &PartSearchOutput) -> Vec<Html> {
    let to_page = |page: u64| {
        let page = page.to_string();
        let filter = CONTROLS
            .iter()
            .map(|control| (control.name, values.get(control.name)));
        let query: Vec<_> = filter.chain([("page", page.as_str())]).collect();
        page::href(PATH, &query)
    };
    let total = found.total.unsigned_abs();
    if found.items.is_empty() {
        return vec![match total {
            0 if !is_filtered(values) => empty_inventory(),
            0 => no_match(values.optional("query")),
            _ => empty_state(&[
                join(&[&"This page is after the last one."]),
                link(&to_page(1), join(&[&"Show the first page"])),
            ]),
        }];
    }
    let optional = |header, kind| Column {
        optional: true,
        ..column(header, kind)
    };
    let columns = [
        column("Name", ColumnKind::Text),
        column("Stock", ColumnKind::Number),
        column("Location", ColumnKind::Location),
        optional("Category", ColumnKind::Text),
        optional("Package", ColumnKind::Text),
        optional("Manufacturer and MPN", ColumnKind::Text),
        optional("Best price", ColumnKind::Number),
    ];
    let rows: Vec<_> = found.items.iter().map(row).collect();
    let before = (page - 1).saturating_mul(PAGE.into());
    let last = before + found.items.len() as u64;
    let (previous, next) = (to_page(page - 1), to_page(page.saturating_add(1)));
    vec![
        table("Parts", &columns, &rows),
        pagination(&Pagination {
            first: before + 1,
            last,
            total,
            previous: (page > 1).then_some(&previous),
            next: (last < total).then_some(&next),
        }),
    ]
}

fn no_match(query: Option<&str>) -> Html {
    let what = match query {
        Some(query) => join(&[&"No part matches “", &recorded_text::line(query), &"”."]),
        None => join(&[&"No part matches the filters."]),
    };
    let clear = link(PATH, join(&[&"Clear the filters"]));
    let add = link("/parts/new", join(&[&"add a part"]));
    empty_state(&[what, join(&[&clear, &" or ", &add, &"."])])
}

fn row(part: &PartSummary) -> Vec<Html> {
    let name = link(
        &format!("{PATH}/{}", part.id),
        recorded_text::line(&part.name),
    );
    let line = |text: &Option<String>| {
        text.as_deref()
            .map_or_else(|| join(&[]), recorded_text::line)
    };
    let mpn = part.mpn.as_deref().map(code);
    let space = match (&part.manufacturer, &mpn) {
        (Some(_), Some(_)) => " ",
        _ => "",
    };
    let prices: Vec<_> = part
        .best_prices
        .iter()
        .map(|price| (price.unit_price, price.currency.clone()))
        .collect();
    vec![
        match part.archived {
            true => join(&[&name, &" ", &badge(Badge::Archived)]),
            false => name,
        },
        match part.on_hand {
            0 => badge(Badge::OutOfStock),
            on_hand => join(&[&quantity(on_hand, &part.stock_unit)]),
        },
        line(&part.location),
        badge(Badge::Category(&part.category)),
        line(&part.package),
        join(&[
            &line(&part.manufacturer),
            &space,
            &mpn.unwrap_or_else(|| join(&[])),
        ]),
        join(&[&amounts(&prices)]),
    ]
}

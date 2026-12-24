//! The form that adds a line to a BOM (DESIGN section 4.7).

use axum::http::StatusCode;
use buhin_core::bom::CostedLine;
use buhin_core::model::{Part, Project};
use buhin_core::ops::bom::BomLineInput;
use buhin_core::ops::parts::{PartSearch, PartSearchInput, PartSearchOutput};
use buhin_core::{Error, ErrorCode, Result};
use maud::Html;

use super::line_form::{
    Entered, NOT_SAVED, NOTES, Options, PART, QUANTITY, REFS, lines, part, save, with_gone_choice,
};
use super::projects::{
    Page, address, again, crumbs, filter_problem, keep, load, of_active, plain_header, site_page,
};
use crate::format::{parse_quantity, parse_whole, quantity};
use crate::page::{Failure, PageRequest, Values};
use crate::problem::{ControlPlace, FormPlace, GONE};
use crate::ui::controls::Control;
use crate::ui::empty_state::empty_state;
use crate::ui::filter_form::{FilterForm, filter_form};
use crate::ui::form::Prefix;
use crate::ui::link::link;
use crate::ui::sentence::sentence;
use crate::ui::{join, recorded_text};

const SEARCH: ControlPlace<'_> = ControlPlace::new(Prefix::Filter, "query", "Search");

/// How many parts the select offers.
const MATCHES: u32 = 50;

const ADD: &str = "Add BOM line";

pub(super) fn add_page(request: &PageRequest) -> Page {
    of_active(request, |found| {
        let entered = Entered {
            values: &Values::default(),
            problem: None,
        };
        add_form(request, &found.project, request.query(), &entered)
    })
}

pub(super) fn add(request: &PageRequest, values: &Values) -> Page {
    let mut errors = Vec::new();
    let part = match values.optional(PART.name) {
        None => Err(Error::invalid_input(PART.name, "choose a part.")),
        Some(id) => match submitted_part(request, id)? {
            Some(part) => Ok(part),
            None => Err(Error::invalid_input(PART.name, GONE)),
        },
    };
    let part = keep(part, &mut errors);
    let text = values.get(QUANTITY.name);
    let quantity = match &part {
        Some(part) => parse_quantity(QUANTITY.name, text, &part.stock_unit),
        None => parse_whole(QUANTITY.name, text),
    };
    let (Some(quantity), Some(part)) = (keep(quantity, &mut errors), part) else {
        return Err(Failure::Invalid(errors));
    };
    save(
        request,
        BomLineInput {
            part_id: part.id,
            quantity,
            refs: values.optional(REFS.name).unwrap_or_default().to_owned(),
            offer_id: None,
            notes: values.optional(NOTES.name).unwrap_or_default().to_owned(),
        },
    )
}

/// The part that the select sent, unless there is none with this id.
fn submitted_part(request: &PageRequest, id: &str) -> Result<Option<Part>> {
    let Ok(id) = id.parse() else {
        return Ok(None);
    };
    match part(request, id) {
        Ok(part) => Ok(Some(part)),
        Err(error) if error.code() == ErrorCode::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) fn add_again(request: &PageRequest, values: &Values, failure: &Failure) -> Page {
    let project = load(request)?.project;
    let is_gone = match values.optional(PART.name) {
        Some(id) => submitted_part(request, id)?.is_none(),
        None => false,
    };
    let gone = is_gone.then(|| with_gone_choice(failure, PART.name));
    let form = FormPlace {
        not_done: NOT_SAVED,
        controls: &[PART, QUANTITY, REFS, NOTES],
        ..FormPlace::default()
    };
    let failure = gone.as_ref().unwrap_or(failure);
    again(request, Some(&project), failure, form, |problem| {
        let problem = Some(problem);
        let entered = Entered { values, problem };
        add_form(request, &project, &Values::default(), &entered)
    })
}

/// `search` is the query that finds the parts to choose from.
fn add_form(
    request: &PageRequest,
    project: &Project,
    search: &Values,
    entered: &Entered<'_>,
) -> Page {
    let action = format!("{}/bom", address(project));
    let query = search.get(SEARCH.name);
    let found = request.run::<PartSearch>(matching(query));
    let (found, refused) = match found {
        Ok(reply) => (Some(reply.output), None),
        Err(error) => {
            let not_done = "the parts are not shown";
            let problem = filter_problem(request, error.into(), not_done, &[SEARCH])?;
            (None, Some(problem))
        }
    };
    let new = format!("{action}/new");
    let search = Entered {
        values: search,
        problem: refused.as_ref(),
    };
    let search = filter_form(&FilterForm {
        action: &new,
        hidden: &[],
        values: None,
        fields: &[search.field(SEARCH, None, Control::Search { value: query })],
        disclosure: None,
        search: true,
        clear: (!query.is_empty()).then_some(new.as_str()),
        htmx: false,
    });
    let problem = refused.as_ref().or(entered.problem);
    let mut blocks = vec![
        Some(crumbs(Some(project), &[], join(&[&ADD]))),
        problem.map(|problem| problem.alert.clone()),
        Some(plain_header(join(&[&ADD]))),
        Some(search),
    ];
    if let Some(found) = found {
        let lines = lines(request)?;
        let submitted = match entered.values.optional(PART.name) {
            Some(id) => submitted_part(request, id)?,
            None => None,
        };
        let (options, taken) = candidates(&found, &lines, submitted.as_ref());
        blocks.push(already_there(&action, &taken));
        // The errors of a form that failed link to its controls.
        if options.recorded.is_empty() && entered.problem.is_none() {
            blocks.push(Some(empty_state(&[
                join(&[&"No other part matches."]),
                join(&[
                    &"Search for another part or ",
                    &link("/parts/new", join(&[&"add a part"])),
                    &".",
                ]),
            ])));
        } else {
            let hint = (found.total > i64::from(MATCHES)).then(|| {
                let total = found.total;
                format!(
                    "Only the first {MATCHES} of {total} matches are listed. Add a word to the \
                     search."
                )
            });
            let fields = [
                entered.select(PART, hint.as_deref(), &options),
                entered.number(QUANTITY),
                entered.text(REFS),
                entered.text(NOTES),
            ];
            let pin = "To pin an offer, save the line and then edit it.";
            blocks.push(Some(sentence(join(&[&pin]))));
            blocks.push(Some(
                entered.form(request, project, &action, None, &fields)?,
            ));
        }
    }
    let status = problem.map_or(StatusCode::OK, |problem| problem.status);
    Ok(site_page(status, ADD, blocks))
}

fn matching(query: &str) -> PartSearchInput {
    PartSearchInput {
        query: Some(query.to_owned()),
        category: None,
        tags: Vec::new(),
        in_stock: None,
        params: Default::default(),
        supplier: None,
        sku: None,
        mpn: None,
        url: None,
        include_archived: false,
        limit: MATCHES,
        offset: 0,
    }
}

/// The parts to choose from, and the lines of those that the BOM has already.
fn candidates<'a>(
    found: &PartSearchOutput,
    lines: &'a [CostedLine],
    submitted: Option<&Part>,
) -> (Options, Vec<&'a CostedLine>) {
    let matches = found.items.iter().map(|part| {
        let traits = [&part.manufacturer, &part.mpn, &part.package];
        let stock = quantity(part.on_hand, &part.stock_unit);
        (
            part.id,
            part_text(&part.name, traits, &stock, &part.location),
        )
    });
    // The value that the form has already is an option also beyond the limit.
    let submitted = submitted.map(|part| {
        let traits = [&part.manufacturer, &part.mpn, &part.package];
        let stock = quantity(part.on_hand, &part.stock_unit);
        (
            part.id,
            part_text(&part.name, traits, &stock, &part.location),
        )
    });
    let is_match = |id| found.items.iter().any(|part| part.id == id);
    let submitted = submitted.filter(|(id, _)| !is_match(*id));
    let (mut recorded, mut taken) = (Vec::new(), Vec::new());
    for (id, text) in matches.chain(submitted) {
        match lines.iter().find(|line| line.part_id == id) {
            Some(line) => taken.push(line),
            None => recorded.push((id.to_string(), text)),
        }
    }
    let first = "Choose a part";
    (Options { first, recorded }, taken)
}

/// `10k 0805 1% resistor (Yageo, RC0805FR-0710KL, 0805, 250 pcs, Drawer A3)`
fn part_text(
    name: &str,
    [manufacturer, mpn, package]: [&Option<String>; 3],
    stock: &String,
    location: &Option<String>,
) -> String {
    let details = [
        manufacturer.as_ref(),
        mpn.as_ref(),
        package.as_ref(),
        Some(stock),
    ];
    let details = details.into_iter().chain([location.as_ref()]).flatten();
    let details: Vec<_> = details.map(String::as_str).collect();
    format!("{name} ({})", details.join(", "))
}

/// Names the matches that the select leaves out, because saving would replace their lines.
fn already_there(bom: &str, taken: &[&CostedLine]) -> Option<Html> {
    let what_to_do = match taken.len() {
        0 => return None,
        1 => ". Open its line to change it.",
        _ => ". Open their lines to change them.",
    };
    let mut text = join(&[&"Already in this BOM: "]);
    for (index, line) in taken.iter().enumerate() {
        let href = format!("{bom}/{}", line.part_id);
        let name = link(&href, recorded_text::line(&line.name));
        let comma = if index > 0 { ", " } else { "" };
        text = join(&[&text, &comma, &"“", &name, &"”"]);
    }
    Some(sentence(join(&[&text, &what_to_do])))
}

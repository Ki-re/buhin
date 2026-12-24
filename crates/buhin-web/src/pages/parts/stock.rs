//! "Change stock" on the part page (DESIGN section 4.3).

use axum::response::Response;
use buhin_core::id::OfferId;
use buhin_core::model::{Part, ProjectStatus};
use buhin_core::ops::projects::{
    ProjectGet, ProjectGetInput, ProjectList, ProjectListInput, ProjectStatusFilter,
};
use buhin_core::ops::stock::{
    AddReason, RemoveReason, StockAdd, StockAddInput, StockRemove, StockRemoveInput, StockSet,
    StockSetInput,
};
use buhin_core::{Error, ErrorCode, validate};
use maud::Html;

use super::{Fields, first_choice, href, load, plain};
use crate::format::{offer_text, parse_money, parse_quantity, project_text};
use crate::page::{Failure, Notice, PageRequest, Values, redirect};
use crate::problem::{ControlPlace, Problem};
use crate::ui::button::{Variant, button};
use crate::ui::controls::{Choice, Control};
use crate::ui::disclosure::disclosure;
use crate::ui::form::{Form, Prefix, Submit, form};
use crate::ui::{join, panel};

/// The name of a control and its label.
const fn place(name: &'static str, label: &'static str) -> ControlPlace<'static> {
    ControlPlace::new(Prefix::Stock, name, label)
}

pub(super) const CONTROLS: &[ControlPlace<'_>] = &[
    place("change", "What happened"),
    place("quantity", "Quantity"),
    ControlPlace {
        selects: Some("project"),
        ..place("project", "Project")
    },
    place("note", "Note"),
    ControlPlace {
        selects: Some("offer"),
        ..place("offer_id", "Offer")
    },
    place("unit_cost", "Unit cost"),
    place("currency", "Currency"),
];

/// An option of "What happened".
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Purchase,
    Return,
    Use,
    Broken,
    Lost,
    Count,
}

impl Change {
    const ALL: [Self; 6] = [
        Self::Purchase,
        Self::Return,
        Self::Use,
        Self::Broken,
        Self::Lost,
        Self::Count,
    ];

    /// The value, the text and how an error names it.
    fn words(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Purchase => ("purchase", "Bought", "a purchase"),
            Self::Return => ("return", "Came back from a project", "a return"),
            Self::Use => ("use", "Used in a project", "used stock"),
            Self::Broken => ("broken", "Broken", "broken stock"),
            Self::Lost => ("lost", "Lost", "lost stock"),
            Self::Count => ("count", "Counted", "a count"),
        }
    }

    fn uses(self, field: &str) -> bool {
        match field {
            "project" => matches!(self, Self::Return | Self::Use),
            "offer_id" | "unit_cost" | "currency" => self == Self::Purchase,
            _ => true,
        }
    }
}

/// The projects and offers that a change can name.
pub(super) struct Choices {
    /// Slugs and texts.
    projects: Vec<(String, String)>,
    more_projects: Option<String>,
    offers: Vec<(String, String)>,
    is_project_gone: bool,
    is_offer_gone: bool,
}

impl Choices {
    /// Loads them, and the submitted project when it is not one of the first.
    pub(super) fn load(
        request: &PageRequest,
        part: &Part,
        values: &Values,
    ) -> Result<Self, Failure> {
        let list = request.run::<ProjectList>(ProjectListInput {
            status: ProjectStatusFilter::Active,
            query: None,
            limit: validate::MAX_LIMIT,
            offset: 0,
        })?;
        let (items, total) = (list.output.items, list.output.total.unsigned_abs());
        let listed = items.len();
        let more_projects = (total > listed as u64)
            .then(|| format!(" Only the first {listed} of {total} projects are listed."));
        let mut projects: Vec<_> = items
            .iter()
            .map(|project| (project.slug.clone(), project_text(project)))
            .collect();
        let offers: Vec<_> = part
            .offers
            .iter()
            .filter(|offer| !offer.retired)
            .map(|offer| (offer.id.to_string(), offer_text(offer)))
            .collect();

        let mut is_project_gone = false;
        if let Some(slug) = values.optional("project")
            && projects.iter().all(|(listed, _)| listed != slug)
        {
            let project = slug.to_owned();
            match request.run::<ProjectGet>(ProjectGetInput { project }) {
                Ok(found)
                    if found.output.project.status == ProjectStatus::Active
                        && found.output.project.slug == slug =>
                {
                    projects.push((slug.to_owned(), project_text(&found.output.project)));
                }
                Err(error) if error.code() != ErrorCode::NotFound => return Err(error.into()),
                _ => is_project_gone = true,
            }
        }
        let offer = values.optional("offer_id");
        Ok(Self {
            is_offer_gone: offer.is_some_and(|id| offers.iter().all(|(listed, _)| listed != id)),
            projects,
            more_projects,
            offers,
            is_project_gone,
        })
    }

    /// The names of the selects whose submitted record cannot be chosen any more.
    pub(super) fn gone(&self) -> Vec<&'static str> {
        [
            ("project", self.is_project_gone),
            ("offer_id", self.is_offer_gone),
        ]
        .into_iter()
        .filter_map(|(name, is_gone)| is_gone.then_some(name))
        .collect()
    }
}

/// The panel with the form, empty or with the values of a failed submit.
pub(super) fn panel(
    request: &PageRequest,
    part: &Part,
    again: Option<(&Values, &Problem)>,
) -> Result<Html, Failure> {
    let empty = Values::default();
    let fields = Fields {
        controls: CONTROLS,
        values: again.map_or(&empty, |(values, _)| values),
        problem: again.map(|(_, problem)| problem),
        stored: None,
    };
    let choices = Choices::load(request, part, fields.values)?;
    let changes = Change::ALL.map(|change| {
        let (value, text, _) = change.words();
        Choice {
            text,
            ..plain(value)
        }
    });
    let changes = [&[first_choice("Choose what happened")], &changes[..]].concat();
    let quantity = Control::Number {
        value: fields.value("quantity"),
        whole: true,
    };
    let count = "For a count, enter the number you counted.";
    let needed = "Needed when the part was used in or came back from a project.";
    let project_hint = needed.to_owned() + choices.more_projects.as_deref().unwrap_or_default();

    let details = ["offer_id", "unit_cost", "currency"];
    let is_open = details
        .iter()
        .any(|name| !fields.value(name).is_empty() || fields.error(name).is_some());
    let purchase = [
        fields.select("offer_id", false, None, &options(&choices.offers)),
        fields.number("unit_cost", false),
        fields.text("currency", false),
    ];
    let key = match again {
        Some(_) => request.submitted_key().to_owned(),
        None => request.new_key()?,
    };
    let form = form(&Form {
        prefix: Prefix::Stock,
        action: &format!("{}/stock", href(part)),
        submit: Submit::Post {
            csrf: request.csrf(),
            idempotency_key: Some(&key),
        },
        hidden: &[],
        values: None,
        fields: &[
            fields.select("change", true, None, &changes),
            fields.field("quantity", true, Some(join(&[&count])), quantity),
            fields.select(
                "project",
                false,
                Some(join(&[&project_hint])),
                &options(&choices.projects),
            ),
            fields.text("note", false),
            disclosure("Purchase details", is_open, &purchase),
        ],
        actions: &[button("Record change", Variant::Primary)],
    });
    Ok(panel::panel("Change stock", &[], &[form]))
}

fn options(records: &[(String, String)]) -> Vec<Choice<'_>> {
    let records = records.iter().map(|(value, text)| Choice {
        value,
        text,
        recorded: true,
    });
    [first_choice("None")].into_iter().chain(records).collect()
}

/// A change that the page found nothing wrong with. The operation checks the rest.
struct Entered {
    change: Change,
    quantity: i64,
    offer_id: Option<OfferId>,
    unit_cost: Option<buhin_core::money::Money>,
    currency: Option<buhin_core::money::Currency>,
}

pub(super) fn submit(request: &PageRequest, values: &Values) -> Result<Response, Failure> {
    let part = load(request)?;
    let Entered {
        change,
        quantity,
        offer_id,
        unit_cost,
        currency,
    } = read(&part, values).map_err(Failure::Invalid)?;
    let part_id = part.id;
    let project = values.optional("project").map(str::to_owned);
    let note = values.get("note").to_owned();
    let add = |reason| StockAddInput {
        part_id,
        quantity,
        reason,
        project: project.clone(),
        offer_id,
        unit_cost,
        currency: currency.clone(),
        note: note.clone(),
    };
    let remove = |reason| StockRemoveInput {
        part_id,
        quantity,
        reason,
        project: project.clone(),
        note: note.clone(),
    };
    let mut notice = Notice::StockRecorded;
    match change {
        Change::Purchase => drop(request.run::<StockAdd>(add(AddReason::Purchase))?),
        Change::Return => drop(request.run::<StockAdd>(add(AddReason::Return))?),
        Change::Use => drop(request.run::<StockRemove>(remove(RemoveReason::Use))?),
        Change::Broken => drop(request.run::<StockRemove>(remove(RemoveReason::Broken))?),
        Change::Lost => drop(request.run::<StockRemove>(remove(RemoveReason::Lost))?),
        Change::Count => {
            let counted = request.run::<StockSet>(StockSetInput {
                part_id,
                quantity,
                note: note.clone(),
            })?;
            if !counted.output.changed {
                notice = Notice::StockUnchanged;
            }
        }
    }
    Ok(redirect(href(&part), notice)?)
}

/// Reads the form. A value that the change does not use is an error, never dropped.
fn read(part: &Part, values: &Values) -> Result<Entered, Vec<Error>> {
    let mut errors = Vec::new();
    let mut refuse = |field: &str, text: &str| errors.push(Error::invalid_input(field, text));

    let change = Change::ALL
        .into_iter()
        .find(|change| change.words().0 == values.get("change"));
    match (change, values.get("change")) {
        (Some(_), _) => {}
        (None, "") => refuse("change", "choose what happened."),
        (None, _) => refuse("change", super::NOT_AN_OPTION),
    }

    let mut quantity = 0;
    let least = match change {
        Some(Change::Count) => "enter the number you counted.",
        _ => "enter a quantity of 1 or more.",
    };
    let needs_one = !matches!(change, Some(Change::Count) | None);
    match values.optional("quantity") {
        None => refuse("quantity", least),
        Some(text) => match parse_quantity("quantity", text, &part.stock_unit) {
            Ok(0) if needs_one => refuse("quantity", least),
            Ok(number) => quantity = number,
            Err(error) => refuse("quantity", error.message()),
        },
    }

    if let Some(change) = change {
        let (_, _, subject) = change.words();
        for (field, what, remedy) in [
            ("project", "project", "Choose “None”"),
            ("offer_id", "offer", "Choose “None”"),
            ("unit_cost", "unit cost", "Empty this field"),
            ("currency", "currency", "Empty this field"),
        ] {
            if !change.uses(field) && values.optional(field).is_some() {
                let text = format!("{subject} has no {what}. {remedy} or change what happened.");
                refuse(field, &text);
            }
        }
        if change.uses("project") && values.optional("project").is_none() {
            refuse("project", "choose the project.");
        }
    }

    let is_purchase = change == Some(Change::Purchase);
    let detail = |name| values.optional(name).filter(|_| is_purchase);
    let offer_id = detail("offer_id").and_then(|id| {
        let id = id.parse().ok();
        if id.is_none() {
            refuse("offer_id", super::NOT_AN_OPTION);
        }
        id
    });
    let unit_cost = detail("unit_cost").and_then(|text| {
        parse_money("unit_cost", text)
            .map_err(|error| refuse("unit_cost", error.message()))
            .ok()
    });
    let currency = detail("currency").and_then(|text| {
        text.trim()
            .parse()
            .map_err(|error: Error| refuse("currency", error.message()))
            .ok()
    });
    match (detail("unit_cost"), detail("currency")) {
        (Some(_), None) => refuse(
            "currency",
            "enter the currency of the unit cost, for example USD.",
        ),
        (None, Some(_)) => refuse(
            "unit_cost",
            "enter the unit cost, or empty the field “Currency”.",
        ),
        _ => {}
    }
    match change {
        Some(change) if errors.is_empty() => Ok(Entered {
            change,
            quantity,
            offer_id,
            unit_cost,
            currency,
        }),
        _ => Err(errors),
    }
}

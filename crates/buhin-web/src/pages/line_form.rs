//! What the forms that add and change a BOM line share (DESIGN section 4.7).

use buhin_core::bom::CostedLine;
use buhin_core::id::PartId;
use buhin_core::model::{Part, Project};
use buhin_core::ops::bom::{BomGet, BomGetInput, BomLineInput, BomSetLines, BomSetLinesInput};
use buhin_core::ops::parts::{PartGet, PartGetInput};
use buhin_core::{Error, ErrorCode, Result};
use maud::Html;

use super::projects::{Page, address};
use crate::page::{Failure, Notice, PageRequest, Values, redirect};
use crate::problem::{ControlPlace, GONE, Problem};
use crate::ui::button::{Variant, button, link_button};
use crate::ui::controls::{Choice, Control};
use crate::ui::form::{Field, Form, Prefix, Submit, field, form};
use crate::ui::join;

pub(super) const PART: ControlPlace<'_> = ControlPlace::new(Prefix::Line, "part_id", "Part");
pub(super) const QUANTITY: ControlPlace<'_> =
    ControlPlace::new(Prefix::Line, "quantity", "Quantity for one build");
pub(super) const REFS: ControlPlace<'_> = ControlPlace::new(Prefix::Line, "refs", "References");
pub(super) const OFFER: ControlPlace<'_> = ControlPlace::new(Prefix::Line, "offer_id", "Offer");
pub(super) const NOTES: ControlPlace<'_> = ControlPlace::new(Prefix::Line, "notes", "Notes");

pub(super) const NOT_SAVED: &str = "the line was not saved";

/// The lines of the project in the address, costed for one build.
pub(super) fn lines(request: &PageRequest) -> Result<Vec<CostedLine>> {
    let input = BomGetInput {
        project: request.param("slug").to_owned(),
        builds: 1,
        currency: None,
    };
    Ok(request.run::<BomGet>(input)?.output.bom.lines)
}

/// The line in the address.
pub(super) fn line(request: &PageRequest) -> Result<CostedLine> {
    let id: PartId = request.id("part_id", "bom_line")?;
    let line = lines(request)?.into_iter().find(|line| line.part_id == id);
    line.ok_or_else(|| Error::not_found("bom_line", id))
}

pub(super) fn part(request: &PageRequest, part_id: PartId) -> Result<Part> {
    Ok(request
        .run::<PartGet>(PartGetInput { part_id })?
        .output
        .part)
}

/// Saves a line with the fields that both forms have.
pub(super) fn save(request: &PageRequest, line: BomLineInput) -> Page {
    let input = BomSetLinesInput {
        project: request.param("slug").to_owned(),
        lines: vec![line],
    };
    let saved = request.run::<BomSetLines>(input)?.output;
    Ok(redirect(
        format!("/projects/{}", saved.slug),
        Notice::Saved,
    )?)
}

/// The failure with an error at a select whose entered choice is gone, because the form cannot
/// show that value again.
pub(super) fn with_gone_choice(failure: &Failure, select: &str) -> Failure {
    let field_of = |error: &Error| error.details().get("field").cloned();
    let mut errors = match failure {
        Failure::Invalid(errors) => errors.clone(),
        Failure::Op(error) if error.code() == ErrorCode::InvalidInput => vec![error.clone()],
        _ => Vec::new(),
    };
    errors.retain(|error| {
        let field = field_of(error);
        let field = field.as_ref().and_then(|field| field.as_str());
        field.is_none_or(|field| !field.ends_with(select))
    });
    errors.push(Error::invalid_input(select, GONE));
    Failure::Invalid(errors)
}

/// A form with its values and what is wrong with them.
pub(super) struct Entered<'a> {
    pub(super) values: &'a Values,
    pub(super) problem: Option<&'a Problem>,
}

impl Entered<'_> {
    pub(super) fn field(
        &self,
        place: ControlPlace<'_>,
        hint: Option<&str>,
        control: Control<'_>,
    ) -> Html {
        let required = [PART.name, QUANTITY.name].contains(&place.name);
        field(&Field {
            prefix: place.prefix,
            name: place.name,
            label: place.label,
            required,
            hint: hint.map(|hint| join(&[&hint])),
            stored: None,
            error: self.problem.and_then(|problem| problem.error(place.name)),
            control,
        })
    }

    pub(super) fn number(&self, place: ControlPlace<'_>) -> Html {
        let value = self.values.get(place.name);
        self.field(place, None, Control::Number { value, whole: true })
    }

    /// References can have several lines too, and a text input would join them.
    pub(super) fn text(&self, place: ControlPlace<'_>) -> Html {
        let value = self.values.get(place.name);
        self.field(place, None, Control::Textarea { value })
    }

    pub(super) fn select(
        &self,
        place: ControlPlace<'_>,
        hint: Option<&str>,
        options: &Options,
    ) -> Html {
        let mut choices = vec![Choice {
            value: "",
            text: options.first,
            recorded: false,
        }];
        choices.extend(options.recorded.iter().map(|(value, text)| Choice {
            value,
            text,
            recorded: true,
        }));
        let control = Control::Select {
            options: &choices,
            selected: self.values.get(place.name),
        };
        self.field(place, hint, control)
    }

    pub(super) fn form(
        &self,
        request: &PageRequest,
        project: &Project,
        action: &str,
        values: Option<Html>,
        fields: &[Html],
    ) -> Result<Html> {
        let key = match self.problem {
            Some(_) => request.submitted_key().to_owned(),
            None => request.new_key()?,
        };
        Ok(form(&Form {
            prefix: Prefix::Line,
            action,
            submit: Submit::Post {
                csrf: request.csrf(),
                idempotency_key: Some(&key),
            },
            hidden: &[],
            values,
            fields,
            actions: &[
                button("Save line", Variant::Primary),
                link_button("Cancel", &address(project), Variant::Secondary),
            ],
        }))
    }
}

/// The options of a select: the first one, then the value and the text of each record.
pub(super) struct Options {
    pub(super) first: &'static str,
    pub(super) recorded: Vec<(String, String)>,
}

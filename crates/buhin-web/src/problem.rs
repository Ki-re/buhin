//! From a failure to what the page shows: the error pages of DESIGN section 4.10 and the
//! failures of section 5.3.

use std::collections::BTreeMap;

use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::id::PartId;
use buhin_core::{Error, ErrorCode, normalize};
use maud::Html;
use serde_json::Value;

use crate::format::{quantity, supplier_text};
use crate::page::{Failure, PageRequest, html};
use crate::ui::alert::{Alert, alert};
use crate::ui::button::{Variant, actions, link_button};
use crate::ui::code::code;
use crate::ui::form::Prefix;
use crate::ui::link::link;
use crate::ui::page_header::{PageHeader, page_header};
use crate::ui::sentence::sentence;
use crate::ui::shell::{Frame, NavEntry, Shell, shell};
use crate::ui::{join, recorded_text};

const FILE_AGAIN: &str = " Choose the file again.";

/// The error of a select whose entered value can no longer be chosen (DESIGN section 3.8).
pub(crate) const GONE: &str = "this choice is no longer available. Choose again.";

/// The title of a form with an old CSRF token.
pub(crate) const OLD_FORM: &str =
    "this form was open for too long and nothing was saved. Submit it again.";

/// Stands for every `io` error. Its message can have a path of the machine that runs the server.
const IO: &str = "a file could not be read or written. Check the disk of the computer that runs \
                  Buhin, then try again.";

/// The address of a request.
#[derive(Debug, Clone, Copy)]
pub(crate) struct At<'a> {
    pub(crate) path: &'a str,
    /// Whether the request was meant to change something.
    pub(crate) write: bool,
}

/// The part or project that an address names.
struct Named {
    button: &'static str,
    href: String,
}

impl At<'_> {
    fn is_below(self, start: &str) -> bool {
        self.path
            .strip_prefix(start)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    fn is_project(self) -> bool {
        self.is_below("/projects")
    }

    fn record(self) -> Option<Named> {
        let mut segments = self.path.split('/').skip(1);
        let (section, id) = (segments.next()?, segments.next()?);
        let button = match section {
            "parts" if id.parse::<PartId>().is_ok() => "Open part",
            "projects" if !id.is_empty() && normalize::slug(id) == id => "Open project",
            _ => return None,
        };
        let href = format!("/{section}/{id}");
        Some(Named { button, href })
    }

    fn entry(self) -> Option<NavEntry> {
        [
            ("/parts", NavEntry::Parts),
            ("/stock", NavEntry::Stock),
            ("/projects", NavEntry::Projects),
            ("/new-project", NavEntry::Projects),
            ("/suppliers", NavEntry::Suppliers),
            ("/sharing", NavEntry::Sharing),
        ]
        .into_iter()
        .find_map(|(start, entry)| self.is_below(start).then_some(entry))
    }
}

/// The page for an address that has none.
pub(crate) fn no_page(status: StatusCode) -> Response {
    error_shell(
        status,
        None,
        "Page not found",
        "there is no page at this address.",
        dashboard(),
    )
}

/// The page for a request that no page of this server sends.
pub(crate) fn refused(status: StatusCode) -> Response {
    let what_to_do = sentence(join(&[
        &"Open Buhin at the address that ",
        &code("buhin serve"),
        &" printed.",
    ]));
    error_shell(
        status,
        None,
        "Request refused",
        "Buhin did not accept this request.",
        what_to_do,
    )
}

/// The error page of a failure that no form can show.
pub(crate) fn error_page(failure: &Failure, at: At<'_>) -> Response {
    let error = match failure {
        Failure::Op(error) => error,
        // Their pages have a form, so this happens only when the form cannot be shown either.
        Failure::Csrf => return refused(StatusCode::FORBIDDEN),
        Failure::TooLarge(_) => return refused(StatusCode::PAYLOAD_TOO_LARGE),
        Failure::Invalid(errors) => match errors.first() {
            Some(error) => error,
            None => return refused(StatusCode::UNPROCESSABLE_ENTITY),
        },
    };
    let missing = match error.code() {
        ErrorCode::NotFound => detail(error, "kind"),
        _ => "",
    };
    let list = |text, href| Some((text, href));
    let (title, message, button) = match missing {
        "part" => (
            "Part not found",
            "there is no part at this address.",
            list("Show parts", "/parts"),
        ),
        "project" => (
            "Project not found",
            "there is no project at this address. Its slug may have changed.",
            list("Show projects", "/projects"),
        ),
        "offer" => (
            "Offer not found",
            "this part has no such offer. It may have been removed.",
            None,
        ),
        "attachment" => (
            "File not found",
            "this part has no such file. It may have been removed.",
            None,
        ),
        "bom_line" => (
            "BOM line not found",
            "this BOM has no such line. It may have been removed.",
            None,
        ),
        _ => {
            let title = match at.write {
                true => "Nothing was saved",
                false => "The page could not be loaded",
            };
            let record = at.record().filter(|_| at.write);
            let button = record.map_or_else(dashboard, |record| record_button(&record));
            let message = match error.code() {
                ErrorCode::Io => IO.to_owned(),
                _ => full_sentence(error.message()),
            };
            return error_shell(page_status(error), at.entry(), title, &message, button);
        }
    };
    let button = match (button, at.record()) {
        (Some((text, href)), _) => actions(&[link_button(text, href, Variant::Secondary)]),
        (None, Some(record)) => record_button(&record),
        (None, None) => dashboard(),
    };
    error_shell(StatusCode::NOT_FOUND, at.entry(), title, message, button)
}

fn dashboard() -> Html {
    actions(&[link_button("Open dashboard", "/", Variant::Secondary)])
}

fn record_button(record: &Named) -> Html {
    let button = link_button(record.button, &record.href, Variant::Secondary);
    actions(&[button])
}

fn error_shell(
    status: StatusCode,
    entry: Option<NavEntry>,
    title: &str,
    message: &str,
    content: Html,
) -> Response {
    let frame = Shell {
        title,
        error: true,
        frame: Frame::Site(entry),
    };
    let header = page_header(&PageHeader {
        title: join(&[&title]),
        badges: &[],
        list_count: None,
        actions: &[],
    });
    let summary = alert(Alert::Error, join(&[&message]), &[]);
    html(status, shell(&frame, &[summary, header, content]))
}

/// The status of an operation's error on a page.
fn page_status(error: &Error) -> StatusCode {
    match error.code() {
        ErrorCode::InvalidInput | ErrorCode::PackageInvalid => StatusCode::UNPROCESSABLE_ENTITY,
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::Conflict if detail(error, "reason") == "file_exists" => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        ErrorCode::Conflict
        | ErrorCode::PossibleDuplicate
        | ErrorCode::RevisionConflict
        | ErrorCode::IdempotencyConflict
        | ErrorCode::InsufficientStock => StatusCode::CONFLICT,
        ErrorCode::Busy => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Io
        | ErrorCode::Unavailable
        | ErrorCode::Unauthorized
        | ErrorCode::Store
        | ErrorCode::Internal
        | ErrorCode::UnknownOp
        | ErrorCode::IdempotencyKeyRequired => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// A text in the details of an error. Empty when there is none.
fn detail<'a>(error: &'a Error, key: &str) -> &'a str {
    let detail = error.details().get(key);
    detail.and_then(Value::as_str).unwrap_or_default()
}

/// A text of a record in the details of an error.
fn text<'a>(record: &'a Value, key: &str) -> Option<&'a str> {
    record.get(key).and_then(Value::as_str)
}

/// A control of a form, as far as an error can concern it.
#[derive(Debug, Clone, Copy)]
pub struct ControlPlace<'a> {
    /// The form it belongs to.
    pub prefix: Prefix,
    /// Its name.
    pub name: &'a str,
    /// Its label, which starts the line of the summary.
    pub label: &'a str,
    /// The path of its value in the input of the operation, when it does not follow from the
    /// name: `path` for `file`.
    pub path: Option<&'a str>,
    /// The kind of record that a select offers, as `not_found` names it.
    pub selects: Option<&'a str>,
    /// The first value of a radio group.
    pub first_radio: Option<&'a str>,
    /// Whether it is the file of the form.
    pub is_file: bool,
}

impl<'a> ControlPlace<'a> {
    /// A control whose name follows from the path of its value.
    pub const fn new(prefix: Prefix, name: &'a str, label: &'a str) -> Self {
        Self {
            prefix,
            name,
            label,
            path: None,
            selects: None,
            first_radio: None,
            is_file: false,
        }
    }

    fn supplies(&self, path: &str) -> bool {
        match self.path {
            Some(own) => own == path,
            None => self.name.replace('-', ".") == path,
        }
    }

    /// The end of a line of the summary, with the way to the control.
    fn link(&self, text: &str) -> Html {
        let mut href = format!("#{}", self.prefix.control_id(self.name));
        if let Some(first) = self.first_radio {
            href = format!("{href}-{first}");
        }
        link(&href, join(&[&self.label, &": ", &text]))
    }
}

/// The line of each entry of a line list, by the key or the index that the operation's error
/// names: `resistance` for `params.resistance`, `2` for `prices[2]`. See
/// [`entries`](crate::format::entries).
pub type LineNumbers = BTreeMap<String, usize>;

/// The part or project in the address of a form.
#[derive(Debug, Clone, Copy)]
pub struct Record<'a> {
    /// Its name.
    pub name: &'a str,
    /// Whether it is archived.
    pub archived: bool,
}

/// What a page knows of the form that failed.
#[derive(Debug, Clone, Copy, Default)]
pub struct FormPlace<'a> {
    /// What did not happen: `the part was not saved`.
    pub not_done: &'a str,
    /// The controls in the order of the form. A confirmation page has none.
    pub controls: &'a [ControlPlace<'a>],
    /// The part or project in the address, loaded again. `None` when there is none, or none any
    /// more.
    pub record: Option<Record<'a>>,
    /// Id, name and stock unit of the parts that can run short, for an error that names only
    /// their ids.
    pub parts: &'a [(PartId, &'a str, &'a str)],
    /// After a revision conflict, the names of the controls that show a stored value.
    pub differing: &'a [&'a str],
    /// The names of the line lists and where their entries are.
    pub lines: &'a [(&'a str, &'a LineNumbers)],
    /// The names of the selects whose submitted record the page did not find. Each has an error,
    /// whatever else is wrong with the form.
    pub gone: &'a [&'a str],
}

/// What a page shows after a failure.
#[derive(Debug)]
pub enum Answer {
    /// The form again.
    Form(Problem),
    /// The page of the archived part or project in the address, with this alert.
    Record {
        /// The status of the page.
        status: StatusCode,
        /// The alert.
        alert: Html,
    },
    /// The error page.
    Page(Response),
}

/// What a form shows after a failure.
#[derive(Debug)]
pub struct Problem {
    /// The status of the page.
    pub status: StatusCode,
    /// The error summary.
    pub alert: Html,
    /// Whether the form now offers to save a possible duplicate.
    pub allow_duplicate: bool,
    /// The name of a control and what is wrong with it.
    errors: Vec<(String, String)>,
}

impl Problem {
    /// The error of a control, for its field.
    pub fn error(&self, control: &str) -> Option<Html> {
        let mut errors = self.errors.iter();
        let (_, text) = errors.find(|(name, _)| name == control)?;
        Some(join(&[text]))
    }
}

/// Says how a page answers a failure of its form.
pub fn answer(request: &PageRequest, failure: &Failure, form: &FormPlace<'_>) -> Answer {
    explain(request.at(), failure, form)
}

fn explain(at: At<'_>, failure: &Failure, form: &FormPlace<'_>) -> Answer {
    let error = match failure {
        Failure::Csrf => {
            return form.summary(StatusCode::FORBIDDEN, OLD_FORM, Vec::new());
        }
        Failure::TooLarge(limit) => {
            let limit = limit / (1024 * 1024);
            let text = format!("the file is larger than {limit} MiB. Choose a smaller file.");
            return match form.controls.iter().position(|control| control.is_file) {
                Some(file) => form.at_controls(StatusCode::PAYLOAD_TOO_LARGE, vec![(file, text)]),
                None => Answer::Page(refused(StatusCode::PAYLOAD_TOO_LARGE)),
            };
        }
        Failure::Invalid(errors) => return form.invalid(errors),
        Failure::Op(error) => error,
    };
    let status = page_status(error);
    let plain = || {
        let items = vec![join(&[&full_sentence(error.message())])];
        form.summary(status, &form.title(), items)
    };
    let page = || Answer::Page(error_page(failure, at));
    match error.code() {
        ErrorCode::InvalidInput => form.invalid(std::slice::from_ref(error)),
        ErrorCode::PossibleDuplicate => form.duplicates(status, error),
        ErrorCode::Conflict => match detail(error, "reason") {
            "unique_key" => form.taken(at, status, error).unwrap_or_else(plain),
            "archived" => form.archived(at, status).unwrap_or_else(plain),
            "return_exceeds_use" => {
                let text = full_sentence(error.message());
                form.at_quantity(status, text).unwrap_or_else(plain)
            }
            _ => page(),
        },
        ErrorCode::RevisionConflict => form.changed(status),
        ErrorCode::IdempotencyConflict => form.already_saved(at, status),
        ErrorCode::InsufficientStock => form.shortages(status, error),
        ErrorCode::NotFound => form
            .unavailable(StatusCode::UNPROCESSABLE_ENTITY, detail(error, "kind"))
            .unwrap_or_else(page),
        ErrorCode::PackageInvalid => {
            match form.controls.iter().position(|control| control.is_file) {
                Some(file) => {
                    form.at_controls(status, vec![(file, full_sentence(error.message()))])
                }
                None => page(),
            }
        }
        ErrorCode::Busy => {
            let title = "the inventory is busy and nothing was saved. Submit the form again.";
            form.summary(status, title, Vec::new())
        }
        ErrorCode::Io
        | ErrorCode::Unavailable
        | ErrorCode::Unauthorized
        | ErrorCode::Store
        | ErrorCode::Internal
        | ErrorCode::UnknownOp
        | ErrorCode::IdempotencyKeyRequired => page(),
    }
}

impl FormPlace<'_> {
    fn title(&self) -> String {
        format!("{}.", self.not_done)
    }

    /// The form with a summary only.
    fn summary(&self, status: StatusCode, title: &str, items: Vec<Html>) -> Answer {
        Answer::Form(self.problem(status, title, items, Vec::new()))
    }

    /// The items of the summary, then the errors in the order of the form; those without a
    /// control come last.
    fn problem(
        &self,
        status: StatusCode,
        title: &str,
        mut items: Vec<Html>,
        mut errors: Vec<(Option<usize>, String)>,
    ) -> Problem {
        for (at, control) in self.controls.iter().enumerate() {
            if self.gone.contains(&control.name) {
                // The select no longer shows the value that another error is about.
                errors.retain(|(other, _)| *other != Some(at));
                errors.push((Some(at), GONE.to_owned()));
            }
        }
        errors.sort_by_key(|(at, _)| at.unwrap_or(usize::MAX));
        let mut fields = Vec::new();
        for (at, text) in errors {
            match at.and_then(|at| self.controls.get(at)) {
                Some(control) => {
                    items.push(control.link(&text));
                    fields.push((control.name.to_owned(), text));
                }
                None => items.push(join(&[&text])),
            }
        }
        // A browser does not keep a chosen file.
        let has_file = self.controls.iter().any(|control| control.is_file);
        let file_again = if has_file { FILE_AGAIN } else { "" };
        Problem {
            status,
            alert: alert(Alert::Error, join(&[&title, &file_again]), &items),
            allow_duplicate: false,
            errors: fields,
        }
    }

    /// The form with an error at each of these controls, given by their index.
    fn at_controls(&self, status: StatusCode, errors: Vec<(usize, String)>) -> Answer {
        let errors = errors.into_iter().map(|(at, text)| (Some(at), text));
        self.with_errors(status, errors.collect())
    }

    /// The form with these errors.
    fn with_errors(&self, status: StatusCode, errors: Vec<(Option<usize>, String)>) -> Answer {
        Answer::Form(self.problem(status, &self.title(), Vec::new(), errors))
    }

    fn invalid(&self, errors: &[Error]) -> Answer {
        let errors = errors.iter().map(|error| self.locate(error)).collect();
        self.with_errors(StatusCode::UNPROCESSABLE_ENTITY, errors)
    }

    /// The control that supplied the value of an error and what to say there (DESIGN section
    /// 3.7, "From an error to its control").
    fn locate(&self, error: &Error) -> (Option<usize>, String) {
        let text = full_sentence(error.message());
        let input = detail(error, "field");
        let field = ["patch.", "lines[0]."]
            .iter()
            .find_map(|start| input.strip_prefix(start))
            .unwrap_or(input);
        let mut path = field;
        loop {
            if let Some(at) = self.controls.iter().position(|one| one.supplies(path)) {
                let entry = field.strip_prefix(path).unwrap_or_default();
                // The user knows the control, not the path in the input of the operation.
                let text = text.replace(&format!("`{input}`"), "this value");
                return (Some(at), self.with_line(at, entry, text));
            }
            match path.rfind(['.', '[']).and_then(|end| path.get(..end)) {
                Some(shorter) => path = shorter,
                None => return (None, text),
            }
        }
    }

    /// Names the entry of a control that holds several: `.resistance` or `[2].pack_price`.
    fn with_line(&self, at: usize, entry: &str, text: String) -> String {
        let key = entry
            .trim_start_matches(['.', '['])
            .split(['.', '[', ']'])
            .next()
            .unwrap_or_default();
        let name = self.controls.get(at).map(|control| control.name);
        let line = self
            .lines
            .iter()
            .find(|(list, _)| Some(*list) == name)
            .and_then(|(_, lines)| lines.get(key));
        match line {
            Some(line) => format!("line {line}: {text}"),
            None if entry.starts_with('.') && !text.contains(key) => format!("“{key}”: {text}"),
            None => text,
        }
    }

    fn at_quantity(&self, status: StatusCode, text: String) -> Option<Answer> {
        let mut controls = self.controls.iter();
        let quantity = controls.position(|control| control.supplies("quantity"))?;
        Some(self.at_controls(status, vec![(quantity, text)]))
    }

    /// An error at the select that offers this kind of record.
    fn unavailable(&self, status: StatusCode, kind: &str) -> Option<Answer> {
        let mut controls = self.controls.iter();
        let select = controls.position(|control| control.selects == Some(kind))?;
        Some(self.at_controls(status, vec![(select, GONE.to_owned())]))
    }

    fn duplicates(&self, status: StatusCode, error: &Error) -> Answer {
        let candidates = error.details().get("candidates");
        let candidates = candidates.and_then(|candidates| candidates.as_array());
        let mut items = Vec::new();
        for part in candidates.into_iter().flatten() {
            let on_hand = part.get("on_hand").and_then(|value| value.as_i64());
            if let (Some(id), Some(name), Some(unit), Some(on_hand)) = (
                text(part, "id"),
                text(part, "name"),
                text(part, "stock_unit"),
                on_hand,
            ) {
                let part = link(&format!("/parts/{id}"), recorded_text::line(name));
                items.push(join(&[&part, &", ", &quantity(on_hand, unit)]));
            }
        }
        let checkbox = format!("#{}", Prefix::Part.control_id("allow_duplicate"));
        let label = "This is a different component. Save it anyway.";
        items.push(link(&checkbox, join(&[&label])));
        let title = format!(
            "{} The inventory has a part that looks like this one.",
            self.title()
        );
        Answer::Form(Problem {
            allow_duplicate: true,
            ..self.problem(status, &title, items, Vec::new())
        })
    }

    /// The record that has the unique key already.
    fn taken(&self, at: At<'_>, status: StatusCode, error: &Error) -> Option<Answer> {
        if let Some(file) = self.controls.iter().position(|control| control.is_file) {
            let text = "this part already has another file with this name. Rename your file, or \
                        remove the other one first.";
            return Some(self.at_controls(status, vec![(file, text.to_owned())]));
        }
        let existing = error.details().get("existing")?;
        let text = |key| text(existing, key);
        let mut message = full_sentence(error.message());
        let (href, name) = if let Some(slug) = text("slug") {
            (format!("/projects/{slug}"), text("name")?.to_owned())
        } else if let Some(supplier) = text("supplier") {
            // That of the operation has the id of the offer, which the user has never seen.
            message = "this part already has an offer for this listing.".to_owned();
            let href = format!("{}/offers/{}", at.record()?.href, text("id")?);
            (href, supplier_text(supplier, text("sku"), text("url")))
        } else {
            (format!("/parts/{}", text("id")?), text("name")?.to_owned())
        };
        let existing = link(&href, recorded_text::line(&name));
        let items = vec![join(&[&message, &" Open ", &existing, &"."])];
        Some(self.summary(status, &self.title(), items))
    }

    fn archived(&self, at: At<'_>, status: StatusCode) -> Option<Answer> {
        if self.record.is_some_and(|record| record.archived) {
            let title = match at.is_project() {
                true => "this project is archived. Restore it to change it.",
                false => "this part is archived. Restore it to change it.",
            };
            let alert = alert(Alert::Error, join(&[&title]), &[]);
            return Some(Answer::Record { status, alert });
        }
        if at.is_project() {
            return None;
        }
        self.unavailable(status, "project")
    }

    fn changed(&self, status: StatusCode) -> Answer {
        let title = "this record was changed while the form was open, and nothing was saved. \
                     Compare the fields below. Saving again replaces the stored values.";
        let items = self
            .controls
            .iter()
            .filter(|control| self.differing.contains(&control.name))
            .map(|control| control.link("another value is stored now."))
            .collect();
        self.summary(status, title, items)
    }

    fn already_saved(&self, at: At<'_>, status: StatusCode) -> Answer {
        let (what_to_do, target) = match (self.record, at.record()) {
            (Some(record), Some(named)) => (
                "Open the record to see it.",
                link(&named.href, recorded_text::line(record.name)),
            ),
            _ if at.is_project() => (
                "Look for the project in the list.",
                link("/projects", join(&[&"Projects"])),
            ),
            _ => (
                "Look for the part in the list.",
                link("/parts", join(&[&"Parts"])),
            ),
        };
        let title = format!("this form was already saved with other values. {what_to_do}");
        self.summary(status, &title, vec![target])
    }

    fn shortages(&self, status: StatusCode, error: &Error) -> Answer {
        let shortages = error.details().get("shortages");
        let shortages = shortages.and_then(|shortages| shortages.as_array());
        let mut items = Vec::new();
        for shortage in shortages.into_iter().flatten() {
            let text = |key| text(shortage, key);
            let number = |key: &str| shortage.get(key).and_then(|value| value.as_i64());
            let part = text("name").zip(text("stock_unit")).or_else(|| {
                let mut parts = self.parts.iter();
                let id = text("part_id");
                let (_, name, unit) =
                    parts.find(|(part, ..)| id == Some(part.to_string().as_str()))?;
                Some((*name, *unit))
            });
            let (Some((name, unit)), Some(on_hand), Some(short)) =
                (part, number("on_hand"), number("shortage"))
            else {
                continue;
            };
            let on_hand = quantity(on_hand, unit);
            let text = format!("the stock on hand is {on_hand}. Enter a smaller quantity.");
            if let Some(answer) = self.at_quantity(status, text) {
                return answer;
            }
            let short = format!("”: {} short", quantity(short, unit));
            items.push(join(&[&"“", &recorded_text::line(name), &short]));
        }
        let title = format!("there is not enough stock, and {}.", self.not_done);
        self.summary(status, &title, items)
    }
}

/// An error message is written without a full stop.
fn full_sentence(message: &str) -> String {
    let message = message.trim_end();
    let dot = if message.ends_with(['.', '?', '!']) {
        ""
    } else {
        "."
    };
    format!("{message}{dot}")
}

#[cfg(test)]
mod tests;

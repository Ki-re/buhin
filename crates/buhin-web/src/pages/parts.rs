//! The pages of parts (DESIGN sections 4.2 to 4.4) and what they share with those of offers.

mod detail;
mod fields;
mod files;
mod form;
mod list;
mod stock;

use axum::Router;
use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::error::ConflictReason;
use buhin_core::model::Part;
use buhin_core::ops::parts::{
    PartArchive, PartArchiveInput, PartGet, PartGetInput, PartSearchInput,
};
use buhin_core::{Error, validate};
use maud::Html;

use crate::app::App;
use crate::page::{Failure, Notice, PageRequest, Paging, Values, get, html, post, redirect};
use crate::problem::{Answer, ControlPlace, FormPlace, Problem, Record, answer};
use crate::ui::breadcrumbs::breadcrumbs;
use crate::ui::code::code;
use crate::ui::confirmation::{Confirmation, confirmation};
use crate::ui::controls::{Choice, Control};
use crate::ui::empty_state::empty_state;
use crate::ui::form::{Field, field};
use crate::ui::link::link;
use crate::ui::page_header::{PageHeader, page_header};
use crate::ui::shell::{Frame, NavEntry, Shell, shell};
use crate::ui::table::{Column, ColumnKind};
use crate::ui::{join, recorded_text};
use crate::upload::upload;

/// The alert of an archived part.
pub(super) const ARCHIVED: &str = "This part is archived. Restore it to change it.";

/// The error at a control that got a value it does not offer.
pub(super) const NOT_AN_OPTION: &str = "this value is not one of the options. Choose one of them.";

/// The error at a checkbox that got a value it does not send.
pub(super) const NOT_A_TICK: &str = "this value is not valid. Tick the box or leave it empty.";

/// The routes of these pages. An attached file has at most `max_file_bytes`.
pub fn routes(max_file_bytes: u64) -> Router<App> {
    Router::new()
        .route(
            "/parts",
            get(list::show).merge(post(form::create, form::create_again)),
        )
        .route("/parts/new", get(form::show_new))
        .route(
            "/parts/{id}",
            get(detail::show).merge(post(form::update, form::update_again)),
        )
        .route("/parts/{id}/edit", get(form::show_edit))
        .route(
            "/parts/{id}/archive",
            get(show_archive).merge(post(archive, archive_again)),
        )
        .route("/parts/{id}/restore", post(restore, detail::restore_again))
        .route(
            "/parts/{id}/stock",
            post(stock::submit, detail::stock_again),
        )
        .route(
            "/parts/{id}/attachments",
            upload(max_file_bytes, files::add, detail::file_again),
        )
        .route(
            "/parts/{id}/attachments/{attachment_id}",
            get(files::download),
        )
        .route(
            "/parts/{id}/attachments/{attachment_id}/remove",
            get(files::show_remove).merge(post(files::remove, files::remove_again)),
        )
}

/// A search without a filter for the first page of active parts.
pub(super) fn all_parts() -> PartSearchInput {
    PartSearchInput {
        query: None,
        category: None,
        tags: Vec::new(),
        in_stock: None,
        params: Default::default(),
        supplier: None,
        sku: None,
        mpn: None,
        url: None,
        include_archived: false,
        limit: Paging::ROWS,
        offset: 0,
    }
}

/// Takes the place of a list when there is no part that is not archived. `archived` is the way to
/// the others.
pub(super) fn empty_inventory(archived: Option<Html>) -> Html {
    let add = link("/parts/new", join(&[&"Add a part"]));
    let import = link("/sharing", join(&[&"import a .buhin file"]));
    let sentences = [
        join(&[&"The inventory is empty."]),
        join(&[&add, &" or ", &import, &"."]),
    ];
    empty_state(&sentences.into_iter().chain(archived).collect::<Vec<_>>())
}

/// A column that is neither optional nor sortable.
pub(super) fn column(header: &str, kind: ColumnKind) -> Column<'_> {
    Column {
        header,
        kind,
        optional: false,
        sort: None,
    }
}

/// The cell "Manufacturer and MPN". What the part does not have is left out.
pub(super) fn maker(manufacturer: Option<&str>, mpn: Option<&str>) -> Html {
    let space = if manufacturer.is_some() && mpn.is_some() {
        " "
    } else {
        ""
    };
    let nothing = || join(&[]);
    join(&[
        &manufacturer.map_or_else(nothing, recorded_text::line),
        &space,
        &mpn.map_or_else(nothing, code),
    ])
}

/// The cell "Project" of a stock movement.
pub(super) fn project_link(slug: Option<&str>) -> Html {
    slug.map_or_else(
        || join(&[]),
        |slug| link(&format!("/projects/{slug}"), code(slug)),
    )
}

/// The part in the address.
pub(super) fn load(request: &PageRequest) -> Result<Part, Failure> {
    let part_id = request.id("id", "part")?;
    Ok(request
        .run::<PartGet>(PartGetInput { part_id })?
        .output
        .part)
}

/// The address of a part.
pub(super) fn href(part: &Part) -> String {
    format!("/parts/{}", part.id)
}

/// The breadcrumbs above a page below that of a part.
pub(super) fn parents(part: &Part) -> Vec<(String, Html)> {
    vec![
        ("/parts".to_owned(), join(&[&"Parts"])),
        (href(part), recorded_text::line(&part.name)),
    ]
}

/// A page of the section "Parts".
pub(super) struct Page<'a> {
    /// With any other than 200, the page starts with an error summary.
    pub(super) status: StatusCode,
    /// The page header as plain text.
    pub(super) title: &'a str,
    /// The page header, when it holds recorded text.
    pub(super) heading: Option<Html>,
    /// The addresses and names of the pages above. The parts list has none.
    pub(super) parents: Vec<(String, Html)>,
    /// The last of the breadcrumbs, when it is not the page header.
    pub(super) crumb: Option<&'a str>,
    pub(super) alert: Option<Html>,
    pub(super) badges: &'a [Html],
    pub(super) list_count: Option<&'a str>,
    pub(super) actions: &'a [Html],
    pub(super) content: Vec<Html>,
}

impl Page<'_> {
    pub(super) const EMPTY: Page<'static> = Page {
        status: StatusCode::OK,
        title: "",
        heading: None,
        parents: Vec::new(),
        crumb: None,
        alert: None,
        badges: &[],
        list_count: None,
        actions: &[],
        content: Vec::new(),
    };

    pub(super) fn answer(self) -> Response {
        let heading = self.heading.unwrap_or_else(|| join(&[&self.title]));
        let crumb = self
            .crumb
            .map_or_else(|| heading.clone(), |text| join(&[&text]));
        let parents: Vec<_> = self
            .parents
            .iter()
            .map(|(href, name)| (href.as_str(), name.clone()))
            .collect();
        let header = page_header(&PageHeader {
            title: heading,
            badges: self.badges,
            list_count: self.list_count,
            actions: self.actions,
        });
        let path = (!parents.is_empty()).then(|| breadcrumbs(&parents, crumb));
        let start = path.into_iter().chain(self.alert).chain([header]);
        let blocks: Vec<_> = start.chain(self.content).collect();
        let frame = Shell {
            title: self.title,
            error: !self.status.is_success(),
            frame: Frame::Site(Some(NavEntry::Parts)),
        };
        html(self.status, shell(&frame, &blocks))
    }
}

/// What the form of a part shows after a failure, or the answer that comes in its place.
///
/// An archived part has no form, so its own page says why.
pub(super) fn explain(
    request: &PageRequest,
    part: &Part,
    failure: &Failure,
    form: FormPlace<'_>,
) -> Result<Result<Problem, Response>, Failure> {
    let archived =
        Error::conflict(ConflictReason::Archived.as_str(), "the part is archived").into();
    let failure = if part.archived { &archived } else { failure };
    let form = FormPlace {
        record: Some(record(part)),
        ..form
    };
    Ok(match answer(request, failure, &form) {
        Answer::Form(problem) => Ok(problem),
        Answer::Record { status, alert } => Err(detail::refused(request, part, status, alert)?),
        Answer::Page(response) => Err(response),
    })
}

/// The answer to a request for a form of an archived part. Only for pages that are looked at: a
/// write that was sent twice has to reach its operation, which knows its key.
pub(super) fn refusal(request: &PageRequest, part: &Part) -> Result<Option<Response>, Failure> {
    if !part.archived {
        return Ok(None);
    }
    let failure = Failure::Invalid(Vec::new());
    Ok(explain(request, part, &failure, FormPlace::default())?.err())
}

fn record(part: &Part) -> Record<'_> {
    Record {
        name: &part.name,
        archived: part.archived,
    }
}

/// What the controls of a form show.
#[derive(Clone, Copy)]
pub(super) struct Fields<'a> {
    pub(super) controls: &'a [ControlPlace<'a>],
    pub(super) values: &'a Values,
    pub(super) problem: Option<&'a Problem>,
    /// After a revision conflict, what is stored now and the names of the controls that differ.
    pub(super) stored: Option<(&'a Values, &'a [&'a str])>,
}

impl<'a> Fields<'a> {
    pub(super) fn value(&self, name: &str) -> &'a str {
        self.values.get(name)
    }

    pub(super) fn error(&self, name: &str) -> Option<Html> {
        self.problem?.error(name)
    }

    /// The field of a control of the form, which gives its label.
    pub(super) fn field(
        &self,
        name: &str,
        required: bool,
        hint: Option<Html>,
        control: Control<'_>,
    ) -> Html {
        let Some(place) = self.controls.iter().find(|control| control.name == name) else {
            return join(&[]);
        };
        let stored = self
            .stored
            .filter(|(_, differing)| differing.contains(&name));
        field(&Field {
            prefix: place.prefix,
            name,
            label: place.label,
            required,
            hint,
            stored: stored.map(|(stored, _)| stored.get(name)),
            error: self.error(name),
            control,
        })
    }

    pub(super) fn text(&self, name: &str, required: bool) -> Html {
        let control = Control::Text {
            value: self.value(name),
            suggestions: &[],
        };
        self.field(name, required, None, control)
    }

    pub(super) fn number(&self, name: &str, whole: bool) -> Html {
        let control = Control::Number {
            value: self.value(name),
            whole,
        };
        self.field(name, false, None, control)
    }

    pub(super) fn textarea(&self, name: &str) -> Html {
        let value = self.value(name);
        self.field(name, false, None, Control::Textarea { value })
    }

    pub(super) fn lines(&self, name: &str, hint: &str) -> Html {
        let value = self.value(name);
        let control = Control::Lines { value };
        self.field(name, false, Some(join(&[&hint])), control)
    }

    /// A select. The first option has an empty value.
    pub(super) fn select(
        &self,
        name: &str,
        required: bool,
        hint: Option<Html>,
        options: &[Choice<'_>],
    ) -> Html {
        let selected = self.value(name);
        self.field(name, required, hint, Control::Select { options, selected })
    }
}

/// An option whose text is its value, such as a category.
pub(super) fn plain(text: &str) -> Choice<'_> {
    Choice {
        value: text,
        text,
        recorded: false,
    }
}

/// The first option of a select.
pub(super) fn first_choice(text: &str) -> Choice<'_> {
    Choice {
        value: "",
        text,
        recorded: false,
    }
}

/// A confirmation page (DESIGN section 5.4).
pub(super) struct Question<'a> {
    /// The page header around the name of the record.
    pub(super) before: &'a str,
    pub(super) name: &'a str,
    pub(super) after: &'a str,
    pub(super) sentence: &'a str,
    /// The text of the button.
    pub(super) button: &'a str,
    /// What did not happen when it fails.
    pub(super) not_done: &'a str,
    /// The page that "Cancel" leads to and the pages above it.
    pub(super) parents: Vec<(String, Html)>,
}

/// Shows a confirmation page, also again after a failure.
pub(super) fn confirm(
    request: &PageRequest,
    part: &Part,
    question: Question<'_>,
    failure: Option<&Failure>,
) -> Result<Response, Failure> {
    let mut status = StatusCode::OK;
    let mut alert = None;
    let mut key = request.submitted_key().to_owned();
    if let Some(failure) = failure {
        let form = FormPlace {
            not_done: question.not_done,
            ..FormPlace::default()
        };
        match explain(request, part, failure, form)? {
            Ok(problem) => (status, alert) = (problem.status, Some(problem.alert)),
            Err(answer) => return Ok(answer),
        }
    } else {
        if let Some(answer) = refusal(request, part)? {
            return Ok(answer);
        }
        key = request.new_key()?;
    }
    let cancel = question
        .parents
        .last()
        .map_or_else(|| href(part), |(href, _)| href.clone());
    let content = confirmation(&Confirmation {
        sentence: join(&[&question.sentence]),
        action: request.at().path,
        csrf: request.csrf(),
        idempotency_key: &key,
        text: question.button,
        cancel: &cancel,
    });
    let Question {
        before,
        name,
        after,
        ..
    } = question;
    Ok(Page {
        status,
        title: &format!("{before}“{name}”{after}"),
        heading: Some(join(&[
            &before,
            &"“",
            &recorded_text::line(name),
            &"”",
            &after,
        ])),
        parents: question.parents,
        crumb: Some(question.button),
        alert,
        content: vec![content],
        ..Page::EMPTY
    }
    .answer())
}

fn archive_page(request: &PageRequest, failure: Option<&Failure>) -> Result<Response, Failure> {
    let part = load(request)?;
    let question = Question {
        before: "Archive ",
        name: &part.name,
        after: "?",
        sentence: "It disappears from searches and cannot be changed until you restore it. Its \
                   stock and history are kept.",
        button: "Archive part",
        not_done: "the part was not archived",
        parents: parents(&part),
    };
    confirm(request, &part, question, failure)
}

fn show_archive(request: &PageRequest) -> Result<Response, Failure> {
    archive_page(request, None)
}

fn archive_again(
    request: &PageRequest,
    _: &Values,
    failure: &Failure,
) -> Result<Response, Failure> {
    archive_page(request, Some(failure))
}

fn archive(request: &PageRequest, _: &Values) -> Result<Response, Failure> {
    set_archived(request, true, Notice::Archived)
}

fn restore(request: &PageRequest, _: &Values) -> Result<Response, Failure> {
    set_archived(request, false, Notice::Restored)
}

fn set_archived(
    request: &PageRequest,
    archived: bool,
    notice: Notice,
) -> Result<Response, Failure> {
    let part_id = request.id("id", "part")?;
    let input = PartArchiveInput { part_id, archived };
    let part = request.run::<PartArchive>(input)?.output.part;
    Ok(redirect(href(&part), notice)?)
}

/// The size limit of an uploaded file in the words of the pages.
pub(super) fn size_limit() -> String {
    format!("{} MiB", validate::MAX_FILE_BYTES / (1024 * 1024))
}

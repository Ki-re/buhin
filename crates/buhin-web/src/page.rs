//! What a page is made of: a route, calls of operations and components.
//!
//! A page gives [`get`] a function that shows it, and [`post`] (or
//! [`upload`](crate::upload::upload)) one that does the write and one that shows the form again.
//! They run in the pool for blocking calls, with one handle on the store for each request.

use std::fmt::Display;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::rejection::RawPathParamsRejection;
use axum::extract::{Form, FromRequest, RawPathParams, Request, State};
use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::http::{HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::MethodRouter;
use buhin_core::home::Home;
use buhin_core::op::{CallMeta, Op, OpKind, Paths, Reply};
use buhin_core::{Buhin, Env, Error, Result, call_with_stand_in, validate};
use maud::Html;
use tokio::time::timeout;

use crate::app::{App, blocking, random_hex, same_secret};
use crate::problem::{self, At};
use crate::ui::alert::{Alert, alert};
use crate::ui::join;
use crate::ui::pagination::{Pagination, pagination};

/// The actor of every write of a page.
const ACTOR: &str = "web";

/// Far more than any form of a page has. Each field costs memory, however short it is.
pub(crate) const MAX_FIELDS: usize = 1000;

/// How long a form may take to arrive, and how long an upload may send nothing.
const PATIENCE: Duration = Duration::from_secs(60);

/// Why a request did not do what it asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// An operation refused, or something in this process failed.
    Op(Error),
    /// The page found these before it called an operation. Each is an `invalid_input`.
    Invalid(Vec<Error>),
    /// The CSRF token is missing or old.
    Csrf,
    /// The uploaded file is larger than the limit, in bytes.
    TooLarge(u64),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Op(error)
    }
}

/// The names and values of a query or a form.
#[derive(Debug, Clone, Default)]
pub struct Values(Vec<(String, String)>);

impl Values {
    pub(crate) fn push(&mut self, name: String, value: &str) {
        // A browser sends each line break of a textarea as CR LF; the store has LF.
        self.0
            .push((name, value.replace("\r\n", "\n").replace('\r', "\n")));
    }

    /// The value, or nothing when it was not sent.
    pub fn get(&self, name: &str) -> &str {
        self.0
            .iter()
            .find(|(one, _)| one == name)
            .map_or("", |(_, value)| value)
    }

    /// The value, unless it is blank or was not sent.
    pub fn optional(&self, name: &str) -> Option<&str> {
        Some(self.get(name)).filter(|value| !value.trim().is_empty())
    }
}

impl From<Vec<(String, String)>> for Values {
    fn from(pairs: Vec<(String, String)>) -> Self {
        let mut values = Self::default();
        for (name, value) in pairs {
            values.push(name, &value);
        }
        values
    }
}

/// What is known of a request before its body is read.
pub(crate) struct Incoming {
    app: App,
    method: Method,
    uri: Uri,
    params: Values,
}

impl Incoming {
    pub(crate) fn new(
        app: App,
        params: &Result<RawPathParams, RawPathParamsRejection>,
        request: &Request,
    ) -> Option<Self> {
        let params = params.as_ref().ok()?;
        Some(Self {
            app,
            method: request.method().clone(),
            uri: request.uri().clone(),
            params: params
                .iter()
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect::<Vec<_>>()
                .into(),
        })
    }

    pub(crate) fn app(&self) -> &App {
        &self.app
    }

    pub(crate) fn at(&self) -> At<'_> {
        At {
            path: self.uri.path(),
            write: !(self.method == Method::GET || self.method == Method::HEAD),
        }
    }
}

/// A request and the store it works on.
pub struct PageRequest {
    incoming: Incoming,
    query: Values,
    key: Option<String>,
    buhin: Buhin,
}

impl PageRequest {
    fn open(incoming: Incoming, key: Option<String>) -> Result<Self> {
        let query = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(&incoming.uri)
            .map(|query| query.0)
            .unwrap_or_default();
        Ok(Self {
            query: query.into(),
            key,
            buhin: buhin_core::open(incoming.app.home())?,
            incoming,
        })
    }

    /// Calls an operation without a path, a write with the idempotency key of the form. A page that
    /// is only looked at cannot write.
    pub fn run<O: Op<Env>>(&self, input: O::Input) -> Result<Reply<O::Output>> {
        if O::PATHS != Paths::None {
            return Err(Error::internal(format!(
                "a page called `{}`, which takes a path, without a file",
                O::NAME
            )));
        }
        self.buhin.run::<O>(input, &self.meta::<O>()?)
    }

    /// The same for an operation with a path. `file` is a temporary file of this server; the path
    /// in `input` is only a name.
    pub fn run_with_file<O: Op<Env>>(&self, file: &Path, input: O::Input) -> Result<O::Output> {
        let meta = self.meta::<O>()?;
        let unusable = |error: serde_json::Error| {
            Error::internal(format!("cannot pass on the data of `{}`: {error}", O::NAME))
        };
        let input = serde_json::to_value(input).map_err(unusable)?;
        let file = Some(file.to_owned());
        let output = call_with_stand_in(&self.buhin, O::NAME, input, &meta, file)?;
        serde_json::from_value(output).map_err(unusable)
    }

    fn meta<O: Op<Env>>(&self) -> Result<CallMeta> {
        if O::KIND != OpKind::Read && !self.at().write {
            let message = format!(
                "a page called `{}`, which writes, for a GET request",
                O::NAME
            );
            return Err(Error::internal(message));
        }
        Ok(CallMeta {
            actor: ACTOR.to_owned(),
            idempotency_key: self.key.clone(),
        })
    }

    /// A part of the address, such as `id` in `/parts/{id}`.
    pub fn param(&self, name: &str) -> &str {
        self.incoming.params.get(name)
    }

    /// An id in the address. One that is malformed names a record of this kind that does not
    /// exist.
    pub fn id<T: FromStr>(&self, name: &str, kind: &str) -> Result<T> {
        let id = self.param(name);
        id.parse().map_err(|_| Error::not_found(kind, id))
    }

    /// The query of the address.
    pub fn query(&self) -> &Values {
        &self.query
    }

    /// The token for the hidden field `csrf`.
    pub fn csrf(&self) -> &str {
        self.incoming.app.csrf()
    }

    /// The submitted idempotency key, for the form that is shown again. Empty when the page is
    /// only looked at, and for an upload.
    pub fn submitted_key(&self) -> &str {
        self.key.as_deref().unwrap_or_default()
    }

    /// A new idempotency key, for a form that nobody has filled in yet.
    pub fn new_key(&self) -> Result<String> {
        random_hex()
    }

    /// The paths of the store, for a [`TempFile`](crate::temp::TempFile).
    pub fn home(&self) -> &Home {
        self.incoming.app.home()
    }

    pub(crate) fn at(&self) -> At<'_> {
        self.incoming.at()
    }
}

/// The route of a page that is looked at. A failure it returns becomes the error page.
pub fn get<S>(show: S) -> MethodRouter<App>
where
    S: Fn(&PageRequest) -> Result<Response, Failure> + Clone + Send + Sync + 'static,
{
    axum::routing::get(move |State(app), params: Result<_, _>, request: Request| {
        let incoming = Incoming::new(app, &params, &request);
        async move {
            match incoming {
                Some(incoming) => respond(incoming, None, show).await,
                None => problem::no_page(StatusCode::NOT_FOUND),
            }
        }
    })
}

/// The route of a form. `submit` runs only when the CSRF token and the idempotency key are
/// right. `again` shows the form with the entered values and the failure, which
/// [`problem::answer`] explains; a failure of its own becomes the error page.
pub fn post<S, A>(submit: S, again: A) -> MethodRouter<App>
where
    S: Fn(&PageRequest, &Values) -> Result<Response, Failure> + Clone + Send + Sync + 'static,
    A: Fn(&PageRequest, &Values, &Failure) -> Result<Response, Failure>
        + Clone
        + Send
        + Sync
        + 'static,
{
    axum::routing::post(
        move |State(app), params: Result<_, _>, request: Request| async move {
            let Some(incoming) = Incoming::new(app, &params, &request) else {
                return problem::no_page(StatusCode::NOT_FOUND);
            };
            let values = match read_form(request).await {
                Ok(values) => values,
                Err(status) => return problem::refused(status),
            };
            // No page renders a form without one. Without it, a second submit would be a second
            // write.
            let key = values.get("idempotency_key").to_owned();
            if validate::idempotency_key("idempotency_key", &key).is_err() {
                return problem::refused(StatusCode::BAD_REQUEST);
            }
            let is_ours = has_csrf(&values, incoming.app.csrf());
            respond(incoming, Some(key), move |request| {
                let result = match is_ours {
                    true => submit(request, &values),
                    false => Err(Failure::Csrf),
                };
                result.or_else(|failure| again(request, &values, &failure))
            })
            .await
        },
    )
}

pub(crate) fn has_csrf(values: &Values, token: &str) -> bool {
    same_secret(values.get("csrf"), token)
}

/// Stops waiting for a client that does not send.
pub(crate) async fn in_time<T>(received: impl Future<Output = T>) -> Result<T, StatusCode> {
    let late = |_| StatusCode::REQUEST_TIMEOUT;
    timeout(PATIENCE, received).await.map_err(late)
}

/// Reads a URL-encoded body, or says why it is refused.
pub(crate) async fn read_form(request: Request) -> Result<Values, StatusCode> {
    let (parts, body) = request.into_parts();
    let raw = Request::from_parts(parts.clone(), body);
    let raw = in_time(Bytes::from_request(raw, &()))
        .await?
        .map_err(|rejection| rejection.status())?;
    // Counted before they are parsed, which makes two texts of each.
    if raw.split(|byte| *byte == b'&').count() > MAX_FIELDS {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let request = Request::from_parts(parts, Body::from(raw));
    Form::<Vec<(String, String)>>::from_request(request, &())
        .await
        .map(|Form(pairs)| pairs.into())
        .map_err(|rejection| rejection.status())
}

/// Runs `work` where it may block. An error or a panic becomes the error page.
pub(crate) async fn respond(
    incoming: Incoming,
    key: Option<String>,
    work: impl FnOnce(&PageRequest) -> Result<Response, Failure> + Send + 'static,
) -> Response {
    let uri = incoming.uri.clone();
    let write = incoming.at().write;
    let result = blocking(move || {
        let request = PageRequest::open(incoming, key)?;
        work(&request)
    })
    .await;
    let at = At {
        path: uri.path(),
        write,
    };
    result.unwrap_or_else(|failure| problem::error_page(&failure, at))
}

/// A page as the answer.
pub fn html(status: StatusCode, page: Html) -> Response {
    let media_type = [(CONTENT_TYPE, "text/html; charset=utf-8")];
    (status, media_type, page.into_string()).into_response()
}

/// What a success alert says (DESIGN section 5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// A record was added or changed.
    Saved,
    /// A part or project was archived.
    Archived,
    /// A part or project was restored.
    Restored,
    /// An offer, file or BOM line was removed.
    Removed,
    /// An offer was retired because something refers to it.
    Retired,
    /// A stock movement was recorded.
    StockRecorded,
    /// A count was equal to the stock.
    StockUnchanged,
    /// The parts of a BOM were taken.
    Allocated,
}

impl Notice {
    const ALL: [Self; 8] = [
        Self::Saved,
        Self::Archived,
        Self::Restored,
        Self::Removed,
        Self::Retired,
        Self::StockRecorded,
        Self::StockUnchanged,
        Self::Allocated,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::Archived => "archived",
            Self::Restored => "restored",
            Self::Removed => "removed",
            Self::Retired => "retired",
            Self::StockRecorded => "stock-recorded",
            Self::StockUnchanged => "stock-unchanged",
            Self::Allocated => "allocated",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::Saved => "Saved.",
            Self::Archived => "Archived.",
            Self::Restored => "Restored.",
            Self::Removed => "Removed.",
            Self::Retired => {
                "The offer is kept as retired, because stock movements or BOM lines refer to it."
            }
            Self::StockRecorded => "Stock change recorded.",
            Self::StockUnchanged => "The count matches the stock. Nothing was recorded.",
            Self::Allocated => "The parts were taken from stock.",
        }
    }
}

/// The address of a page of this server with a query, for links to a list with its filters.
/// `path` is used as it is; names and values are encoded, and empty values are left out.
pub fn href(path: &str, query: &[(&str, &str)]) -> String {
    let query: Vec<_> = query
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| format!("{}={}", percent_encoded(name), percent_encoded(value)))
        .collect();
    if query.is_empty() {
        return path.to_owned();
    }
    format!("{path}?{}", query.join("&"))
}

/// The page of a list that an address asks for (DESIGN section 3.13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paging {
    number: u32,
}

impl Paging {
    /// The rows of a page, which is the `limit` of the operation.
    pub const ROWS: u32 = 50;

    /// Reads the parameter `page`. What is not a positive number is the first page.
    pub fn of(query: &Values) -> Self {
        let text = query.get("page");
        let is_number = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        // A number that is too large is a page after the last one too.
        let number = text
            .parse()
            .unwrap_or(if is_number { u32::MAX } else { 1 })
            .max(1);
        Self { number }
    }

    /// The rows before this page, which is the `offset` of the operation.
    pub fn offset(self) -> u32 {
        (self.number - 1).saturating_mul(Self::ROWS)
    }

    /// The links to the pages before and after this one. `filters` are the other parameters of
    /// the list at `path`, and `total` is the number of rows on all pages.
    pub fn links(self, path: &str, filters: &[(&str, &str)], total: i64) -> Html {
        let total = u64::try_from(total).unwrap_or_default();
        let before = u64::from(self.offset());
        let last = total.min(before + u64::from(Self::ROWS));
        let page = |number: u32| {
            let number = number.to_string();
            href(path, &[filters, &[("page", &number)]].concat())
        };
        let previous = (self.number > 1).then(|| page(self.number - 1));
        let next = (last < total).then(|| page(self.number.saturating_add(1)));
        pagination(&Pagination {
            first: before + 1,
            last,
            total,
            previous: previous.as_deref(),
            next: next.as_deref(),
        })
    }
}

/// Encodes every byte that has a meaning in an address or a header.
pub(crate) fn percent_encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// The answer to a write that succeeded: `target` is loaded and shows the notice.
pub fn redirect(target: impl Display, notice: Notice) -> Result<Response> {
    let location = format!("{target}?notice={}", notice.code());
    let is_ours = location.starts_with('/') && !location.starts_with("//");
    HeaderValue::try_from(&location)
        .ok()
        .filter(|_| is_ours && !location.contains('\\'))
        .map(see_other)
        .ok_or_else(|| Error::internal("a redirect must lead to a page of this server"))
}

pub(crate) fn see_other(location: HeaderValue) -> Response {
    (StatusCode::SEE_OTHER, [(LOCATION, location)]).into_response()
}

/// The success alert that a redirect asked for, if any.
pub fn notice_alert(query: &Values) -> Option<Html> {
    let code = query.get("notice");
    let notice = Notice::ALL.into_iter().find(|one| one.code() == code)?;
    Some(alert(Alert::Success, join(&[&notice.text()]), &[]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{attribute, elements, text};

    #[test]
    fn a_notice_goes_through_the_address() {
        for notice in Notice::ALL {
            let response = redirect("/parts", notice).unwrap();
            assert_eq!(response.status(), StatusCode::SEE_OTHER);
            let location = response.headers()[LOCATION].to_str().unwrap();
            let uri = location.parse::<Uri>().unwrap();
            assert_eq!(uri.path(), "/parts");
            let query = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(&uri);
            let alert = notice_alert(&query.unwrap().0.into()).unwrap();
            assert_eq!(text(&alert, ".alert-success > .alert-title"), notice.text());
        }
        for query in [vec![], vec![("notice".to_owned(), "x".to_owned())]] {
            assert!(notice_alert(&query.into()).is_none());
        }
    }

    #[test]
    fn the_notices_are_those_of_the_design() {
        // A copy of the table in DESIGN section 5.3.
        let retired =
            "The offer is kept as retired, because stock movements or BOM lines refer to it.";
        let unchanged = "The count matches the stock. Nothing was recorded.";
        let table = [
            ("saved", "Saved."),
            ("archived", "Archived."),
            ("restored", "Restored."),
            ("removed", "Removed."),
            ("retired", retired),
            ("stock-recorded", "Stock change recorded."),
            ("stock-unchanged", unchanged),
            ("allocated", "The parts were taken from stock."),
        ];
        let notices = Notice::ALL.map(|notice| (notice.code(), notice.text()));
        assert_eq!(notices, table);
    }

    #[test]
    fn a_query_is_read_back_as_it_was_written() {
        let supplier = "C++ & Co #1 = 5 % ñ?/\"";
        let query = [
            ("supplier", supplier),
            ("tag", ""),
            ("a&b", "x"),
            ("page", "2"),
        ];
        let address = href("/parts", &query);
        let uri = address.parse::<Uri>().unwrap();
        assert_eq!(uri.path(), "/parts");
        let read = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(&uri).unwrap();
        assert_eq!(read.0.len(), 3, "the empty value is left out");
        let values = Values::from(read.0);
        for (name, value) in query {
            assert_eq!(values.get(name), value);
        }
        assert_eq!(href("/parts", &[("tag", "")]), "/parts");
    }

    #[test]
    fn a_page_of_a_list_is_a_positive_number() {
        let paging = |text: &str| Paging::of(&vec![("page".to_owned(), text.to_owned())].into());
        for (text, offset) in [
            ("", 0),
            ("0", 0),
            ("1", 0),
            ("x", 0),
            ("-2", 0),
            ("2.5", 0),
            ("2", 50),
            ("007", 300),
            // The offset would not fit, and the page number itself would not.
            ("99999999", u32::MAX),
            ("99999999999999999999", u32::MAX),
        ] {
            assert_eq!(paging(text).offset(), offset, "{text}");
        }
        let links = |text: &str, total| {
            let filters = [("status", "all"), ("query", "")];
            let markup = paging(text).links("/projects", &filters, total);
            let address = |rel: &str| {
                let selector = format!("[rel={rel}]");
                match elements(&markup, &selector) {
                    0 => String::new(),
                    _ => attribute(&markup, &selector, "href").unwrap(),
                }
            };
            (address("prev"), address("next"), text_of(&markup))
        };
        let (first, third) = ("/projects?status=all&page=1", "/projects?status=all&page=3");
        let none = String::new;
        assert_eq!(links("1", 50), (none(), none(), none()));
        assert_eq!(
            links("2", 100),
            (first.into(), none(), "51 to 100 of 100".into())
        );
        assert_eq!(
            links("2", 101),
            (first.into(), third.into(), "51 to 100 of 101".into())
        );
        let (_, second, rows) = links("1", 51);
        assert_eq!(second, "/projects?status=all&page=2");
        assert_eq!(rows, "1 to 50 of 51");
    }

    fn text_of(pagination: &Html) -> String {
        match elements(pagination, "nav") {
            0 => String::new(),
            _ => text(pagination, "nav > p"),
        }
    }

    #[test]
    fn a_redirect_stays_on_this_server() {
        for target in [
            "",
            "parts",
            "//evil.example",
            "https://evil.example",
            "/\\evil",
            "/a\nb",
        ] {
            assert!(redirect(target, Notice::Saved).is_err(), "{target}");
        }
    }

    #[test]
    fn values_have_the_line_breaks_of_the_store() {
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let values = Values::from(vec![
            pair("notes", "a\r\nb\rc\nd"),
            pair("notes", "second"),
            pair("blank", " \r\n"),
        ]);
        assert_eq!(values.get("notes"), "a\nb\nc\nd");
        assert_eq!(values.optional("notes"), Some("a\nb\nc\nd"));
        assert_eq!(values.get("other"), "");
        assert_eq!(values.optional("other"), None);
        assert_eq!(values.optional("blank"), None);
    }
}

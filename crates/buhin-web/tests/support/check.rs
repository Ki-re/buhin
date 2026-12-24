//! Checks one rendered page against the rules P1 to P33 of `docs/DESIGN.md`, section 8.1.
//!
//! A page test renders the page, says what the rules cannot see in the document, and
//! asserts:
//!
//! ```ignore
//! mod support;
//! use support::check::{Page, assert_page_ok};
//!
//! assert_page_ok(&Page::new("/parts?query=10k", &html));
//! assert_page_ok(&Page { archived: true, ..Page::new("/parts/0193…", &html) });
//! ```
//!
//! Each rule is the function named by its id. Of the rules that describe one page rather
//! than every page, this module checks the part that one document shows:
//!
//! | Rule | Checked here | Left to the test of the page |
//! |---|---|---|
//! | P26 | No option is a part that the page links as a line | The option of a line that the page does not link |
//! | P27 | The description list with "Part" comes first | That it names the right part, once |
//! | P31 | The form, "Cancel", and no such form elsewhere | GET changes nothing |
//! | P32 | No `offer_id` when a line is added | The round trip of notes and pin |
//! | P33 | Projects and offers have distinct option texts | The limit of 500 and its hint |
//! | P28 to P30, P34, P35 | Nothing: they need the store or the status | Everything |

use std::collections::HashSet;
use std::fmt;

use scraper::{ElementRef, Html, Node};

/// A rendered page, with the facts that its document does not show.
pub struct Page<'a> {
    /// The complete document.
    pub html: &'a str,
    /// The path of the request that was answered with this page, also for a POST.
    pub path: &'a str,
    /// The query of that request without the `?`; empty when there is none.
    pub query: &'a str,
    /// It is the login page, at whatever address it was answered.
    pub login: bool,
    /// It is a confirmation page of section 5.4, also with an error summary. False when an
    /// archived record refused it and the record's page came instead.
    pub confirmation: bool,
    /// It is a page of an archived part or project. On a BOM page this is the state of the
    /// project, not of the part.
    pub archived: bool,
    /// It shows test data in which every free text field holds `<b title="x">&'`.
    /// False on a page that shows no stored text, such as an empty form or the login.
    pub hostile: bool,
}

impl<'a> Page<'a> {
    /// An ordinary page: every flag is false. `url` is a path with an optional query.
    pub fn new(url: &'a str, html: &'a str) -> Self {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        Page {
            html,
            path,
            query,
            login: false,
            confirmation: false,
            archived: false,
            hostile: false,
        }
    }
}

/// A broken rule.
#[derive(Debug)]
pub struct Violation {
    /// The id of the rule in section 8.1, such as `P7`.
    pub rule: &'static str,
    /// What is wrong.
    pub message: String,
    /// The start tag of the element, at most 200 characters; empty when the rule is about
    /// the whole page.
    pub markup: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.rule, self.message)?;
        if !self.markup.is_empty() {
            write!(f, ": {}", self.markup)?;
        }
        Ok(())
    }
}

/// Every broken rule of a page, in the order of the rules. Never panics.
pub fn check_page(page: &Page) -> Vec<Violation> {
    let html = Html::parse_document(page.html);
    let doc = Doc {
        page,
        parse_errors: &html.errors,
        elements: html
            .tree
            .root()
            .descendants()
            .filter_map(ElementRef::wrap)
            .collect(),
    };
    let mut violations = Vec::new();
    for &(rule, check) in RULES {
        let mut report = Report {
            rule,
            violations: &mut violations,
        };
        check(&doc, &mut report);
    }
    violations
}

/// Panics when the page breaks a rule and lists every violation, one per line.
#[track_caller]
pub fn assert_page_ok(page: &Page) {
    let violations: String = check_page(page).iter().map(|v| format!("\n{v}")).collect();
    assert!(
        violations.is_empty(),
        "{}{}{} breaks docs/DESIGN.md section 8.1:{violations}",
        page.path,
        if page.query.is_empty() { "" } else { "?" },
        page.query
    );
}

type Rule = fn(&Doc, &mut Report);

const RULES: &[(&str, Rule)] = &[
    ("P1", p1),
    ("P2", p2),
    ("P3", p3),
    ("P4", p4),
    ("P5", p5),
    ("P6", p6),
    ("P7", p7),
    ("P8", p8),
    ("P9", p9),
    ("P10", p10),
    ("P11", p11),
    ("P12", p12),
    ("P13", p13),
    ("P14", p14),
    ("P15", p15),
    ("P16", p16),
    ("P17", p17),
    ("P18", p18),
    ("P19", p19),
    ("P20", p20),
    ("P21", p21),
    ("P22", p22),
    ("P23", p23),
    ("P24", p24),
    ("P25", p25),
    ("P26", p26),
    ("P27", p27),
    ("P31", p31),
    ("P32", p32),
    ("P33", p33),
];

// The tables of the document.

/// Section 3.7: the prefixes of form ids.
const PREFIXES: &[&str] = &[
    "filter", "part", "offer", "project", "line", "stock", "file", "take", "import", "export",
    "login",
];

/// Section 5.5, rule 2: the htmx attributes with a fixed value. `hx-get` is the other one.
const HTMX: &[(&str, &str)] = &[
    ("hx-target", "#list"),
    ("hx-select", "#list"),
    ("hx-select-oob", "#list-count:innerHTML"),
    ("hx-swap", "outerHTML"),
    ("hx-push-url", "true"),
    ("hx-indicator", "#list-loading"),
];

/// Section 4, first table: the pages, all answered to GET.
const PAGES: &[&str] = &[
    "/",
    "/parts",
    "/parts/new",
    "/parts/{id}/edit",
    "/parts/{id}",
    "/parts/{id}/offers/new",
    "/parts/{id}/offers/{offer_id}",
    "/parts/{id}/archive",
    "/parts/{id}/offers/{offer_id}/remove",
    "/parts/{id}/attachments/{attachment_id}/remove",
    "/stock",
    "/projects",
    "/new-project",
    "/projects/{slug}/edit",
    "/projects/{slug}",
    "/projects/{slug}/bom/new",
    "/projects/{slug}/bom/{part_id}",
    "/projects/{slug}/archive",
    "/projects/{slug}/bom/{part_id}/remove",
    "/suppliers",
    "/sharing",
    "/login",
];

/// Section 4.12: the addresses of writes.
const POSTS: &[&str] = &[
    "/parts",
    "/parts/{id}",
    "/parts/{id}/archive",
    "/parts/{id}/restore",
    "/parts/{id}/stock",
    "/parts/{id}/attachments",
    "/parts/{id}/attachments/{attachment_id}/remove",
    "/parts/{id}/offers",
    "/parts/{id}/offers/{offer_id}",
    "/parts/{id}/offers/{offer_id}/remove",
    "/projects",
    "/projects/{slug}",
    "/projects/{slug}/archive",
    "/projects/{slug}/restore",
    "/projects/{slug}/bom",
    "/projects/{slug}/bom/{part_id}",
    "/projects/{slug}/bom/{part_id}/remove",
    "/projects/{slug}/take",
    "/sharing/import",
    "/sharing/check",
    "/login",
];

/// Section 4.12: the addresses of downloads, answered to GET.
const DOWNLOADS: &[&str] = &[
    "/parts/{id}/attachments/{attachment_id}",
    "/parts/{id}/package",
    "/projects/{slug}/bom/export",
    "/sharing/export",
];

/// Sections 3.1 and 4.12: the three files under `/static/`.
const STATIC: &[&str] = &[
    "/static/logo.svg",
    "/static/buhin.css",
    "/static/htmx.min.js",
];

/// Section 4.13: the query parameters of each address.
const QUERY: &[(&str, &[&str])] = &[
    (
        "/parts",
        &[
            "query", "category", "in_stock", "supplier", "tag", "param", "min", "max", "archived",
            "page",
        ],
    ),
    ("/stock", &["part", "project", "page"]),
    ("/projects", &["status", "page"]),
    ("/suppliers", &["page"]),
    (
        "/projects/{slug}",
        &["sort", "dir", "builds", "currency", "notice"],
    ),
    (
        "/projects/{slug}/bom/export",
        &["builds", "currency", "format"],
    ),
    ("/projects/{slug}/bom/new", &["query"]),
    ("/sharing/export", &["parts", "project", "include_stock"]),
    // The redirect targets of section 4.12 are this page and that of a project.
    ("/parts/{id}", &["notice"]),
];

/// Section 5.4: the address of each confirmation page, and where "Cancel" leads. The second
/// is always a beginning of the first.
const CANCEL: &[(&str, &str)] = &[
    ("/parts/{id}/archive", "/parts/{id}"),
    ("/projects/{slug}/archive", "/projects/{slug}"),
    (
        "/parts/{id}/offers/{offer_id}/remove",
        "/parts/{id}/offers/{offer_id}",
    ),
    (
        "/projects/{slug}/bom/{part_id}/remove",
        "/projects/{slug}/bom/{part_id}",
    ),
    (
        "/parts/{id}/attachments/{attachment_id}/remove",
        "/parts/{id}",
    ),
];

/// Section 8.2: the classes.
const CLASSES: &[&str] = &[
    "actions",
    "alert",
    "alert-danger",
    "alert-info",
    "alert-success",
    "alert-title",
    "alert-warning",
    "attachment-list",
    "attachment-meta",
    "attachment-preview",
    "badge",
    "badge-danger",
    "badge-warning",
    "breadcrumbs",
    "button",
    "button-danger",
    "button-primary",
    "button-small",
    "cell-actions",
    "cell-location",
    "cell-number",
    "cell-optional",
    "choice",
    "choices",
    "code-block",
    "description-list",
    "disclosure",
    "empty-state",
    "field",
    "field-error",
    "field-group",
    "field-hint",
    "filter-form",
    "form",
    "input",
    "input-lines",
    "input-number",
    "list-loading",
    "page",
    "page-header",
    "page-title",
    "pagination",
    "panel",
    "panel-header",
    "recorded-text",
    "sentence",
    "site-footer",
    "site-header",
    "site-logo",
    "site-name",
    "site-nav",
    "skip-link",
    "split",
    "stack",
    "stat",
    "stats",
    "table",
    "table-scroll",
    "visually-hidden",
];

/// Section 8.1: the text in every free text field of the hostile test data.
const HOSTILE: &str = r#"<b title="x">&'"#;

/// The other whole forms in which a page shows it: inside the JSON of the extra data
/// (section 3.17), and as a file name after `normalize::safe_filename` (ARCHITECTURE
/// section 4).
const HOSTILE_FORMS: &[&str] = &[HOSTILE, r#"<b title=\"x\">&'"#, "_b title=_x__&'"];

/// A piece that survives escaping twice, a quote that ends the attribute, and
/// `safe_filename`. It occurs only as part of a whole form, unless the text is damaged.
const HOSTILE_PIECE: &str = "b title=";

// Reading the document.

type Element<'a> = ElementRef<'a>;

struct Doc<'a> {
    page: &'a Page<'a>,
    parse_errors: &'a [std::borrow::Cow<'static, str>],
    /// Every element, in source order.
    elements: Vec<Element<'a>>,
}

impl<'a> Doc<'a> {
    fn all<'n>(&self, names: &'n [&str]) -> impl Iterator<Item = Element<'a>> {
        let elements = self.elements.iter().copied();
        elements.filter(move |el| names.contains(&name(*el)))
    }

    fn with_class<'n>(&self, class: &'n str) -> impl Iterator<Item = Element<'a>> {
        let elements = self.elements.iter().copied();
        elements.filter(move |el| has_class(*el, class))
    }

    fn by_id(&self, id: &str) -> Option<Element<'a>> {
        let mut elements = self.elements.iter().copied();
        elements.find(|el| el.attr("id") == Some(id))
    }

    fn controls(&self) -> impl Iterator<Item = Element<'a>> {
        self.elements.iter().copied().filter(|el| is_control(*el))
    }

    fn post_forms(&self) -> impl Iterator<Item = Element<'a>> {
        self.all(&["form"]).filter(|form| is_post(*form))
    }

    /// The text of the first `<title>`, if there is one.
    fn title(&self) -> Option<String> {
        self.all(&["title"]).next().map(text)
    }

    /// Whether an error summary links to the element with this id.
    fn alert_links_to(&self, id: &str) -> bool {
        self.with_class("alert-danger")
            .flat_map(|alert| alert.descendent_elements())
            .any(|el| name(el) == "a" && fragment(el) == Some(id))
    }
}

struct Report<'v> {
    rule: &'static str,
    violations: &'v mut Vec<Violation>,
}

impl Report<'_> {
    fn page(&mut self, message: impl Into<String>) {
        self.violations.push(Violation {
            rule: self.rule,
            message: message.into(),
            markup: String::new(),
        });
    }

    fn at(&mut self, el: Element, message: impl Into<String>) {
        self.page(message);
        if let Some(violation) = self.violations.last_mut() {
            // The debug form of an element is its start tag with line breaks escaped.
            violation.markup = format!("{:?}", el.value()).chars().take(200).collect();
        }
    }
}

fn name(el: Element<'_>) -> &str {
    el.value().name()
}

fn has_class(el: Element, class: &str) -> bool {
    el.value().classes().any(|c| c == class)
}

fn ancestors<'a>(el: Element<'a>) -> impl Iterator<Item = Element<'a>> {
    el.ancestors().filter_map(ElementRef::wrap)
}

fn closest<'a>(el: Element<'a>, element: &str) -> Option<Element<'a>> {
    ancestors(el).find(|parent| name(*parent) == element)
}

/// The words of an attribute that holds a list, such as `aria-describedby`.
fn words<'a>(el: Element<'a>, attr: &str) -> impl Iterator<Item = &'a str> {
    el.attr(attr).unwrap_or_default().split_ascii_whitespace()
}

fn text(el: Element) -> String {
    el.text().collect()
}

/// The text without the descendants that are hidden from assistive technology.
fn visible_text(el: Element) -> String {
    el.descendants()
        .filter(|node| {
            !node
                .ancestors()
                .take_while(|parent| *parent != *el)
                .filter_map(ElementRef::wrap)
                .any(|parent| parent.attr("aria-hidden") == Some("true"))
        })
        .filter_map(|node| node.value().as_text().map(|text| &**text))
        .collect()
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// Whether an attribute whose value HTML compares without letter case has this value.
fn attr_is(el: Element, attr: &str, value: &str) -> bool {
    el.attr(attr).is_some_and(|v| v.eq_ignore_ascii_case(value))
}

fn is_hidden_input(el: Element) -> bool {
    name(el) == "input" && attr_is(el, "type", "hidden")
}

/// Rule P21: an `input` other than hidden, a `select` or a `textarea`.
fn is_control(el: Element) -> bool {
    matches!(name(el), "input" | "select" | "textarea") && !is_hidden_input(el)
}

fn is_radio(el: Element) -> bool {
    name(el) == "input" && attr_is(el, "type", "radio")
}

fn is_post(form: Element) -> bool {
    attr_is(form, "method", "post")
}

fn is_file_input(el: Element) -> bool {
    name(el) == "input" && attr_is(el, "type", "file")
}

fn is_multipart(form: Element) -> bool {
    attr_is(form, "enctype", "multipart/form-data")
}

/// The id in `href="#id"`.
fn fragment<'a>(el: Element<'a>) -> Option<&'a str> {
    el.attr("href")?.strip_prefix('#')
}

/// Rule P16: whether an `href` stays in the web view. A browser reads a backslash as a
/// slash and drops tabs and line breaks, so with one of these it can leave.
fn is_internal(href: &str) -> bool {
    let slashes = href.starts_with('/') && !href.starts_with("//");
    (href.starts_with('#') || slashes)
        && !href.contains(|c: char| c == '\\' || c.is_whitespace() || c.is_control())
}

/// Section 3: the id that follows from the text of a panel's title or a caption.
fn text_id(text: &str, suffix: &str) -> String {
    let mut id = String::new();
    for c in text.trim().chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if !id.ends_with('-') {
            id.push('-');
        }
    }
    id + suffix
}

/// Whether a path is an address of the tables. A name in braces stands for a slug or an id.
fn matches_address(pattern: &str, path: &str) -> bool {
    let mut segments = path.split('/');
    let all = pattern.split('/').all(|expected| {
        segments.next().is_some_and(|segment| match expected {
            "{slug}" => is_slug(segment),
            _ if expected.starts_with('{') => is_uuid(segment),
            _ => segment == expected,
        })
    });
    all && segments.next().is_none()
}

fn is_address(patterns: &[&str], path: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| matches_address(pattern, path))
}

/// ARCHITECTURE section 4, `slug`.
fn is_slug(segment: &str) -> bool {
    segment.len() <= 64
        && segment.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn is_uuid(segment: &str) -> bool {
    segment.split('-').map(str::len).eq([8, 4, 4, 4, 12])
        && segment.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit())
}

/// Whether section 4.13 lists a query parameter for a path.
fn is_parameter(path: &str, parameter: &str) -> bool {
    QUERY
        .iter()
        .any(|(pattern, names)| matches_address(pattern, path) && names.contains(&parameter))
}

/// The address of the BOM when a path is that of the form that adds a line: its own page,
/// or the address it posts to, which shows it again after an error.
fn bom_of_new_line(path: &str) -> Option<&str> {
    let bom = path.strip_suffix("/new").unwrap_or(path);
    matches_address("/projects/{slug}/bom", bom).then_some(bom)
}

fn is_confirmation_address(path: &str) -> bool {
    CANCEL
        .iter()
        .any(|(pattern, _)| matches_address(pattern, path))
}

/// Where "Cancel" leads from a confirmation address.
fn cancel_target(path: &str) -> Option<String> {
    let (_, target) = CANCEL
        .iter()
        .find(|(pattern, _)| matches_address(pattern, path))?;
    Some(beginning(path, target.split('/').count()))
}

/// The first segments of a path. The empty one before the first `/` counts.
fn beginning(path: &str, segments: usize) -> String {
    let segments: Vec<&str> = path.split('/').take(segments).collect();
    segments.join("/")
}

// The rules of section 8.1.

fn p1(doc: &Doc, report: &mut Report) {
    for &el in &doc.elements {
        for (attr, _) in el.value().attrs() {
            // htmx reads its attributes also with the prefix `data-`.
            let script = attr.strip_prefix("data-").unwrap_or(attr);
            if attr == "style" || attr.starts_with("on") || script.starts_with("hx-on") {
                report.at(el, format!("the attribute {attr} is not allowed"));
            }
        }
    }
    for el in doc.all(&["style"]) {
        report.at(el, "<style> is not allowed");
    }
    let mut scripts = 0;
    for el in doc.all(&["script"]) {
        scripts += 1;
        let mut attrs: Vec<_> = el.value().attrs().map(|(attr, _)| attr).collect();
        attrs.sort_unstable();
        if attrs != ["defer", "src"] || el.attr("src") != Some("/static/htmx.min.js") {
            report.at(el, "this is not the script of section 3.1");
        }
        if !text(el).is_empty() {
            report.at(el, "the script is not empty");
        }
    }
    if scripts != 1 {
        report.page(format!(
            "there are {scripts} <script> elements instead of 1"
        ));
    }
}

fn p2(doc: &Doc, report: &mut Report) {
    if !doc.all(&["html"]).any(|el| el.attr("lang") == Some("en")) {
        report.page("<html> has no lang=\"en\"");
    }
    let titles = doc.all(&["title"]).count();
    if titles != 1 {
        report.page(format!("there are {titles} <title> elements instead of 1"));
    }
    if let Some(title) = doc.title()
        && title.strip_suffix(" · Buhin").is_none_or(is_blank)
    {
        report.page(format!(
            "the title {title:?} is not a text and \" · Buhin\""
        ));
    }
}

fn p3(doc: &Doc, report: &mut Report) {
    let mains = doc.all(&["main"]).count();
    if mains != 1 {
        report.page(format!("there are {mains} <main> elements instead of 1"));
    }
    for el in doc.all(&["main"]) {
        if el.attr("id") != Some("main") {
            report.at(el, "the id is not main");
        }
    }
    let headings = doc.all(&["h1"]).count();
    if headings != 1 {
        report.page(format!("there are {headings} <h1> elements instead of 1"));
    }
    for el in doc.all(&["h1"]) {
        if closest(el, "main").is_none() {
            report.at(el, "the <h1> is outside <main>");
        }
        if is_blank(&visible_text(el)) {
            report.at(el, "the <h1> is empty");
        }
    }
}

fn p4(doc: &Doc, report: &mut Report) {
    let mut labels = HashSet::new();
    for el in doc.all(&["nav"]) {
        match el.attr("aria-label") {
            Some(label) if !is_blank(label) => {
                if !labels.insert(label) {
                    report.at(el, "another <nav> has the same aria-label");
                }
            }
            _ => report.at(el, "the <nav> has no aria-label"),
        }
    }
    match (labels.contains("Main"), doc.page.login) {
        (false, false) => report.page("there is no <nav aria-label=\"Main\">"),
        // Section 3.1: the header of the login page is without it.
        (true, true) => report.page("the login page has the main navigation"),
        _ => {}
    }
}

fn p5(doc: &Doc, report: &mut Report) {
    let first = doc.elements.iter().copied().find(|el| {
        is_control(*el)
            || matches!(name(*el), "button" | "summary")
            || name(*el) == "a" && el.attr("href").is_some()
            || el.attr("tabindex") == Some("0")
    });
    match first {
        Some(el) if name(el) == "a" && fragment(el) == Some("main") => {}
        Some(el) => report.at(el, "the first focusable element is not the skip link"),
        None => report.page("there is no skip link"),
    }
}

fn p6(doc: &Doc, report: &mut Report) {
    // With only two levels no level can be skipped once the first heading is the <h1>.
    for el in doc.all(&["h3", "h4", "h5", "h6"]) {
        report.at(el, "only <h1> and <h2> are allowed");
    }
    // A page without an <h1> breaks P3.
    if doc.all(&["h1"]).next().is_some()
        && let Some(first) = doc.all(&["h1", "h2"]).next()
        && name(first) != "h1"
    {
        report.at(first, "a heading comes before the <h1>");
    }
}

fn p7(doc: &Doc, report: &mut Report) {
    for el in doc.controls() {
        let labels: Vec<_> = doc
            .all(&["label"])
            .filter(|label| label.attr("for").is_some() && label.attr("for") == el.attr("id"))
            .collect();
        match labels.as_slice() {
            [label] if is_blank(&visible_text(*label)) => report.at(el, "the label has no text"),
            [_] => {}
            _ => report.at(el, format!("{} labels name this control", labels.len())),
        }
        if is_radio(el) {
            let legend = closest(el, "fieldset")
                .and_then(|fieldset| fieldset.child_elements().next())
                .filter(|first| name(*first) == "legend");
            if legend.is_none_or(|legend| is_blank(&visible_text(legend))) {
                report.at(el, "no <fieldset> that starts with a <legend> with text");
            }
        }
    }
}

fn p8(doc: &Doc, report: &mut Report) {
    for el in doc.all(&["img"]) {
        let logo = has_class(el, "site-logo") && el.attr("src") == Some("/static/logo.svg");
        match el.attr("alt") {
            None => report.at(el, "the image has no alt"),
            Some(alt) if is_blank(alt) && !logo => report.at(el, "the alt is empty"),
            // Section 3.1: the word beside the logo names it.
            Some(alt) if !alt.is_empty() && logo => report.at(el, "the logo has an alt text"),
            Some(_) => {}
        }
    }
}

fn p9(doc: &Doc, report: &mut Report) {
    for el in doc.all(&["button", "a"]) {
        if is_blank(&visible_text(el)) {
            report.at(el, format!("the <{}> has no text", name(el)));
        }
        if name(el) == "button" && el.attr("type") != Some("submit") {
            report.at(el, "the button has no type=\"submit\"");
        }
    }
}

fn p10(doc: &Doc, report: &mut Report) {
    let mut autofocus = 0;
    for &el in &doc.elements {
        if el.attr("tabindex").is_some_and(|v| v != "0" && v != "-1") {
            report.at(el, "the tabindex is not 0 or -1");
        }
        if el.attr("autofocus").is_some() {
            autofocus += 1;
            if !has_class(el, "alert") {
                report.at(el, "autofocus is not on the alert");
            }
        }
    }
    if autofocus > 1 {
        report.page(format!("autofocus occurs {autofocus} times"));
    }
}

fn p11(doc: &Doc, report: &mut Report) {
    let mut ids = HashSet::new();
    for &el in &doc.elements {
        if let Some(id) = el.attr("id")
            && !ids.insert(id)
        {
            report.at(el, "another element has the same id");
        }
    }
    for &el in &doc.elements {
        let mut named: Vec<(&str, &str)> = Vec::new();
        for attr in ["aria-labelledby", "aria-describedby"] {
            named.extend(words(el, attr).map(|id| (attr, id)));
        }
        for attr in ["for", "list"] {
            named.extend(el.attr(attr).map(|id| (attr, id)));
        }
        named.extend(fragment(el).map(|id| ("href", id)));
        for attr in ["hx-target", "hx-select", "hx-select-oob", "hx-indicator"] {
            // `#id`, for `hx-select-oob` also `#id:swap`. P12 reports every other form.
            let selector = el.attr(attr).and_then(|v| v.strip_prefix('#'));
            let id = selector.and_then(|v| v.split(':').next());
            named.extend(id.map(|id| (attr, id)));
        }
        for (attr, id) in named {
            if !ids.contains(id) {
                report.at(
                    el,
                    format!("{attr} names the id {id:?}, which does not exist"),
                );
            }
        }
    }
    for el in doc.all(&["h2", "caption"]) {
        let text = text(el);
        let id = match name(el) {
            "h2" if is_blank(&text) => {
                report.at(el, "the <h2> has no text");
                continue;
            }
            "h2" => text_id(&text, "-title"),
            // P17 reports it.
            _ if is_blank(&text) => continue,
            _ => text_id(text.split(',').next().unwrap_or_default(), "-caption"),
        };
        if el.attr("id") != Some(id.as_str()) {
            report.at(el, format!("the id for the text {text:?} is {id:?}"));
        }
    }
}

fn p12(doc: &Doc, report: &mut Report) {
    let error_summary = doc.with_class("alert-danger").next().is_some();
    for &el in &doc.elements {
        let attrs: Vec<(&str, &str)> = el
            .value()
            .attrs()
            .filter(|(attr, _)| {
                let attr = attr.strip_prefix("data-").unwrap_or(attr);
                // P1 reports `hx-on`.
                attr.starts_with("hx-") && !attr.starts_with("hx-on")
            })
            .collect();
        if attrs.is_empty() {
            continue;
        }
        if error_summary {
            report.at(el, "a page with an error summary has no hx-* attribute");
        }
        for &(attr, value) in &attrs {
            let expected = match attr {
                "hx-get" if name(el) == "form" => el.attr("action"),
                "hx-get" => el.attr("href"),
                _ => HTMX.iter().find(|(a, _)| *a == attr).map(|(_, v)| *v),
            };
            if expected != Some(value) {
                report.at(el, format!("{attr}={value:?} is not one of section 5.5"));
            }
        }
        for attr in HTMX.iter().map(|(attr, _)| *attr).chain(["hx-get"]) {
            if el.attr(attr).is_none() {
                report.at(
                    el,
                    format!("{attr} is missing beside the other hx-* attributes"),
                );
            }
        }
        // Section 5.5, rule 1: the only links with htmx are the sort links of a table.
        let place = match name(el) {
            "form" => !is_post(el),
            "a" => closest(el, "th").is_some(),
            _ => false,
        };
        if !place || !ancestors(el).any(|parent| parent.attr("id") == Some("list")) {
            report.at(
                el,
                "htmx is only for a GET form or a sort link inside #list",
            );
        }
    }
}

fn p13(doc: &Doc, report: &mut Report) {
    for &el in &doc.elements {
        for class in words(el, "class").filter(|class| !CLASSES.contains(class)) {
            report.at(el, format!("the class {class:?} is not in section 8.2"));
        }
    }
}

fn p14(doc: &Doc, report: &mut Report) {
    // The parser does not show what is inside <noscript> and <template>.
    for el in doc.all(&[
        "iframe", "object", "embed", "svg", "font", "center", "noscript", "template",
    ]) {
        report.at(el, format!("<{}> is not allowed", name(el)));
    }
    for &el in &doc.elements {
        for attr in [
            "disabled",
            "aria-disabled",
            "readonly",
            "placeholder",
            "target",
            "form",
            "align",
            "bgcolor",
            "width",
            "height",
        ] {
            if el.attr(attr).is_some() {
                report.at(el, format!("the attribute {attr} is not allowed"));
            }
        }
        if attr_is(el, "type", "number") {
            report.at(el, "type=\"number\" is not allowed");
        }
        if el.attr("inputmode").is_some_and(|mode| mode != "numeric") {
            report.at(el, "the only inputmode is numeric");
        }
    }
}

fn p15(doc: &Doc, report: &mut Report) {
    for form in doc.post_forms() {
        let named = |field| {
            form.descendent_elements()
                .filter(move |el| el.attr("name") == Some(field))
        };
        if !named("csrf").any(is_hidden_input) {
            report.at(form, "the hidden field csrf is missing");
        }
        let has_file = form.descendent_elements().any(is_file_input);
        if has_file && !is_multipart(form) {
            report.at(
                form,
                "a form with a file has enctype=\"multipart/form-data\"",
            );
        }
        // Section 5.2: an upload and the login have no key.
        let keyless = has_file || is_multipart(form) || form.attr("action") == Some("/login");
        let mut keys = named("idempotency_key");
        if keyless {
            if keys.next().is_some() {
                report.at(form, "an upload or login has no idempotency_key");
            }
        } else if !keys.any(is_hidden_input) {
            report.at(form, "the hidden field idempotency_key is missing");
        }
    }
    // The parser drops a form inside another one as a browser does. Its error depends on
    // the place: "nested forms", or "Unexpected token" directly in a table.
    for error in doc.parse_errors {
        report.page(format!(
            "the document has a parse error (usual causes: a form inside another form, text \
             that is not escaped, a missing or misplaced tag): {error}"
        ));
    }
}

fn p16(doc: &Doc, report: &mut Report) {
    for el in doc.all(&["base"]) {
        report.at(el, "<base> is not allowed: it moves every internal address");
    }
    for &el in &doc.elements {
        let Some(href) = el.attr("href").filter(|href| !is_internal(href)) else {
            continue;
        };
        let scheme = href.split_once("://").map(|(scheme, _)| scheme);
        if !scheme.is_some_and(|s| ["http", "https"].iter().any(|h| s.eq_ignore_ascii_case(h))) {
            report.at(el, "the href is neither internal nor http(s)");
        } else if name(el) != "a" {
            report.at(el, "only an <a> has an external href");
        } else if el.attr("rel") != Some("noopener noreferrer") {
            report.at(el, "an external link has rel=\"noopener noreferrer\"");
        }
    }
}

fn p17(doc: &Doc, report: &mut Report) {
    for el in doc.all(&["table"]) {
        if !ancestors(el).any(|parent| {
            parent.attr("role") == Some("region") && parent.attr("tabindex") == Some("0")
        }) {
            report.at(el, "the table is not inside a region with tabindex=\"0\"");
        }
        if !el
            .child_elements()
            .any(|child| name(child) == "caption" && !is_blank(&visible_text(child)))
        {
            report.at(el, "the table has no <caption> with text");
        }
    }
    for el in doc.all(&["th"]) {
        if !matches!(el.attr("scope"), Some("col" | "row")) {
            report.at(el, "the <th> has no scope");
        }
    }
}

fn p18(doc: &Doc, report: &mut Report) {
    for &el in &doc.elements {
        if el.attr("aria-invalid") != Some("true") {
            continue;
        }
        if !words(el, "aria-describedby")
            .filter_map(|id| doc.by_id(id))
            .any(|named| has_class(named, "field-error"))
        {
            report.at(el, "no aria-describedby names the error of this control");
        }
        if !el.attr("id").is_some_and(|id| doc.alert_links_to(id)) {
            report.at(el, "no error summary links to this control");
        }
        if !doc
            .title()
            .is_some_and(|title| title.starts_with("Error: "))
        {
            report.at(el, "the title does not start with \"Error: \"");
        }
    }
}

/// Inside `<title>` and `<textarea>` markup is text, so raw hostile text there cannot be told
/// from escaped text: both give the same document.
fn p19(doc: &Doc, report: &mut Report) {
    for el in doc.all(&["b"]) {
        report.at(el, "<b> is not allowed: stored text was not escaped");
    }
    if !doc.page.hostile {
        return;
    }
    let damaged = |text: &str| {
        let rest = HOSTILE_FORMS
            .iter()
            .fold(text.to_owned(), |rest, form| rest.replace(form, " "));
        rest.contains(HOSTILE_PIECE)
    };
    let mut shown = false;
    for &el in &doc.elements {
        for (attr, value) in el.value().attrs() {
            // On a form the text may be only the value of a control.
            shown |= attr == "value" && value.contains(HOSTILE);
            if damaged(value) {
                report.at(
                    el,
                    format!("the test text is damaged in the attribute {attr}"),
                );
            }
        }
        for text in el.children().filter_map(|node| match node.value() {
            Node::Text(text) => Some(&**text),
            _ => None,
        }) {
            shown |= text.contains(HOSTILE);
            if damaged(text) {
                report.at(el, format!("the test text is damaged in {text:?}"));
            }
        }
    }
    if !shown {
        report.page("the test text does not appear");
    }
}

fn p20(doc: &Doc, report: &mut Report) {
    let confirmation = doc.page.confirmation;
    for (class, least, most) in [
        ("button-primary", 0, usize::from(!confirmation)),
        ("alert", 0, 1),
        (
            "button-danger",
            usize::from(confirmation),
            usize::from(confirmation),
        ),
    ] {
        let count = doc.with_class(class).count();
        if !(least..=most).contains(&count) {
            report.page(format!(
                "{class} occurs {count} times, not {least} to {most}"
            ));
        }
    }
}

fn p21(doc: &Doc, report: &mut Report) {
    for form in doc.all(&["form"]) {
        let controls: Vec<_> = form
            .descendent_elements()
            .filter(|el| is_control(*el))
            .collect();
        if controls.is_empty() {
            continue;
        }
        let id = form.attr("id").unwrap_or_default();
        let Some(prefix) = id.strip_suffix("-form").filter(|p| PREFIXES.contains(p)) else {
            report.at(form, "the id is not a prefix of section 3.7 and \"-form\"");
            continue;
        };
        for (index, &el) in controls.iter().enumerate() {
            let field = el.attr("name").unwrap_or_default();
            let mut id = format!("{prefix}-{field}");
            if is_radio(el) {
                id = format!("{id}-{}", el.attr("value").unwrap_or_default());
            }
            if field.is_empty() {
                report.at(el, "the control has no name");
            } else if el.attr("id") != Some(id.as_str()) {
                report.at(el, format!("the id of this control is {id:?}"));
            }
            if is_file_input(el) && index + 1 != controls.len() {
                report.at(el, "the file is not the last control of its form");
            }
        }
    }
    for el in doc.controls().filter(|el| closest(*el, "form").is_none()) {
        report.at(el, "the control is outside a form");
    }
}

fn p22(doc: &Doc, report: &mut Report) {
    let is_get = |path: &str| is_address(PAGES, path) || is_address(DOWNLOADS, path);
    for form in doc.all(&["form"]) {
        let action = form.attr("action").unwrap_or_default();
        let known = if is_post(form) {
            is_address(POSTS, action)
        } else {
            is_get(action)
        };
        if form.attr("method").is_some() && !is_post(form) && !attr_is(form, "method", "get") {
            report.at(form, "the method is neither get nor post");
        } else if !known {
            report.at(
                form,
                "the action with its method is not in section 4 or 4.12",
            );
        } else if !is_post(form) {
            for el in form.descendent_elements() {
                if let Some(parameter) = el.attr("name")
                    && !is_parameter(action, parameter)
                {
                    report.at(el, format!("{action} has no parameter {parameter:?}"));
                }
            }
        }
    }
    for &el in &doc.elements {
        // The other rules read the method, the action and the encoding of the form only.
        for attr in ["formmethod", "formenctype"] {
            if el.attr(attr).is_some() {
                report.at(el, format!("the attribute {attr} is not allowed"));
            }
        }
        let form_action = closest(el, "form").and_then(|form| form.attr("action"));
        if let Some(action) = el.attr("formaction")
            && (action, form_action) != ("/sharing/check", Some("/sharing/import"))
        {
            report.at(
                el,
                "the only formaction is /sharing/check in the form to /sharing/import",
            );
        }
    }
    for &el in &doc.elements {
        // P16 reports an address that is not internal, P11 a fragment without a target.
        let Some(href) = el
            .attr("href")
            .filter(|href| href.starts_with('/') && is_internal(href))
        else {
            continue;
        };
        let address = href.split('#').next().unwrap_or_default();
        let (path, query) = address.split_once('?').unwrap_or((address, ""));
        if !is_get(path) && !STATIC.contains(&path) {
            report.at(el, format!("GET {path} is not in section 4 or 4.12"));
        } else if !query.is_empty() {
            for pair in query.split('&') {
                let parameter = pair.split('=').next().unwrap_or_default();
                if !is_parameter(path, parameter) {
                    report.at(el, format!("{path} has no parameter {parameter:?}"));
                }
            }
        }
    }
}

fn p23(doc: &Doc, report: &mut Report) {
    if doc.page.path != "/parts" {
        for el in doc.with_class("cell-optional") {
            report.at(el, "cell-optional is only for the parts list");
        }
    }
}

fn p24(doc: &Doc, report: &mut Report) {
    for error in doc.with_class("field-error") {
        let id = error.attr("id").unwrap_or_default();
        let owner = doc.elements.iter().copied().find(|el| {
            let invalid = is_control(*el) && el.attr("aria-invalid") == Some("true");
            (invalid || name(*el) == "fieldset" && has_class(*el, "choices"))
                && words(*el, "aria-describedby").any(|named| named == id)
        });
        let Some(owner) = owner else {
            report.at(error, "no invalid control or radio group names this error");
            continue;
        };
        if name(owner) == "fieldset" {
            let radio = owner.descendent_elements().find(|el| is_radio(*el));
            let id = radio.and_then(|radio| radio.attr("id"));
            if !id.is_some_and(|id| doc.alert_links_to(id)) {
                report.at(owner, "no error summary links to the first radio");
            }
        }
    }
}

fn p25(doc: &Doc, report: &mut Report) {
    if !doc.page.archived {
        return;
    }
    // The record is in the address: `/parts/{id}` or `/projects/{slug}`.
    let restore = beginning(doc.page.path, 3) + "/restore";
    let mut restores = 0;
    for form in doc.post_forms() {
        if form.attr("action") == Some(restore.as_str()) {
            restores += 1;
        } else {
            report.at(form, "the only write of an archived record is its restore");
        }
    }
    if restores > 1 {
        report.page(format!("there are {restores} forms to restore the record"));
    }
}

fn p26(doc: &Doc, report: &mut Report) {
    let Some(bom) = bom_of_new_line(doc.page.path) else {
        return;
    };
    let lines: HashSet<&str> = doc
        .all(&["a"])
        .filter_map(|el| el.attr("href")?.strip_prefix(bom)?.strip_prefix('/'))
        .collect();
    for el in doc.all(&["option"]) {
        if el.attr("value").is_some_and(|part| lines.contains(part)) {
            report.at(el, "this part already has a line in the BOM");
        }
    }
}

fn p27(doc: &Doc, report: &mut Report) {
    let path = doc.page.path;
    let mut query = doc.page.query.split('&');
    let form = if matches_address("/projects/{slug}/bom/{part_id}", path) {
        "line-form"
    } else if path == "/stock" && query.any(|pair| pair.strip_prefix("part=").is_some_and(is_uuid))
    {
        "filter-form"
    } else {
        return;
    };
    // An archived project shows the line without a form (section 4).
    let Some(form) = doc.by_id(form) else {
        return;
    };
    let names_part = |list: Element| {
        list.descendent_elements().any(|term| {
            name(term) == "dt"
                && text(term).trim() == "Part"
                && term
                    .next_siblings()
                    .find_map(ElementRef::wrap)
                    .is_some_and(|value| name(value) == "dd" && !is_blank(&visible_text(value)))
        })
    };
    let named = form
        .descendent_elements()
        .take_while(|el| !is_control(*el))
        .any(|el| name(el) == "dl" && has_class(el, "description-list") && names_part(el));
    if !named {
        report.at(
            form,
            "no description list names the part before the first field",
        );
    }
}

fn p31(doc: &Doc, report: &mut Report) {
    let path = doc.page.path;
    for &el in &doc.elements {
        // P22 reports a `formaction`. The POST forms of a confirmation page are below.
        let checked_below = doc.page.confirmation && is_post(el);
        if !checked_below && el.attr("action").is_some_and(is_confirmation_address) {
            report.at(el, "only the confirmation page itself posts to its address");
        }
    }
    if !doc.page.confirmation {
        return;
    }
    let forms = doc.post_forms().count();
    if forms != 1 {
        report.page(format!(
            "a confirmation page has {forms} POST forms instead of 1"
        ));
    }
    for form in doc.post_forms() {
        if form.attr("action") != Some(path) {
            report.at(
                form,
                format!("the action is not the address {path} of the page"),
            );
        }
    }
    let Some(target) = cancel_target(path) else {
        report.page(format!(
            "{path} is not a confirmation address of section 5.4"
        ));
        return;
    };
    if !doc
        .all(&["a"])
        .any(|el| visible_text(el).trim() == "Cancel" && el.attr("href") == Some(target.as_str()))
    {
        report.page(format!("there is no link \"Cancel\" to {target}"));
    }
}

fn p32(doc: &Doc, report: &mut Report) {
    if bom_of_new_line(doc.page.path).is_some() {
        for &el in &doc.elements {
            if el.attr("name") == Some("offer_id") {
                report.at(el, "the form that adds a line has no offer_id");
            }
        }
    }
}

fn p33(doc: &Doc, report: &mut Report) {
    for select in doc.all(&["select"]) {
        // Two parts may read the same, so the select of parts is not checked.
        if !matches!(select.attr("name"), Some("project" | "offer_id")) {
            continue;
        }
        let mut texts = HashSet::new();
        for el in select
            .descendent_elements()
            .filter(|el| name(*el) == "option")
        {
            let text = text(el).trim().to_owned();
            if !texts.insert(text.clone()) {
                report.at(el, format!("another option reads {text:?} too"));
            }
        }
    }
}

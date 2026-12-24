//! A store with a project, and a browser without scripts that reads and sends its forms.

use std::ops::Deref;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

use super::check::{Page, assert_page_ok};
use super::http::{Answer, Site, set};

pub const HOSTILE: &str = r#"<b title="x">&'"#;

/// A site whose every page goes through the checker of rendered pages.
pub struct Web {
    pub site: Site,
    /// Whether every free text of the store is [`HOSTILE`].
    pub hostile: bool,
    writes: AtomicU32,
}

/// The ids of a store with the project "Desk lamp" (`lamp`), which has a line for each part.
pub struct Lamp {
    pub web: Web,
    /// 100 pcs, needed 4 times, pinned to `offer`. There is a second offer.
    pub resistor: String,
    /// None in stock, needed 3 times, with an offer in EUR.
    pub led: String,
    /// 2 m, needed 5, without an offer.
    pub wire: String,
    pub offer: String,
    pub other_offer: String,
}

impl Deref for Lamp {
    type Target = Web;

    fn deref(&self) -> &Web {
        &self.web
    }
}

impl Lamp {
    pub fn new() -> Self {
        let web = Web::new();
        web.project("Desk lamp", json!({ "slug": "lamp", "currency": "USD" }));
        let part = |name: &str, unit: &str, stock: i64| {
            web.part(name, json!({ "stock_unit": unit, "initial_stock": stock }))
        };
        let resistor = part("10k resistor", "pcs", 100);
        let led = part("LED", "pcs", 0);
        let wire = part("Wire", "m", 2);
        let sku = json!({ "supplier": "Example Parts", "sku": "C1" });
        let offer = web.offer(&resistor, sku, "USD", "0.5");
        let url = json!({ "supplier": "Example Shop", "url": "https://example.com/item/7" });
        let other_offer = web.offer(&resistor, url, "USD", "0.7");
        web.offer(&led, json!({ "supplier": "Example Shop" }), "EUR", "0.2");
        web.lines(
            "lamp",
            json!([
                { "part_id": resistor, "quantity": 4, "refs": "R1, R2", "offer_id": offer },
                { "part_id": led, "quantity": 3 },
                { "part_id": wire, "quantity": 5, "notes": "red" },
            ]),
        );
        Self {
            web,
            resistor,
            led,
            wire,
            offer,
            other_offer,
        }
    }

    pub fn line_page(&self, part: &str) -> String {
        format!("/projects/lamp/bom/{part}")
    }
}

/// `base` with the fields of `more`.
fn with(mut base: Value, more: &Value) -> Value {
    let fields = more.as_object().unwrap().clone();
    base.as_object_mut().unwrap().extend(fields);
    base
}

fn id_of(output: &Value, record: &str) -> String {
    output[record]["id"].as_str().unwrap().to_owned()
}

impl Drop for Web {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.site.assert_consistent();
        }
    }
}

impl Web {
    pub fn new() -> Self {
        Self {
            site: Site::new(),
            hostile: false,
            writes: AtomicU32::new(0),
        }
    }

    // The store.

    fn write(&self, op: &str, input: &Value) -> Value {
        let number = self.writes.fetch_add(1, Ordering::Relaxed);
        let key = json!({ "idempotency_key": format!("seed-{number}") });
        self.site.output(op, &with(input.clone(), &key))
    }

    pub fn project(&self, name: &str, more: Value) {
        let input = with(json!({ "name": name }), &more);
        self.write("project_create", &input);
    }

    pub fn archive(&self, slug: &str) {
        let patch = json!({ "status": "archived" });
        self.update(slug, patch);
    }

    pub fn update(&self, slug: &str, patch: Value) {
        let input = json!({ "project": slug, "patch": patch });
        self.write("project_update", &input);
    }

    pub fn stored(&self, slug: &str) -> Value {
        let output = self.site.output("project_get", &json!({ "project": slug }));
        output["project"].clone()
    }

    pub fn part(&self, name: &str, more: Value) -> String {
        let base = json!({ "name": name, "category": "other", "allow_duplicate": true });
        id_of(&self.write("part_create", &with(base, &more)), "part")
    }

    pub fn offer(&self, part: &str, more: Value, currency: &str, price: &str) -> String {
        let prices = json!([{ "min_qty": 1, "pack_price": price }]);
        let base = json!({ "part_id": part, "currency": currency, "prices": prices });
        id_of(&self.write("offer_set", &with(base, &more)), "offer")
    }

    pub fn remove_offer(&self, offer: &str) -> String {
        let input = json!({ "offer_id": offer });
        let output = self.write("offer_remove", &input);
        output["outcome"].as_str().unwrap().to_owned()
    }

    pub fn lines(&self, slug: &str, lines: Value) {
        let input = json!({ "project": slug, "lines": lines });
        self.write("bom_set_lines", &input);
    }

    /// The line of a part, or null.
    pub fn line(&self, slug: &str, part: &str) -> Value {
        let output = self.site.output("bom_get", &json!({ "project": slug }));
        let lines = output["bom"]["lines"].as_array().cloned();
        let mut lines = lines.unwrap_or_default().into_iter();
        lines
            .find(|line| line["part_id"] == part)
            .unwrap_or_default()
    }

    pub fn add_stock(&self, part: &str, quantity: i64) {
        let input = json!({ "part_id": part, "quantity": quantity, "reason": "purchase" });
        self.write("stock_add", &input);
    }

    pub fn take_part(&self, part: &str, quantity: i64, project: &str) {
        let use_it = json!({ "reason": "use", "project": project });
        let input = json!({ "part_id": part, "quantity": quantity });
        let input = with(input, &use_it);
        self.write("stock_remove", &input);
    }

    pub fn archive_part(&self, part: &str) {
        self.write("part_archive", &json!({ "part_id": part }));
    }

    pub fn on_hand(&self, part: &str) -> i64 {
        let output = self.site.output("part_get", &json!({ "part_id": part }));
        output["part"]["on_hand"].as_i64().unwrap()
    }

    pub fn movements(&self) -> i64 {
        let output = self.site.output("stock_log", &json!({}));
        output["total"].as_i64().unwrap()
    }

    // The browser.

    /// Loads a page and checks it.
    #[track_caller]
    pub fn open(&self, url: &str, status: u16) -> Answer {
        let answer = self.site.get(url);
        assert_eq!(answer.status, status, "{url}: {}", answer.text());
        self.check(url, &answer);
        answer
    }

    /// Checks a rendered page against DESIGN section 8.1.
    #[track_caller]
    pub fn check(&self, url: &str, answer: &Answer) {
        let headings = answer.texts("h1").concat();
        let is_question = headings.ends_with('?');
        let mut alerts = answer.texts(".alert").into_iter();
        let is_archived = !answer.texts(r#"form[action$="/restore"]"#).is_empty()
            || alerts.any(|text| text.starts_with("This project is archived."));
        let shows_text = !headings.ends_with("not found") && !url.starts_with("/new-project");
        assert_page_ok(&Page {
            confirmation: is_question,
            archived: is_archived,
            hostile: self.hostile && shows_text,
            ..Page::new(url, answer.text())
        });
        // An address without a page is in no section.
        if answer.status != 405 {
            let current = answer.texts(".site-nav [aria-current=page]");
            assert_eq!(current, ["Projects"], "{url}");
        }
    }

    /// Sends a form and checks the page that answers it.
    #[track_caller]
    pub fn send(&self, form: &Sheet, status: u16) -> Answer {
        let answer = self.site.send(form.request(&self.site));
        assert_eq!(answer.status, status, "{}: {}", form.action, answer.text());
        if status != 303 {
            self.check(&form.action, &answer);
        }
        answer
    }

    /// Sends a form that succeeds, and shows the page it leads to.
    #[track_caller]
    pub fn save(&self, form: &Sheet, target: &str, notice: &str) -> Answer {
        let answer = self.send(form, 303);
        let location = answer.header("location");
        let page = self.open(location, 200);
        let expected = format!("{target}?notice=");
        assert!(location.starts_with(&expected), "{location}");
        assert_eq!(page.texts(".alert-success"), [notice]);
        page
    }
}

/// A form as a browser would send it.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub action: String,
    pub fields: Vec<(String, String)>,
}

impl Sheet {
    /// The POST form with this action on a page.
    #[track_caller]
    pub fn of(page: &Answer, action: &str) -> Self {
        let html = scraper::Html::parse_document(page.text());
        let select = |selector: &str| scraper::Selector::parse(selector).unwrap();
        let form = html
            .select(&select("form[method=post]"))
            .find(|form| form.attr("action") == Some(action))
            .unwrap_or_else(|| panic!("no form to {action}: {}", page.text()));
        let mut fields = Vec::new();
        for control in form.select(&select("input, select, textarea")) {
            let value = match control.value().name() {
                "textarea" => {
                    let text: String = control.text().collect();
                    text.replace('\n', "\r\n")
                }
                "select" => {
                    let chosen = control.select(&select("option[selected]")).next();
                    let chosen = chosen.or_else(|| control.select(&select("option")).next());
                    chosen.unwrap().attr("value").unwrap().to_owned()
                }
                _ if control.attr("type") == Some("checkbox")
                    && control.attr("checked").is_none() =>
                {
                    continue;
                }
                _ => control.attr("value").unwrap().to_owned(),
            };
            fields.push((control.attr("name").unwrap().to_owned(), value));
        }
        Self {
            action: action.to_owned(),
            fields,
        }
    }

    pub fn get(&self, name: &str) -> &str {
        let mut fields = self.fields.iter();
        fields
            .find(|(one, _)| one == name)
            .map_or("", |(_, value)| value)
    }

    /// The form with other values.
    pub fn with(&self, changes: &[(&str, &str)]) -> Self {
        let mut changed = self.clone();
        for (name, value) in changes {
            changed.fields.retain(|(one, _)| one != name);
            changed.fields.push(((*name).into(), (*value).into()));
        }
        changed
    }

    pub fn request(&self, site: &Site) -> axum::http::Request<axum::body::Body> {
        let fields: Vec<_> = self
            .fields
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let mut request = site.form_request(&self.action, &fields);
        set(&mut request, "origin", "http://127.0.0.1:7341");
        request
    }
}

/// The texts of a page with plain spaces.
pub fn texts(page: &Answer, selector: &str) -> Vec<String> {
    let texts = page.texts(selector);
    texts
        .iter()
        .map(|text| text.replace('\u{a0}', " "))
        .collect()
}

/// The cells of a table, row by row.
pub fn cells(page: &Answer, caption: &str) -> Vec<Vec<String>> {
    let html = scraper::Html::parse_document(page.text());
    let select = |selector: &str| scraper::Selector::parse(selector).unwrap();
    let table = html.select(&select("table")).find(|table| {
        let title = table.select(&select("caption")).next().unwrap();
        title.text().collect::<String>() == caption
    });
    let Some(table) = table else {
        return Vec::new();
    };
    let text = |cell: scraper::ElementRef<'_>| {
        let text: String = cell.text().collect();
        text.replace('\u{a0}', " ")
    };
    table
        .select(&select("tbody tr"))
        .map(|row| row.child_elements().map(text).collect())
        .collect()
}

/// The addresses of the elements that match.
pub fn hrefs(page: &Answer, selector: &str) -> Vec<String> {
    let html = scraper::Html::parse_document(page.text());
    let selector = scraper::Selector::parse(selector).unwrap();
    let links = html.select(&selector);
    links.map(|a| a.attr("href").unwrap().to_owned()).collect()
}

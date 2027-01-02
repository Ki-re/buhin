//! Pages and forms as a browser without scripts uses them.

use std::fs;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};

use axum::body::Body;
use axum::http::{Method, Request};
use buhin_core::home;
use scraper::{ElementRef, Html, Selector};
use serde_json::{Value, json};

use super::check::{Page, assert_page_ok};
use super::http::{Answer, Site, set};

/// A free text that is markup when it is not escaped.
pub const HOSTILE: &str = r#"<b title="x">&'"#;

/// An id that no record has.
pub const UNKNOWN: &str = "0193f1c0-0000-7000-8000-000000000001";

/// A part of a form: its name, a file name, and the content.
pub type Part<'a> = (&'a str, Option<&'a str>, &'a [u8]);

pub fn multipart(parts: &[Part<'_>]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, filename, content) in parts {
        write!(
            body,
            "--xx\r\nContent-Disposition: form-data; name=\"{name}\""
        )
        .unwrap();
        if let Some(filename) = filename {
            write!(body, "; filename=\"{filename}\"").unwrap();
        }
        body.extend_from_slice(b"\r\n\r\n");
        body.extend_from_slice(content);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--xx--\r\n");
    body
}

/// A form of a page with what it would send.
pub struct Filled {
    pub action: String,
    pub fields: Vec<(String, String)>,
}

impl Filled {
    /// The form with other values, as they are typed.
    pub fn with(mut self, changes: &[(&str, &str)]) -> Self {
        for (name, value) in changes {
            self.fields.retain(|(one, _)| one != name);
            self.fields.push(((*name).to_owned(), (*value).to_owned()));
        }
        self
    }

    pub fn get(&self, name: &str) -> &str {
        let mut fields = self.fields.iter();
        fields
            .find(|(one, _)| one == name)
            .map_or("", |(_, value)| value)
    }

    fn pairs(&self) -> Vec<(&str, &str)> {
        let fields = self.fields.iter();
        fields
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }
}

impl Answer {
    /// The first form that matches, such as `#part-form`.
    #[track_caller]
    pub fn form(&self, selector: &str) -> Filled {
        let html = Html::parse_document(self.text());
        let all = |selector: &str| Selector::parse(selector).unwrap();
        let form = html.select(&all(selector)).next().expect("the form");
        let mut fields = Vec::new();
        for control in form.select(&all("input, select, textarea")) {
            let value = match control.value().name() {
                "select" => {
                    let options: Vec<_> = control.select(&all("option")).collect();
                    let is_selected = |option: &&ElementRef| option.attr("selected").is_some();
                    let chosen = options.iter().find(is_selected).or(options.first());
                    chosen.and_then(|option| option.attr("value"))
                }
                .unwrap()
                .to_owned(),
                "textarea" => control.text().collect::<String>().replace('\n', "\r\n"),
                _ => match control.attr("type").unwrap() {
                    "file" => continue,
                    "checkbox" | "radio" if control.attr("checked").is_none() => continue,
                    _ => control.attr("value").unwrap_or_default().to_owned(),
                },
            };
            fields.push((control.attr("name").unwrap().to_owned(), value));
        }
        Filled {
            action: form.attr("action").unwrap().to_owned(),
            fields,
        }
    }

    /// The controls that have an error, with its text.
    pub fn errors(&self) -> Vec<(String, String)> {
        let html = Html::parse_document(self.text());
        let selector = Selector::parse(".field-error").unwrap();
        html.select(&selector)
            .map(|error| {
                let id = error.attr("id").unwrap().strip_suffix("-error").unwrap();
                (id.to_owned(), error.text().collect())
            })
            .collect()
    }

    /// The ids of the controls that have an error.
    pub fn invalid(&self) -> Vec<String> {
        self.errors().into_iter().map(|(id, _)| id).collect()
    }

    pub fn alert(&self) -> String {
        self.texts(".alert").concat()
    }

    /// Checks the redirect after a write.
    #[track_caller]
    pub fn assert_leads_to(&self, location: &str) {
        assert_eq!(self.status, 303, "{}", self.text());
        assert_eq!(self.header("location"), location);
    }

    /// Checks an ordinary page.
    #[track_caller]
    pub fn assert_page(self, status: u16, url: &str) -> Self {
        self.assert_page_with(status, Page::new(url, ""))
    }

    /// Checks a page. The flags are those of `page`, whose markup is not used.
    #[track_caller]
    pub fn assert_page_with(self, status: u16, page: Page<'_>) -> Self {
        assert_eq!(self.status, status, "{}", self.text());
        assert_eq!(self.header("content-type"), "text/html; charset=utf-8");
        assert!(!self.header("content-security-policy").is_empty());
        let html = self.text();
        assert_page_ok(&Page { html, ..page });
        self
    }
}

impl Site {
    /// An ordinary page.
    #[track_caller]
    pub fn page(&self, url: &str) -> Answer {
        self.get(url).assert_page(200, url)
    }

    #[track_caller]
    pub fn submit(&self, form: &Filled) -> Answer {
        self.send(self.submit_request(form))
    }

    pub fn submit_request(&self, form: &Filled) -> Request<Body> {
        self.form_request(&form.action, &form.pairs())
    }

    /// Submits the form with a file, which is the last of its parts.
    #[track_caller]
    pub fn submit_file(&self, form: &Filled, filename: &str, content: &[u8]) -> Answer {
        let mut parts: Vec<Part<'_>> = Vec::new();
        for (name, value) in &form.fields {
            parts.push((name, None, value.as_bytes()));
        }
        parts.push(("file", Some(filename), content));
        let answer = self.send(self.multipart_request(&form.action, &parts));
        assert_eq!(fs::read_dir(home::tmp(self.home())).unwrap().count(), 0);
        answer
    }

    pub fn multipart_request(&self, path: &str, parts: &[Part<'_>]) -> Request<Body> {
        let mut request = self.request(Method::POST, path);
        let media_type = "multipart/form-data; boundary=xx";
        set(&mut request, "content-type", media_type);
        *request.body_mut() = Body::from(multipart(parts));
        request
    }

    /// Adds a part and returns its id. The input has a name and a category already.
    #[track_caller]
    pub fn add_part(&self, more: Value) -> String {
        let input = merged(
            json!({"name": "10k", "category": "resistor", "allow_duplicate": true}),
            more,
        );
        id_of(&self.create("part_create", input)["part"])
    }

    /// Adds an offer and returns its id. The input has a supplier and a currency already.
    #[track_caller]
    pub fn add_offer(&self, part: &str, more: Value) -> String {
        let input = json!({"part_id": part, "supplier": "Example Parts", "currency": "USD"});
        id_of(&self.output("offer_set", &merged(input, more))["offer"])
    }

    /// Adds a project and returns its slug.
    #[track_caller]
    pub fn add_project(&self, name: &str) -> String {
        let output = self.create("project_create", json!({"name": name}));
        output["project"]["slug"].as_str().unwrap().to_owned()
    }

    /// The part as it is stored.
    #[track_caller]
    pub fn stored(&self, part: &str) -> Value {
        self.output("part_get", &json!({"part_id": part}))["part"].take()
    }

    /// The number of stock movements.
    #[track_caller]
    pub fn movements(&self) -> i64 {
        self.output("stock_log", &json!({}))["total"]
            .as_i64()
            .unwrap()
    }

    /// Calls an operation that needs a key.
    #[track_caller]
    pub fn create(&self, op: &str, mut input: Value) -> Value {
        static KEY: AtomicU32 = AtomicU32::new(0);
        let key = KEY.fetch_add(1, Ordering::Relaxed);
        input["idempotency_key"] = json!(format!("test-{key}"));
        self.output(op, &input)
    }
}

fn merged(mut input: Value, more: Value) -> Value {
    let Value::Object(more) = more else {
        panic!("an object");
    };
    input.as_object_mut().unwrap().extend(more);
    input
}

#[track_caller]
fn id_of(record: &Value) -> String {
    record["id"].as_str().unwrap().to_owned()
}

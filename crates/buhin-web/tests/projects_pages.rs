//! The list of projects, the form of a project, its archive, and what all forms of a project have
//! in common.
#![cfg(test)]

mod support;

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use axum::http::Method;
use buhin_core::op::{CallMeta, Idempotency, Op, OpKind, Paths, Tx};
use buhin_core::ops::bom::{BomGetInput, BomRemoveLinesOutput};
use buhin_core::{Buhin, Error, Result};
use serde_json::{Value, json};
use support::http::{Answer, Site, answer, set};
use support::projects::{HOSTILE, Lamp, Sheet, Web, cells, hrefs, texts};

const KEY: &str = "idempotency_key";
const RESTORE_KEY: &str = r#"form[action$="/restore"] input[name=idempotency_key]"#;
const TAKE_KEY: &str = r#"form[action$="/take"] input[name=idempotency_key]"#;
const NO_PART: &str = "00000000-0000-7000-8000-000000000000";
const OTHER_KEY: &str = "00000000-0000-7000-8000-000000000001";

fn key_at(page: &Answer, selector: &str) -> String {
    page.attribute(selector, "value")
}

// The list.

#[test]
fn an_empty_list_says_how_to_start() {
    let web = Web::new();
    let page = web.open("/projects", 200);
    assert_eq!(
        texts(&page, ".empty-state").concat(),
        "No projects yet.Add a project to plan its parts."
    );
    assert_eq!(hrefs(&page, ".empty-state a"), ["/new-project"]);
    let page = web.open("/projects?status=archived", 200);
    assert_eq!(
        texts(&page, ".empty-state").concat(),
        "No project matches.Clear the filters."
    );
    assert_eq!(hrefs(&page, ".empty-state a"), ["/projects"]);
}

#[test]
fn the_list_shows_the_projects_with_a_status() {
    let web = Web::new();
    web.project("Lamp", json!({ "currency": "EUR" }));
    web.project("Radio", json!({}));
    web.archive("radio");
    let rows = |url: &str| {
        let page = web.open(url, 200);
        let mut rows = cells(&page, "Projects");
        for row in &mut rows {
            // The date of the test run.
            assert_eq!(row.pop().unwrap().len(), "2026-01-02".len());
        }
        rows.sort();
        (page, rows)
    };
    let (page, active) = rows("/projects");
    assert_eq!(active, [["Lamp", "Active", "EUR"]]);
    assert!(page.text().contains("1 project<"), "{}", page.text());
    assert_eq!(hrefs(&page, "tbody a"), ["/projects/lamp"]);
    let (_, archived) = rows("/projects?status=archived");
    assert_eq!(archived, [["Radio", "Archived", ""]]);
    let (page, all) = rows("/projects?status=all");
    assert_eq!(
        all,
        [archived, active]
            .concat()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
    );
    assert!(page.text().contains("2 projects<"), "{}", page.text());
    assert_eq!(page.attribute("option[selected]", "value"), "all");
    let clear = "#filter-form .actions a";
    assert_eq!(texts(&page, clear), ["Clear filters"]);
    assert_eq!(hrefs(&page, clear), ["/projects"]);
    assert!(web.open("/projects", 200).texts(clear).is_empty());
}

#[test]
fn a_long_list_has_pages() {
    let web = Web::new();
    for number in 0..51 {
        web.project(&format!("Project {number}"), json!({}));
    }
    let rows = |page: &Answer| cells(page, "Projects").len();
    for first in [
        "/projects?status=all",
        "/projects?status=all&page=0",
        "/projects?status=all&page=x",
    ] {
        let page = web.open(first, 200);
        assert_eq!(rows(&page), 50, "{first}");
        assert_eq!(hrefs(&page, "[rel=next]"), ["/projects?status=all&page=2"]);
        assert!(hrefs(&page, "[rel=prev]").is_empty());
    }
    let second = web.open("/projects?status=all&page=2", 200);
    assert_eq!(rows(&second), 1);
    assert_eq!(
        hrefs(&second, "[rel=prev]"),
        ["/projects?status=all&page=1"]
    );
    assert!(hrefs(&second, "[rel=next]").is_empty());
    for beyond in ["3", "99999999999999999999"] {
        let page = web.open(&format!("/projects?status=all&page={beyond}"), 200);
        assert_eq!(
            texts(&page, ".empty-state").concat(),
            "There are no projects on this page.Open the first page."
        );
        assert_eq!(hrefs(&page, ".empty-state a"), ["/projects?status=all"]);
    }
}

#[test]
fn an_unknown_status_is_an_error_at_the_filter() {
    let web = Web::new();
    web.project("Lamp", json!({}));
    let page = web.open("/projects?status=x", 422);
    assert_eq!(
        texts(&page, "[role=alert] a"),
        ["Status: this value is not one of the options. Choose one of them."]
    );
    assert!(page.text().contains("the list is not shown."));
    assert!(cells(&page, "Projects").is_empty());
    assert!(!page.text().contains("1 project"));
}

#[test]
fn a_script_gets_the_same_complete_page() {
    let lamp = Lamp::new();
    lamp.archive("lamp");
    lamp.project("Radio", json!({}));
    for (path, action, sort_links) in [
        ("/projects", "/projects", 0),
        ("/projects/lamp?builds=2", "/projects/lamp", 5),
    ] {
        let mut request = lamp.site.request(Method::GET, path);
        set(&mut request, "hx-request", "true");
        let partial = lamp.site.send(request);
        let without_keys = |answer: &Answer| {
            let mut text = answer.text().to_owned();
            for name in [KEY, "csrf"] {
                let selector = format!("input[name={name}]");
                if text.contains(&format!("name=\"{name}\"")) {
                    text = text.replace(&answer.attribute(&selector, "value"), "");
                }
            }
            text
        };
        let page = lamp.open(path, 200);
        assert_eq!(without_keys(&partial), without_keys(&page));
        // The checker compares the other attributes of each element that has this one.
        assert_eq!(page.attribute("#filter-form", "hx-get"), action);
        assert_eq!(page.texts("thead a[hx-get]").len(), sort_links);
    }
}

// The form.

#[test]
fn a_project_is_added() {
    let web = Web::new();
    let form = Sheet::of(&web.open("/new-project", 200), "/projects");
    let page = web.save(
        &form.with(&[
            ("name", "Desk lamp"),
            ("slug", "lamp"),
            ("currency", "USD"),
            ("description", "Warm\r\nlight"),
        ]),
        "/projects/lamp",
        "Saved.",
    );
    assert_eq!(texts(&page, "h1"), ["Desk lamp"]);
    assert_eq!(texts(&page, "main .recorded-text"), ["Warm\nlight"]);
    let stored = web.stored("lamp");
    assert_eq!(stored["description"], "Warm\nlight");
    assert_eq!(stored["currency"], "USD");

    let form = Sheet::of(&web.open("/new-project", 200), "/projects");
    web.save(
        &form.with(&[("name", "Wall clock")]),
        "/projects/wall-clock",
        "Saved.",
    );
    assert_eq!(web.stored("wall-clock")["currency"], Value::Null);
}

#[test]
fn the_form_of_a_project_says_what_it_needs() {
    let web = Web::new();
    web.project("Lamp", json!({}));
    for (url, path, links, slug, hint) in [
        (
            "/new-project",
            &["Projects", "Add project"][..],
            &["/projects"][..],
            "Slug",
            "Used in links and commands. Left empty, it is made from the name.",
        ),
        (
            "/projects/lamp/edit",
            &["Projects", "Lamp", "Edit project"],
            &["/projects", "/projects/lamp"],
            "Slug (required)",
            "Used in links and commands.",
        ),
    ] {
        let page = web.open(url, 200);
        assert_eq!(texts(&page, "h1"), path[path.len() - 1..]);
        assert_eq!(texts(&page, ".breadcrumbs li"), path);
        assert_eq!(hrefs(&page, ".breadcrumbs a"), links);
        assert_eq!(
            texts(&page, "main form label"),
            ["Name (required)", slug, "Costing currency", "Description"]
        );
        assert_eq!(texts(&page, ".field-hint"), [hint]);
    }
}

#[test]
fn a_wrong_project_is_refused_at_its_controls() {
    let web = Web::new();
    web.project("Radio", json!({}));
    let before = web.stored("radio");
    for (url, action) in [
        ("/new-project", "/projects"),
        ("/projects/radio/edit", "/projects/radio"),
    ] {
        let form = Sheet::of(&web.open(url, 200), action);
        let page = web.send(
            &form.with(&[("name", " "), ("currency", "usd"), ("description", "Kept")]),
            422,
        );
        let errors = texts(&page, "[role=alert] a");
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert_eq!(errors[0], "Name: enter a name.");
        assert!(errors[1].starts_with("Costing currency: "), "{errors:?}");
        let again = Sheet::of(&page, action);
        assert_eq!(again.get(KEY), form.get(KEY));
        assert_eq!(again.get("currency"), "usd");
        assert_eq!(again.get("description"), "Kept");

        let page = web.send(&form.with(&[("name", "A"), ("slug", "Not a slug")]), 422);
        let errors = texts(&page, "[role=alert] a");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("Slug: this value "), "{errors:?}");
    }
    let form = Sheet::of(&web.open("/projects/radio/edit", 200), "/projects/radio");
    let page = web.send(&form.with(&[("slug", "")]), 422);
    assert_eq!(texts(&page, "[role=alert] a"), ["Slug: enter a slug."]);
    assert_eq!(web.stored("radio"), before);
}

#[test]
fn a_taken_slug_links_to_its_project() {
    let web = Web::new();
    web.project("Radio", json!({}));
    web.project("Lamp", json!({}));
    for (url, action) in [
        ("/new-project", "/projects"),
        ("/projects/lamp/edit", "/projects/lamp"),
    ] {
        let form = Sheet::of(&web.open(url, 200), action);
        let page = web.send(&form.with(&[("name", "Other"), ("slug", "radio")]), 409);
        assert!(hrefs(&page, "[role=alert] a").contains(&"/projects/radio".to_owned()));
        assert_eq!(Sheet::of(&page, action).get("slug"), "radio");
    }
}

#[test]
fn an_edit_changes_only_what_differs() {
    let web = Web::new();
    let texts = json!({ "currency": "EUR", "description": "One\r\ntwo" });
    web.project("Lamp", texts);
    let description = web.stored("lamp")["description"].clone();
    let form = Sheet::of(&web.open("/projects/lamp/edit", 200), "/projects/lamp");
    web.save(
        &form.with(&[("name", "Desk lamp")]),
        "/projects/lamp",
        "Saved.",
    );
    let stored = web.stored("lamp");
    assert_eq!(stored["name"], "Desk lamp");
    assert_eq!(stored["currency"], "EUR");
    // Not even its line breaks.
    assert_eq!(stored["description"], description);

    let form = Sheet::of(&web.open("/projects/lamp/edit", 200), "/projects/lamp");
    web.save(
        &form.with(&[("currency", ""), ("description", "")]),
        "/projects/lamp",
        "Saved.",
    );
    let stored = web.stored("lamp");
    assert_eq!(stored["currency"], Value::Null);
    assert_eq!(stored["description"], Value::Null);
}

#[test]
fn a_change_by_somebody_else_is_shown_before_it_is_replaced() {
    let web = Web::new();
    web.project("Lamp", json!({ "description": "Old" }));
    let form = Sheet::of(&web.open("/projects/lamp/edit", 200), "/projects/lamp");
    web.update("lamp", json!({ "description": "Theirs" }));
    let current = web.stored("lamp")["revision"].to_string();
    let form = form.with(&[("description", "Mine")]);
    let page = web.send(&form, 409);
    assert_eq!(page.text().matches("Now stored").count(), 1);
    assert!(page.text().contains("Theirs"));
    let again = Sheet::of(&page, "/projects/lamp");
    assert_eq!(again.get("description"), "Mine");
    assert_eq!(again.get("expected_revision"), current);
    web.save(&again, "/projects/lamp", "Saved.");
    assert_eq!(web.stored("lamp")["description"], "Mine");
}

#[test]
fn a_change_by_somebody_else_is_noticed_after_another_error() {
    let web = Web::new();
    web.project("Lamp", json!({}));
    let form = Sheet::of(&web.open("/projects/lamp/edit", 200), "/projects/lamp");
    web.update("lamp", json!({ "description": "Theirs" }));
    let stored = web.stored("lamp");
    let page = web.send(&form.with(&[("currency", "usd")]), 422);
    let again = Sheet::of(&page, "/projects/lamp");
    // Not the current one: this page does not say what somebody else saved.
    assert_eq!(
        again.get("expected_revision"),
        form.get("expected_revision")
    );
    let page = web.send(&again.with(&[("currency", "USD")]), 409);
    assert!(page.text().contains("Now stored"));
    assert!(page.text().contains("Theirs"));
    assert_eq!(web.stored("lamp"), stored);
}

#[test]
fn an_edit_without_its_revision_saves_nothing() {
    let web = Web::new();
    web.project("Lamp", json!({}));
    let form = Sheet::of(&web.open("/projects/lamp/edit", 200), "/projects/lamp");
    web.update("lamp", json!({ "description": "Theirs" }));
    let stored = web.stored("lamp");
    let form = form.with(&[("name", "Mine")]);
    let mut without = form.clone();
    without
        .fields
        .retain(|(name, _)| name != "expected_revision");
    let malformed = ["", "x", "1.5", "99999999999999999999"]
        .map(|revision| form.with(&[("expected_revision", revision)]));
    for sent in malformed.into_iter().chain([without]) {
        let page = web.send(&sent, 422);
        assert!(
            page.text()
                .contains("the form did not arrive completely. Submit it again."),
            "{}",
            page.text()
        );
        assert_eq!(web.stored("lamp"), stored);
        // The next submit would replace this.
        assert!(page.text().contains("Now stored"));
        assert!(page.text().contains("Theirs"));
        let again = Sheet::of(&page, "/projects/lamp");
        assert_eq!(again.get("name"), "Mine");
        assert_eq!(
            again.get("expected_revision"),
            stored["revision"].to_string()
        );
    }
}

#[test]
fn a_changed_slug_is_the_new_address() {
    let web = Web::new();
    web.project("Lamp", json!({}));
    let form = Sheet::of(&web.open("/projects/lamp/edit", 200), "/projects/lamp");
    let form = form.with(&[("slug", "desk-lamp"), ("name", "Desk lamp")]);
    web.save(&form, "/projects/desk-lamp", "Saved.");
    let stored = web.stored("desk-lamp");
    // The user sent the form twice.
    web.save(&form, "/projects/desk-lamp", "Saved.");
    assert_eq!(web.stored("desk-lamp"), stored);
    web.open("/projects/lamp", 404);

    // The same key with other values is another matter, also at an address that is gone.
    let page = web.send(&form.with(&[("name", "Other")]), 409);
    assert_eq!(hrefs(&page, "[role=alert] a"), ["/projects"]);
    assert_eq!(web.stored("desk-lamp"), stored);
    let gone = form.with(&[(KEY, OTHER_KEY), ("name", "Other")]);
    web.send(&gone, 404);

    let form = Sheet::of(
        &web.open("/projects/desk-lamp/edit", 200),
        "/projects/desk-lamp",
    );
    let form = form.with(&[("name", "Reading lamp")]);
    web.save(&form, "/projects/desk-lamp", "Saved.");
    web.save(&form, "/projects/desk-lamp", "Saved.");
    let page = web.send(&form.with(&[("name", "Other")]), 409);
    assert_eq!(hrefs(&page, "[role=alert] a"), ["/projects/desk-lamp"]);
    assert_eq!(web.stored("desk-lamp")["name"], "Reading lamp");
}

#[test]
fn a_repeated_add_makes_one_project() {
    let web = Web::new();
    let form = Sheet::of(&web.open("/new-project", 200), "/projects");
    let form = form.with(&[("name", "Lamp")]);
    web.save(&form, "/projects/lamp", "Saved.");
    web.save(&form, "/projects/lamp", "Saved.");
    let page = web.send(&form.with(&[("name", "Radio")]), 409);
    assert_eq!(hrefs(&page, "[role=alert] a"), ["/projects"]);
    assert_eq!(cells(&web.open("/projects", 200), "Projects").len(), 1);
}

#[test]
fn a_project_can_be_named_new() {
    let web = Web::new();
    let part = web.part("LED", json!({}));
    let form = Sheet::of(&web.open("/new-project", 200), "/projects");
    web.save(&form.with(&[("name", "New")]), "/projects/new", "Saved.");
    web.lines("new", json!([{ "part_id": part, "quantity": 1 }]));
    for page in ["", "/edit", "/archive", "/bom/new"] {
        web.open(&format!("/projects/new{page}"), 200);
    }
    let line = web.open(&format!("/projects/new/bom/{part}"), 200);
    assert_eq!(texts(&line, "h1"), ["Edit BOM line"]);
}

// Archive and restore.

#[test]
fn a_confirmation_changes_nothing_by_itself() {
    let lamp = Lamp::new();
    let line = lamp.line_page(&lamp.led);
    let stored = lamp.stored("lamp");
    for (page, cancel, question, sentence, path) in [
        (
            "/projects/lamp/archive",
            "/projects/lamp",
            "Archive “Desk lamp”?",
            "It cannot be changed until you restore it. Its BOM and the parts taken for it are \
             kept.",
            &["Projects", "Desk lamp", "Archive project"][..],
        ),
        (
            &format!("{line}/remove"),
            &line,
            "Remove “LED” from the BOM?",
            "The line is deleted with its references and notes, which cannot be undone. Stock \
             already taken stays with the project.",
            &["Projects", "Desk lamp", "Edit BOM line", "Remove line"],
        ),
    ] {
        let answer = lamp.open(page, 200);
        assert_eq!(texts(&answer, "h1"), [question]);
        assert_eq!(texts(&answer, "main .sentence"), [sentence]);
        assert_eq!(texts(&answer, ".breadcrumbs li"), path);
        // The last link leads where "Cancel" does.
        let links = hrefs(&answer, ".breadcrumbs a");
        assert_eq!(links.last().map(String::as_str), Some(cancel));
        assert_eq!(answer.texts("main form").len(), 1);
        assert!(hrefs(&answer, "main .actions a").contains(&cancel.to_owned()));
        Sheet::of(&answer, page);
    }
    assert_eq!(lamp.stored("lamp"), stored);
    assert_eq!(lamp.line("lamp", &lamp.led)["quantity"], 3);
}

#[test]
fn a_project_is_archived_and_restored() {
    let lamp = Lamp::new();
    let archive = "/projects/lamp/archive";
    let form = Sheet::of(&lamp.open(archive, 200), archive);
    lamp.save(&form, "/projects/lamp", "Archived.");
    let page = lamp.save(&form, "/projects/lamp", "Archived.");
    assert_eq!(lamp.stored("lamp")["status"], "archived");
    let form = Sheet::of(&page, "/projects/lamp/restore");
    lamp.save(&form, "/projects/lamp", "Restored.");
    lamp.save(&form, "/projects/lamp", "Restored.");
    assert_eq!(lamp.stored("lamp")["status"], "active");
}

#[test]
fn an_archived_project_can_only_be_restored() {
    let lamp = Lamp::new();
    let forms = Forms::of(&lamp);
    lamp.archive("lamp");
    let stored = lamp.stored("lamp");
    let led = lamp.line_page(&lamp.led);
    let assert_refused = |page: &Answer, submitted: &str| {
        let alert = texts(page, "[role=alert]").concat();
        assert!(
            alert.contains("this project is archived. Restore it to change it."),
            "{alert}"
        );
        assert_eq!(texts(page, "h1"), ["Desk lamp"]);
        assert_ne!(key_at(page, RESTORE_KEY), submitted);
    };
    for page in ["edit", "archive", "bom/new"] {
        assert_refused(&lamp.open(&format!("/projects/lamp/{page}"), 409), "");
    }
    assert_refused(&lamp.open(&format!("{led}/remove"), 409), "");
    for form in &forms.of_active {
        // Also the wrong form of an archived project cannot be sent again.
        for sent in [form.clone(), form.with(&[("csrf", "x")])] {
            if form.action == "/projects" {
                continue;
            }
            assert_refused(&lamp.send(&sent, 409), form.get(KEY));
        }
    }
    assert_eq!(lamp.stored("lamp"), stored);
}

// All forms.

/// Every form of the pages, with values that would be saved.
struct Forms {
    of_active: Vec<Sheet>,
}

impl Forms {
    fn of(lamp: &Lamp) -> Self {
        let line = lamp.line_page(&lamp.led);
        let remove = format!("{line}/remove");
        let new = lamp.part("Switch", json!({}));
        let form = |url: &str, action: &str, changes: &[(&str, &str)]| {
            Sheet::of(&lamp.open(url, 200), action).with(changes)
        };
        let edit = "/projects/lamp/edit";
        let of_active = vec![
            form("/new-project", "/projects", &[("name", "Radio")]),
            form(edit, "/projects/lamp", &[("name", "Lamp")]),
            form("/projects/lamp/archive", "/projects/lamp/archive", &[]),
            form(
                "/projects/lamp/bom/new",
                "/projects/lamp/bom",
                &[("part_id", &new), ("quantity", "2")],
            ),
            form(&line, &line, &[("quantity", "9")]),
            form(&remove, &remove, &[]),
            form(
                "/projects/lamp",
                "/projects/lamp/take",
                &[("builds", "2"), ("partial", "true")],
            ),
        ];
        Self { of_active }
    }
}

/// The restore form of another project, which is archived.
fn restore_form(web: &Web) -> Sheet {
    web.project("Old radio", json!({ "slug": "old" }));
    web.archive("old");
    Sheet::of(&web.open("/projects/old", 200), "/projects/old/restore")
}

/// Checks that a form is shown again with its values and its key.
#[track_caller]
fn assert_again(page: &Answer, sent: &Sheet) -> Sheet {
    let again = Sheet::of(page, &sent.action);
    for (name, value) in &sent.fields {
        if name != "csrf" {
            assert_eq!(again.get(name), value, "{}: {name}", sent.action);
        }
    }
    again
}

#[test]
fn a_form_with_an_old_token_can_be_sent_again() {
    let lamp = Lamp::new();
    let mut forms = Forms::of(&lamp).of_active;
    forms.push(restore_form(&lamp));
    let before = (lamp.stored("lamp"), lamp.stored("old"), lamp.movements());
    let mut again = Vec::new();
    for form in &forms {
        let page = lamp.send(&form.with(&[("csrf", "x")]), 403);
        let alert = texts(&page, "[role=alert]").concat();
        assert!(alert.contains("this form was open for too long"), "{alert}");
        let form = assert_again(&page, form);
        assert_ne!(form.get("csrf"), "x");
        again.push(form);
    }
    let after = (lamp.stored("lamp"), lamp.stored("old"), lamp.movements());
    assert_eq!(after, before);
    // The page that comes back works.
    for form in again {
        if form.action.ends_with("/restore") || form.action.ends_with("/take") {
            let status = if form.action.ends_with("/take") {
                200
            } else {
                303
            };
            lamp.send(&form, status);
        }
    }
    assert_eq!(lamp.stored("old")["status"], "active");
}

/// Holds the only write transaction of a store.
struct Hold;

thread_local! {
    static HELD: std::cell::RefCell<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>> =
        const { std::cell::RefCell::new(None) };
}

impl Op for Hold {
    const NAME: &'static str = "test_hold";
    const DESCRIPTION: &'static str = "Holds the write lock until the test has its answers.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = BomGetInput;
    type Output = BomRemoveLinesOutput;
    type Prepared = ();

    fn run(_: &Tx<'_>, _: &BomGetInput, (): ()) -> Result<BomRemoveLinesOutput> {
        let (held, done) = HELD.take().unwrap();
        held.send(()).unwrap();
        let _ = done.recv();
        Err(Error::invalid_input("project", "nothing to save"))
    }
}

/// Runs something while another process writes to the store.
fn while_busy<T>(site: &Site, act: impl FnOnce() -> T) -> T {
    let (held, is_held) = mpsc::channel();
    let (done, is_done) = mpsc::channel();
    let home = site.home().clone();
    let holder = thread::spawn(move || {
        HELD.set(Some((held, is_done)));
        let input = BomGetInput {
            project: "lamp".into(),
            builds: 1,
            currency: None,
        };
        let meta = CallMeta {
            actor: "test".into(),
            idempotency_key: None,
        };
        Buhin::open(&home)
            .unwrap()
            .run::<Hold>(input, &meta)
            .unwrap_err()
    });
    is_held.recv_timeout(Duration::from_secs(20)).unwrap();
    let result = act();
    drop(done);
    holder.join().unwrap();
    result
}

/// Takes as long as a write waits for another one: 30 seconds.
#[test]
fn a_form_can_be_sent_again_when_the_store_is_busy() {
    let lamp = Lamp::new();
    let mut forms = Forms::of(&lamp).of_active;
    forms.push(restore_form(&lamp));
    let site = &lamp.site;
    let answers = while_busy(site, || {
        site.runtime.block_on(async {
            let sent: Vec<_> = forms
                .iter()
                .map(|form| tokio::spawn(answer(site.router.clone(), form.request(site))))
                .collect();
            let mut answers = Vec::new();
            for one in sent {
                answers.push(one.await.unwrap());
            }
            answers
        })
    });
    for (form, page) in forms.iter().zip(&answers) {
        assert_eq!(page.status, 503, "{}: {}", form.action, page.text());
        lamp.check(&form.action, page);
        let alert = texts(page, "[role=alert]").concat();
        assert!(alert.contains("the inventory is busy"), "{alert}");
        assert_again(page, form);
    }
    assert_eq!(lamp.stored("old")["status"], "archived");
    assert_eq!(lamp.movements(), 2);
}

/// If that read failed after the parts were taken, the page would say that nothing was.
#[test]
fn the_project_is_read_before_its_parts_are_taken() {
    let lamp = Lamp::new();
    let mut form = Sheet::of(&lamp.open("/projects/lamp", 200), "/projects/lamp/take");
    form.action = "/projects/gone/take".to_owned();
    // The write would wait 30 seconds for its turn.
    let waited = while_busy(&lamp.site, || {
        let start = Instant::now();
        lamp.send(&form, 404);
        start.elapsed()
    });
    assert!(waited < Duration::from_secs(20), "{waited:?}");
}

#[test]
fn a_key_belongs_to_one_request() {
    let lamp = Lamp::new();
    let forms = Forms::of(&lamp).of_active;
    // Another window of the browser used the key with each operation.
    let restore = restore_form(&lamp);
    lamp.save(&restore, "/projects/old", "Restored.");
    let key = [(KEY, restore.get(KEY))];
    let send = |url: &str, action: &str, changes: &[(&str, &str)], status| {
        let form = Sheet::of(&lamp.open(url, 200), action).with(changes);
        lamp.send(&form.with(&key), status);
    };
    let (resistor, wire) = (lamp.line_page(&lamp.resistor), lamp.line_page(&lamp.wire));
    let remove = format!("{wire}/remove");
    send("/new-project", "/projects", &[("name", "Clock")], 303);
    send(&resistor, &resistor, &[("refs", "R9")], 303);
    send(&remove, &remove, &[], 303);
    let partial = [("partial", "true")];
    send("/projects/lamp", "/projects/lamp/take", &partial, 200);
    let before = (lamp.stored("lamp"), lamp.movements());
    for form in &forms {
        let sent = form.with(&key);
        let page = lamp.send(&sent, 409);
        assert_again(&page, &sent);
        let target = if form.action == "/projects" {
            "/projects"
        } else {
            "/projects/lamp"
        };
        assert_eq!(hrefs(&page, "[role=alert] a"), [target], "{}", form.action);
    }
    assert_eq!((lamp.stored("lamp"), lamp.movements()), before);

    lamp.save(&forms[1], "/projects/lamp", "Saved.");
    lamp.archive("old");
    let sent = Sheet::of(&lamp.open("/projects/old", 200), &restore.action);
    let sent = sent.with(&[(KEY, forms[1].get(KEY))]);
    let page = lamp.send(&sent, 409);
    assert_eq!(key_at(&page, RESTORE_KEY), sent.get(KEY));
    assert_eq!(lamp.stored("old")["status"], "archived");
}

#[test]
fn only_the_form_that_failed_repeats_its_key() {
    let lamp = Lamp::new();
    let page = lamp.open("/projects/lamp", 200);
    let take = Sheet::of(&page, "/projects/lamp/take");
    let failed = lamp.send(&take.with(&[("builds", "x")]), 422);
    assert_eq!(key_at(&failed, TAKE_KEY), take.get(KEY));
    // Without a failure each page has keys of its own.
    let next = lamp.open("/projects/lamp", 200);
    assert_ne!(key_at(&next, TAKE_KEY), take.get(KEY));
    lamp.archive("lamp");
    let page = lamp.open("/projects/lamp", 200);
    let restore = Sheet::of(&page, "/projects/lamp/restore");
    let failed = lamp.send(&restore.with(&[("csrf", "x")]), 403);
    assert_eq!(key_at(&failed, RESTORE_KEY), restore.get(KEY));
    let refused = lamp.send(&take, 409);
    assert_ne!(key_at(&refused, RESTORE_KEY), take.get(KEY));
}

#[test]
fn a_project_that_does_not_exist_has_no_pages() {
    let lamp = Lamp::new();
    let below = |page: &str| format!("/projects/none{page}");
    let line = format!("/bom/{}", lamp.led);
    let pages = [
        "",
        "/edit",
        "/archive",
        "/bom/new",
        "/bom/export?format=csv",
        &line,
    ];
    for page in pages
        .map(below)
        .into_iter()
        .chain([below(&format!("{line}/remove"))])
    {
        let page = lamp.open(&page, 404);
        assert_eq!(texts(&page, "h1"), ["Project not found"]);
    }
    let mut forms = Forms::of(&lamp).of_active;
    forms.push(restore_form(&lamp));
    for form in forms.iter_mut().skip(1) {
        let slug = if form.action.contains("lamp") {
            "lamp"
        } else {
            "old"
        };
        form.action = form.action.replacen(slug, "none", 1);
        let page = lamp.send(form, 404);
        assert_eq!(texts(&page, "h1"), ["Project not found"], "{}", form.action);
    }
}

#[test]
fn an_address_that_only_writes_has_no_page() {
    let lamp = Lamp::new();
    let stored = lamp.stored("lamp");
    for page in ["take", "restore", "bom"] {
        lamp.open(&format!("/projects/lamp/{page}"), 405);
    }
    assert_eq!(lamp.stored("lamp"), stored);
    assert_eq!(lamp.movements(), 2);
}

#[test]
fn stored_text_is_never_markup() {
    let mut web = Web::new();
    web.hostile = true;
    let text = json!({ "slug": "lamp", "description": HOSTILE, "currency": "USD" });
    web.project(HOSTILE, text);
    let [line, free, retired] = [0, 1, 2].map(|number| {
        let mpn = format!("{HOSTILE}{number}");
        let traits = json!({
            "manufacturer": HOSTILE, "mpn": mpn, "package": HOSTILE, "location": HOSTILE,
        });
        web.part(HOSTILE, traits)
    });
    let listing = json!({ "supplier": HOSTILE, "sku": HOSTILE });
    let offer = web.offer(&line, listing.clone(), "USD", "1");
    web.offer(
        &line,
        json!({ "supplier": HOSTILE, "url": "https://example.com/1" }),
        "USD",
        "2",
    );
    let old = web.offer(&retired, listing, "USD", "1");
    let text = json!({ "refs": HOSTILE, "notes": HOSTILE, "quantity": 2 });
    let of = |part: &str, offer: &str| {
        let mut line = text.clone();
        line["part_id"] = part.into();
        line["offer_id"] = offer.into();
        line
    };
    web.lines("lamp", json!([of(&line, &offer), of(&retired, &old)]));
    assert_eq!(web.remove_offer(&old), "retired");
    let page = format!("/projects/lamp/bom/{line}");
    let pages = [
        "/projects",
        "/projects/lamp",
        "/projects/lamp?builds=x",
        "/projects/lamp/archive",
        "/projects/lamp/bom/new",
        &page,
        &format!("/projects/lamp/bom/{retired}"),
        &format!("{page}/remove"),
    ];
    for page in pages {
        let status = if page.contains("=x") { 422 } else { 200 };
        web.open(page, status);
    }
    web.open("/projects/lamp/edit", 200);

    let entered = [("name", HOSTILE), ("slug", HOSTILE), ("currency", HOSTILE)];
    let form = Sheet::of(&web.open("/new-project", 200), "/projects");
    assert_again(&web.send(&form.with(&entered), 422), &form.with(&entered));
    let form = Sheet::of(
        &web.open("/projects/lamp/bom/new", 200),
        "/projects/lamp/bom",
    );
    let entered = [
        ("part_id", &*free),
        ("quantity", HOSTILE),
        ("refs", HOSTILE),
    ];
    let page_again = web.send(&form.with(&entered), 422);
    assert_eq!(
        Sheet::of(&page_again, "/projects/lamp/bom").get("refs"),
        HOSTILE
    );
    for status in ["builds", "currency"] {
        let query = "%3Cb%20title%3D%22x%22%3E%26%27";
        web.open(&format!("/projects/lamp?{status}={query}"), 422);
    }

    let take = Sheet::of(&web.open("/projects/lamp", 200), "/projects/lamp/take");
    web.send(&take, 409);
    web.send(&take.with(&[("partial", "true")]), 200);
    web.archive("lamp");
    web.open("/projects/lamp", 200);
    web.open(&page, 200);
    web.open("/projects/lamp/edit", 409);
}

#[test]
fn an_unknown_notice_says_nothing() {
    let lamp = Lamp::new();
    let page = lamp.open("/projects/lamp?notice=x", 200);
    assert!(page.texts(".alert").is_empty());
}

#[test]
fn a_line_that_does_not_exist_has_no_pages() {
    let lamp = Lamp::new();
    let other = lamp.part("Switch", json!({}));
    let line = lamp.line_page(&lamp.led);
    let edit = Sheet::of(&lamp.open(&line, 200), &line).with(&[("quantity", "1")]);
    for id in [&other, NO_PART, "x"] {
        let page = lamp.line_page(id);
        for page in [page.clone(), format!("{page}/remove")] {
            let answer = lamp.open(&page, 404);
            assert_eq!(texts(&answer, "h1"), ["BOM line not found"], "{page}");
        }
        let mut form = edit.clone();
        form.action = page;
        let answer = lamp.send(&form, 404);
        assert_eq!(texts(&answer, "h1"), ["BOM line not found"], "{id}");
    }
    assert_eq!(lamp.line("lamp", &other), Value::Null);
}

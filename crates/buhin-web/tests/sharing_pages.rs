//! Import, check and export of `.buhin` files (DESIGN sections 4.9 and 5.3).
#![cfg(test)]

mod support;

use std::fs;
use std::io::Cursor;
use std::thread::sleep;
use std::time::{Duration, Instant};

use buhin_core::op::CallMeta;
use buhin_core::package::{Package, write_package};
use buhin_core::{call_with_stand_in, home};
use buhin_web::pages::sharing;
use buhin_web::temp::TempFile;
use serde_json::{Value, json};

use support::busy::while_busy;
use support::check::Page;
use support::forms::{Filled, HOSTILE, UNKNOWN};
use support::http::{Answer, Site, answer};
use support::projects::{cells, hrefs};

const IMPORT: &str = "/sharing/import";
const CHECK: &str = "/sharing/check";
const NO_PARTS: &str = "There are no parts to export yet.";

/// Exports to a file and returns its content. The API does not serve this operation.
#[track_caller]
fn package(site: &Site, mut input: Value) -> Vec<u8> {
    let temp = TempFile::new(site.home()).unwrap();
    input["dest"] = json!("parts.buhin");
    let buhin = buhin_core::open(site.home()).unwrap();
    let file = Some(temp.path().to_owned());
    call_with_stand_in(&buhin, "package_export", input, &CallMeta::default(), file).unwrap();
    fs::read(temp.path()).unwrap()
}

#[track_caller]
fn everything(site: &Site) -> Vec<u8> {
    package(site, json!({"all": true}))
}

/// The import form with these values, which is sent to `action`.
#[track_caller]
fn form(site: &Site, action: &str, changes: &[(&str, &str)]) -> Filled {
    let form = site.page("/sharing").form("#import-form").with(changes);
    Filled {
        action: action.to_owned(),
        ..form
    }
}

/// Sends a file and checks the page that answers.
#[track_caller]
fn send(site: &Site, action: &str, changes: &[(&str, &str)], file: &[u8], status: u16) -> Answer {
    let form = form(site, action, changes);
    site.submit_file(&form, "lamp.buhin", file)
        .assert_page(status, action)
}

/// A page that shows text like [`HOSTILE`].
fn hostile(url: &str) -> Page<'_> {
    Page {
        hostile: true,
        ..Page::new(url, "")
    }
}

fn update(site: &Site, part: &str, patch: Value) {
    let revision = site.stored(part)["revision"].clone();
    let input = json!({"part_id": part, "expected_revision": revision, "patch": patch});
    site.output("part_update", &input);
}

fn archive(site: &Site, part: &str) {
    site.output("part_archive", &json!({"part_id": part}));
}

/// The number of parts, also archived ones.
fn parts(site: &Site) -> i64 {
    let found = site.output("part_search", &json!({"include_archived": true}));
    found["total"].as_i64().unwrap()
}

/// The number of contents in the store of files.
fn blobs(site: &Site) -> usize {
    fn files(directory: &std::path::Path) -> usize {
        let Ok(entries) = fs::read_dir(directory) else {
            return 0;
        };
        let entries = entries.map(|entry| entry.unwrap().path());
        entries
            .map(|path| if path.is_dir() { files(&path) } else { 1 })
            .sum()
    }
    files(&home::blobs(site.home()))
}

/// Adds a file to a part through its page. Its content is its name.
#[track_caller]
fn attach(site: &Site, part: &str, filename: &str, notes: &str) {
    let form = site.page(&format!("/parts/{part}")).form("#file-form");
    let form = form.with(&[("notes", notes)]);
    let added = site.submit_file(&form, filename, filename.as_bytes());
    added.assert_leads_to(&format!("/parts/{part}?notice=saved"));
}

/// The file of a download, after it was removed from the server.
#[track_caller]
fn downloaded(site: &Site, url: &str) -> Vec<u8> {
    let file = site.get(url);
    assert_eq!(file.status, 200, "{}", file.text());
    let deadline = Instant::now() + Duration::from_secs(60);
    while fs::read_dir(home::tmp(site.home())).unwrap().count() > 0 {
        assert!(Instant::now() < deadline, "the file is not removed");
        site.runtime.block_on(tokio::task::yield_now());
        sleep(Duration::from_millis(10));
    }
    file.body
}

/// What a check of this file shows as the rows of its table.
#[track_caller]
fn contents(file: &[u8]) -> Vec<Vec<String>> {
    let other = Site::new();
    let page = send(&other, CHECK, &[], file, 200);
    cells(&page, "Parts in the file")
}

fn names(file: &[u8]) -> Vec<String> {
    let rows = contents(file).into_iter();
    rows.map(|mut row| row.remove(0)).collect()
}

// The page.

#[test]
fn the_page_has_both_forms() {
    let site = Site::new();
    site.add_part(json!({}));
    let slug = site.add_project("Desk lamp");
    let patch = json!({"project": slug, "patch": {"status": "archived"}});
    site.output("project_update", &patch);
    site.add_project("Clock");
    let page = site.page("/sharing");
    assert_eq!(page.texts("title"), ["Import and export · Buhin"]);
    assert_eq!(page.texts("h1"), ["Import and export"]);
    assert_eq!(
        page.texts("h2"),
        ["Import a .buhin file", "Export a .buhin file"]
    );
    let current = page.texts(".site-nav [aria-current=page]");
    assert_eq!(current, ["Import and export"]);

    let labels = [
        "Keep my version",
        "Replace the description, parameters and notes with those in the file. This cannot be \
         undone.",
        "Import parts that may be duplicates",
        "Add the stock in the file (new parts only)",
        "File (required)",
    ];
    assert_eq!(page.texts("#import-form label"), labels);
    let hint = "At most 256 MiB. After “Check file”, choose the file again to import it.";
    assert_eq!(page.texts("#import-form .field-hint"), [hint]);
    assert_eq!(page.attribute("#import-file", "accept"), ".buhin");
    let buttons = page.texts("#import-form button");
    assert_eq!(buttons, ["Import file", "Check file"]);
    assert_eq!(page.texts(".button-primary"), ["Import file"]);
    let import = page.form("#import-form");
    assert_eq!(import.action, IMPORT);
    assert_eq!(import.get("on_conflict"), "skip");
    for unticked in ["allow_duplicates", "stock"] {
        assert_eq!(import.get(unticked), "", "{unticked}");
    }

    let labels = [
        "All parts",
        "The parts of a project",
        "Project",
        "Include stock and location",
    ];
    assert_eq!(page.texts("#export-form label"), labels);
    let options = ["None", "Clock (clock)", "Desk lamp (desk-lamp, archived)"];
    assert_eq!(page.texts("#export-project option"), options);
    assert_eq!(page.texts("#export-form .field-hint"), [""; 0]);
    let says = "The file contains names, notes, extra data and listing links as they are \
                stored. Read them before you share it.";
    assert_eq!(page.texts(".sentence"), [says]);
    let export = page.form("#export-form");
    assert_eq!(export.action, "/sharing/export");
    assert_eq!(export.get("parts"), "all");
    assert_eq!(export.get("include_stock"), "");
    let buttons = page.texts("#export-form button");
    assert_eq!(buttons, ["Download .buhin file"]);
    site.assert_consistent();
}

#[test]
fn the_text_of_the_page_is_never_markup() {
    let site = Site::new();
    site.add_part(json!({}));
    let slug = site.add_project(HOSTILE);
    let page = site.get("/sharing");
    let page = page.assert_page_with(200, hostile("/sharing"));
    let option = format!("{HOSTILE} ({slug})");
    assert_eq!(page.texts("#export-project option"), ["None", &option]);

    // `HOSTILE` in each value of the query.
    let text = "%3Cb%20title%3D%22x%22%3E%26%27";
    let url = format!("/sharing/export?parts={text}&project={text}&include_stock={text}");
    let page = site.get(&url).assert_page_with(422, hostile(&url));
    let controls = ["export-parts", "export-project", "export-include_stock"];
    assert_eq!(page.invalid(), controls);

    let values = ["on_conflict", "allow_duplicates", "stock"].map(|name| (name, HOSTILE));
    for action in [IMPORT, CHECK] {
        let form = form(&site, action, &values);
        let page = site.submit_file(&form, "x.buhin", b"x");
        let page = page.assert_page_with(422, hostile(action));
        assert_eq!(page.invalid().len(), 3);
    }
    site.assert_consistent();
}

#[test]
fn without_parts_there_is_nothing_to_export() {
    let site = Site::new();
    let assert_empty = || {
        let page = site.page("/sharing");
        assert_eq!(page.texts(".empty-state"), [NO_PARTS]);
        assert_eq!(page.texts(".sentence").len(), 0);
        assert_eq!(page.texts("#export-form").len(), 0);
        assert_eq!(page.texts("#import-form").len(), 1);
    };
    assert_empty();
    archive(&site, &site.add_part(json!({})));
    assert_empty();
    site.assert_consistent();
}

/// Also after an error, whose summary links to the controls.
#[test]
fn an_export_without_any_part_explains_itself() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let slug = site.add_project("Desk lamp");
    let lines = json!({"project": slug, "lines": [{"part_id": part, "quantity": 1}]});
    site.output("bom_set_lines", &lines);
    archive(&site, &part);
    for (query, control, text) in EXPORT_ERRORS {
        assert_export_error(&site, query, control, text);
    }
    let no_parts = "this project has no parts to export. Choose another one.";
    let query = "parts=project&project=desk-lamp";
    assert_export_error(&site, query, "export-project", no_parts);
    for query in ["", "?parts=all&include_stock=true"] {
        let url = format!("/sharing/export{query}");
        let page = site.get(&url).assert_page(422, &url);
        assert_eq!(page.invalid(), [""; 0]);
        assert_eq!(page.texts(".alert li"), [NO_PARTS]);
        assert_eq!(page.texts(".alert-title"), ["Error: nothing was exported."]);
        assert_eq!(page.texts("#export-form").len(), 1);
    }
    site.assert_consistent();
}

/// Wrong addresses of an export: the query, the control with the error and its text.
const EXPORT_ERRORS: [(&str, &str, &str); 5] = [
    (
        "parts=x",
        "export-parts",
        "this value is not one of the options. Choose one of them.",
    ),
    (
        "include_stock=x",
        "export-include_stock",
        "this value is not valid. Tick the box or leave it empty.",
    ),
    ("parts=project", "export-project", "choose the project."),
    (
        "parts=all&project=desk-lamp",
        "export-project",
        "“All parts” does not use a project. Choose “None”, or choose “The parts of a project”.",
    ),
    (
        "parts=project&project=no-such-project",
        "export-project",
        "this choice is no longer available. Choose again.",
    ),
];

#[track_caller]
fn assert_export_error(site: &Site, query: &str, control: &str, text: &str) {
    let url = format!("/sharing/export?{query}");
    let page = site.get(&url).assert_page(422, &url);
    let expected = [(control.to_owned(), format!("Error: {text}"))];
    assert_eq!(page.errors(), expected, "{query}");
    assert_eq!(page.texts(".alert-title"), ["Error: nothing was exported."]);
    assert_eq!(page.texts("h1"), ["Import and export"]);
    assert_eq!(page.texts("#import-form").len(), 1);
}

#[test]
fn an_export_that_is_not_possible_explains_itself() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    site.add_project("Desk lamp");
    for (query, control, text) in EXPORT_ERRORS {
        assert_export_error(&site, query, control, text);
    }
    let query = "parts=project&project=desk-lamp&include_stock=true";
    let no_parts = "this project has no parts to export. Choose another one.";
    assert_export_error(&site, query, "export-project", no_parts);
    let form = site
        .get(&format!("/sharing/export?{query}"))
        .form("#export-form");
    for (name, value) in [
        ("parts", "project"),
        ("project", "desk-lamp"),
        ("include_stock", "true"),
    ] {
        assert_eq!(form.get(name), value);
    }
    // An id is no option of the select, although the operation takes one.
    let slug = site.add_project("Clock");
    let lines = json!({"project": slug, "lines": [{"part_id": part, "quantity": 1}]});
    site.output("bom_set_lines", &lines);
    downloaded(
        &site,
        &format!("/sharing/export?parts=project&project={slug}"),
    );
    let project = site.output("project_get", &json!({"project": slug}));
    let id = project["project"]["id"].as_str().unwrap();
    let gone = "this choice is no longer available. Choose again.";
    let query = format!("parts=project&project={id}");
    assert_export_error(&site, &query, "export-project", gone);

    let url = "/sharing/export?parts=x&include_stock=x";
    let page = site.get(url).assert_page(422, url);
    assert_eq!(page.invalid(), ["export-parts", "export-include_stock"]);
    assert_eq!(page.form("#export-form").get("parts"), "all");
    site.assert_consistent();
}

#[test]
fn a_project_beyond_the_limit_can_be_exported_and_stays_chosen() {
    let site = Site::new();
    site.add_part(json!({}));
    let buhin = buhin_core::open(site.home()).unwrap();
    for number in 0..501 {
        let project = json!({"name": format!("p{number:03}")});
        let meta = CallMeta {
            idempotency_key: Some(format!("project-{number}")),
            ..CallMeta::default()
        };
        buhin.call("project_create", project, &meta).unwrap();
    }
    let page = site.page("/sharing");
    let hint = "Only the first 500 of 501 projects are listed.";
    assert_eq!(page.texts("#export-project-hint"), [hint]);
    let options = page.texts("#export-project option");
    assert_eq!(options.len(), 501);
    assert!(!options.contains(&"p500 (p500)".to_owned()));
    let url = "/sharing/export?parts=project&project=p500";
    let page = site.get(url).assert_page(422, url);
    assert_eq!(page.form("#export-form").get("project"), "p500");
    let no_parts = "Error: this project has no parts to export. Choose another one.";
    assert_eq!(page.texts("#export-project-error"), [no_parts]);
    site.assert_consistent();
}

// The import.

/// A store with two parts, one of them with an offer and a file.
fn sender() -> (Site, String, String) {
    let site = Site::new();
    let resistor = site.add_part(json!({
        "name": "10k resistor", "manufacturer": "Yageo", "mpn": "RC0805", "package": "0805",
        "initial_stock": 250, "location": "Drawer A3",
    }));
    site.add_offer(&resistor, json!({"sku": "C1"}));
    attach(&site, &resistor, "reel.txt", "");
    let wire = site.add_part(json!({"name": "Wire", "category": "other", "stock_unit": "m"}));
    (site, resistor, wire)
}

#[test]
fn an_import_brings_the_parts_in_once() {
    let (from, resistor, wire) = sender();
    // Neither the order of the names nor that of the ids.
    let parts_of_file = json!({"part_ids": [wire, resistor], "include_stock": true});
    let file = package(&from, parts_of_file);
    let site = Site::new();
    let page = send(&site, IMPORT, &[], &file, 200);
    assert_eq!(page.texts("title"), ["Import finished · Buhin"]);
    assert_eq!(page.texts("h1"), ["Import finished"]);
    let path = ["Import and export", "Import finished"];
    assert_eq!(page.texts(".breadcrumbs li"), path);
    assert_eq!(page.attribute(".breadcrumbs a", "href"), "/sharing");
    let counts = "Import finished: 2 parts created, 0 replaced, 0 skipped, 0 in conflict.";
    assert_eq!(page.texts(".alert-success"), [counts]);
    assert_eq!(page.texts("h2"), ["Created"]);
    assert_eq!(page.texts("thead th"), ["Part", "Reason"]);
    assert_eq!(
        cells(&page, "Created"),
        [["Wire", ""], ["10k resistor", ""]]
    );
    let links = [&wire, &resistor].map(|part| format!("/parts/{part}"));
    assert_eq!(hrefs(&page, "th a"), links);
    assert_eq!(page.attribute("main > .actions a", "href"), "/parts");
    assert_eq!(page.texts("main > .actions a"), ["Show parts"]);

    let stored = site.stored(&resistor);
    assert_eq!(stored["offers"][0]["sku"], "C1");
    assert_eq!(stored["attachments"][0]["filename"], "reel.txt");
    // The box for the stock was not ticked.
    assert_eq!(stored["on_hand"], 0);
    assert_eq!(stored["location"], Value::Null);
    assert_eq!(site.movements(), 0);

    // The same form again, also with other boxes ticked.
    let boxes = [("allow_duplicates", "true"), ("stock", "apply")];
    for changes in [&[][..], &boxes] {
        let page = send(&site, IMPORT, changes, &file, 200);
        let counts = "Import finished: 0 parts created, 0 replaced, 2 skipped, 0 in conflict.";
        assert_eq!(page.texts(".alert-success"), [counts]);
        let have = "You already have this part.";
        let rows = [["Wire", have], ["10k resistor", have]];
        assert_eq!(cells(&page, "Skipped"), rows);
        assert_eq!(hrefs(&page, "th a"), links);
        assert_eq!((parts(&site), site.movements()), (2, 0));
    }
    from.assert_consistent();
    site.assert_consistent();
}

#[test]
fn the_stock_of_a_file_is_added_on_request() {
    let (from, resistor, _) = sender();
    let file = package(&from, json!({"all": true, "include_stock": true}));
    let site = Site::new();
    for _ in 0..2 {
        send(&site, IMPORT, &[("stock", "apply")], &file, 200);
        let stored = site.stored(&resistor);
        assert_eq!(stored["on_hand"], 250);
        assert_eq!(stored["location"], "Drawer A3");
        let log = site.output("stock_log", &json!({}));
        assert_eq!(log["total"], 1, "the wire has none");
        assert_eq!(log["items"][0]["reason"], "import");
    }
    site.assert_consistent();
}

#[test]
fn a_stored_part_is_replaced_only_on_request() {
    let (from, resistor, wire) = sender();
    let site = Site::new();
    send(&site, IMPORT, &[], &everything(&from), 200);
    update(&from, &resistor, json!({"description": "Thick film."}));
    update(&from, &wire, json!({"description": "Red."}));
    let file = package(&from, json!({"part_ids": [wire, resistor]}));
    send(&site, IMPORT, &[("on_conflict", "skip")], &file, 200);
    assert_eq!(site.stored(&resistor)["description"], Value::Null);
    let page = send(&site, IMPORT, &[("on_conflict", "replace")], &file, 200);
    let counts = "Import finished: 0 parts created, 2 replaced, 0 skipped, 0 in conflict.";
    assert_eq!(page.texts(".alert-success"), [counts]);
    assert_eq!(
        cells(&page, "Replaced"),
        [["Wire", ""], ["10k resistor", ""]]
    );
    let links = [&wire, &resistor].map(|part| format!("/parts/{part}"));
    assert_eq!(hrefs(&page, "th a"), links);
    assert_eq!(site.stored(&resistor)["description"], "Thick film.");
    site.assert_consistent();
}

#[test]
fn a_conflict_names_the_stored_parts() {
    let from = Site::new();
    let site = Site::new();
    let part = |site: &Site, name: &str, more: Value| {
        let mut input = json!({"name": name, "category": "other"});
        let more = more.as_object().unwrap().clone();
        input.as_object_mut().unwrap().extend(more);
        site.add_part(input)
    };
    let maker = |mpn: &str| json!({"manufacturer": "Acme", "mpn": mpn});
    let shared = part(&from, "Shared", maker("S1"));
    let several = part(&from, "Several", maker("M1"));
    let archived = part(&from, "Archived", json!({}));
    send(&site, IMPORT, &[], &everything(&from), 200);
    archive(&site, &archived);
    let other = part(&site, "Other", maker("M2"));
    let similar = part(&site, HOSTILE, json!({}));
    let metres = json!({"manufacturer": "Acme", "mpn": "U1", "stock_unit": "m"});
    let metres = part(&site, "Metres", metres);

    update(&from, &shared, json!({"mpn": "S2"}));
    let second = part(&from, "Second", maker("S1"));
    update(&from, &several, json!({"mpn": "M2"}));
    let looks_alike = part(&from, HOSTILE, json!({}));
    let pieces = part(&from, "Pieces", maker("U1"));
    // Neither the order of the names nor that of the ids.
    let of_file = [&several, &pieces, &shared, &looks_alike, &archived, &second];
    let file = package(&from, json!({"part_ids": of_file}));
    let before = (parts(&site), site.stored(&several), site.stored(&metres));

    let form = form(&site, IMPORT, &[("on_conflict", "replace")]);
    let page = site.submit_file(&form, "x.buhin", &file);
    let page = page.assert_page_with(200, hostile(IMPORT));
    let counts = "Warning: import finished: 0 parts created, 0 replaced, 0 skipped, 6 in \
                  conflict.";
    assert_eq!(page.texts(".alert-warning"), [counts]);
    assert_eq!(page.texts("h2"), ["Conflicts"]);
    let shares = "Another part of the file matches the same part of yours: “Shared”. Edit that \
                  part or fix the duplicate in the file, then import again.";
    let looks = format!(
        "It looks like “{HOSTILE}”. If all such parts of the file are different components, \
         import it again with “Import parts that may be duplicates”."
    );
    let expected = [
        [
            "Several",
            "It matches different parts of yours: “Several”, “Other”. Correct their \
             manufacturer or MPN, then import again.",
        ],
        [
            "Pieces",
            "“Metres” has another stock unit, which cannot be changed. Keep the existing part, or \
             add a separate part with the other stock unit.",
        ],
        ["Shared", shares],
        [HOSTILE, &looks],
        [
            "Archived",
            "“Archived” is archived. Restore it, then import again.",
        ],
        ["Second", shares],
    ];
    assert_eq!(cells(&page, "Conflicts"), expected);
    let to = |parts: &[&String]| -> Vec<_> {
        let parts = parts.iter();
        parts.map(|part| format!("/parts/{part}")).collect()
    };
    let matched = [
        &several, &other, &metres, &shared, &similar, &archived, &shared,
    ];
    assert_eq!(hrefs(&page, "td a"), to(&matched));
    // Without a link: the part that matches several, and the one that is only similar.
    let names = [&metres, &shared, &archived, &shared];
    assert_eq!(hrefs(&page, "th a"), to(&names));
    let after = (parts(&site), site.stored(&several), site.stored(&metres));
    assert_eq!(after, before);

    // What is only similar comes in on request.
    let duplicates = [("allow_duplicates", "true"), ("on_conflict", "replace")];
    let page = send(&site, IMPORT, &duplicates, &everything(&from), 200);
    assert_eq!(cells(&page, "Created"), [[HOSTILE, ""]]);
    assert_eq!(parts(&site), before.0 + 1);
    site.assert_consistent();
}

#[test]
fn a_part_with_too_many_offers_or_files_is_a_conflict() {
    let from = Site::new();
    let site = Site::new();
    let offers = from.add_part(json!({"name": "Offers"}));
    let files = from.add_part(json!({"name": "Files"}));
    send(&site, IMPORT, &[], &everything(&from), 200);
    // Each store is within the limits of 100 offers and 200 files, but not both together.
    for (site, store) in [(&from, "a"), (&site, "b")] {
        for number in 0..60 {
            site.add_offer(&offers, json!({"sku": format!("{store}{number}")}));
        }
        let buhin = buhin_core::open(site.home()).unwrap();
        let content = TempFile::new(site.home()).unwrap();
        fs::write(content.path(), store).unwrap();
        for number in 0..101 {
            let input = json!({"part_id": files, "path": content.path(),
                "filename": format!("{store}{number}.txt")});
            let meta = CallMeta::default();
            buhin.call("attachment_add", input, &meta).unwrap();
        }
    }
    let state = || [&offers, &files].map(|part| site.stored(part));
    let before = state();
    let file = package(&from, json!({"part_ids": [offers, files]}));
    let page = send(&site, IMPORT, &[("on_conflict", "replace")], &file, 200);
    let counts = "Warning: import finished: 0 parts created, 0 replaced, 0 skipped, 2 in \
                  conflict.";
    assert_eq!(page.texts(".alert-warning"), [counts]);
    let rows = [
        [
            "Offers",
            "“Offers” would have too many offers. Remove some, then import again.",
        ],
        [
            "Files",
            "“Files” would have too many files. Remove some, then import again.",
        ],
    ];
    assert_eq!(cells(&page, "Conflicts"), rows);
    let links = [&offers, &files].map(|part| format!("/parts/{part}"));
    assert_eq!(hrefs(&page, "th a"), links);
    assert_eq!(hrefs(&page, "td a"), links);
    assert_eq!(state(), before);
    site.assert_consistent();
}

#[test]
fn a_warning_of_an_import_is_shown() {
    let from = Site::new();
    from.add_part(json!({"params": {"unheard_of": "x"}}));
    let page = send(&Site::new(), IMPORT, &[], &everything(&from), 200);
    let counts = "Warning: import finished: 1 part created, 0 replaced, 0 skipped, 0 in \
                  conflict.";
    assert_eq!(page.texts(".alert-title"), [counts]);
    let warnings = page.texts(".alert-warning li");
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("not in the dictionary"));
    assert_eq!(page.texts("h2"), ["Created"]);
}

// The check.

#[test]
fn a_check_shows_the_file() {
    let (from, resistor, wire) = sender();
    from.add_offer(&resistor, json!({"sku": "C2"}));
    let created = json!({"part_ids": [resistor], "name": "Lamp", "author": "Example Lab",
        "include_stock": true});
    let file = package(&from, created);
    let site = Site::new();
    let page = send(&site, CHECK, &[("stock", "apply")], &file, 200);
    assert_eq!(page.texts("h1"), ["Contents of the file"]);
    let path = ["Import and export", "Contents of the file"];
    assert_eq!(page.texts(".breadcrumbs li"), path);
    assert_eq!(page.texts(".alert-success"), ["The file is valid."]);
    let says = "Nothing was imported. The table shows what importing with these options would do.";
    assert_eq!(page.texts(".sentence"), [says]);
    assert_eq!(page.texts("dt"), ["Name", "Author", "Created"]);
    let values = page.texts("dd");
    assert_eq!(values[..2], ["Lamp", "Example Lab"]);
    let day = page.attribute("dd time", "datetime")[..10].to_owned();
    assert_eq!(values[2], day);
    assert_eq!(
        page.texts("thead th"),
        [
            "Part",
            "Action",
            "Reason",
            "Category",
            "Package",
            "Manufacturer and MPN",
            "Offers",
            "Files",
            "Stock"
        ]
    );
    let row = [
        "10k resistor",
        "Create",
        "",
        "resistor",
        "0805",
        "Yageo RC0805",
        "2",
        "1",
        "250 pcs",
    ];
    assert_eq!(cells(&page, "Parts in the file"), [row]);
    assert_eq!(page.attribute("main > .actions a", "href"), "/sharing");
    assert_eq!(page.texts("main > .actions a"), ["Import and export"]);
    assert_eq!((parts(&site), site.movements(), blobs(&site)), (0, 0, 0));

    // Without stock and author, and with what to look at before sharing.
    let led = from.add_part(json!({"name": "LED", "category": "led", "notes": "Keep dry."}));
    // Neither the order of the names nor that of the ids.
    let file = package(&from, json!({"part_ids": [wire, led, resistor]}));
    let page = send(&site, CHECK, &[], &file, 200);
    let title = "Warning: check these points.";
    assert_eq!(page.texts(".alert-title"), [title]);
    let warnings = page.texts(".alert-warning li");
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].starts_with("1 of the parts have notes"));
    assert_eq!(page.texts("dt"), ["Name", "Created"]);
    let rows = [
        ["Wire", "Create", "", "other", "", "", "0", "0", ""],
        ["LED", "Create", "", "led", "", "", "0", "0", ""],
        [
            "10k resistor",
            "Create",
            "",
            "resistor",
            "0805",
            "Yageo RC0805",
            "2",
            "1",
            "",
        ],
    ];
    assert_eq!(cells(&page, "Parts in the file"), rows);
    assert_eq!((parts(&site), blobs(&site)), (0, 0));
    from.assert_consistent();
    site.assert_consistent();
}

#[test]
fn a_check_shows_planned_actions_local_parts_and_reasons() {
    let (from, resistor, wire) = sender();
    let site = Site::new();
    let first = package(&from, json!({"part_ids": [resistor]}));
    send(&site, IMPORT, &[], &first, 200);
    let archived = from.add_part(json!({"name": "Old relay", "category": "relay"}));
    let archived_pkg = package(&from, json!({"part_ids": [archived]}));
    send(&site, IMPORT, &[], &archived_pkg, 200);
    archive(&site, &archived);
    let similar = site.add_part(json!({"name": "Wire"}));

    let file = package(&from, json!({"part_ids": [resistor, wire, archived]}));

    // Default options (skip, no allow_duplicates): Skip, Conflict (similar), Skip (archived).
    let skip_page = send(&site, CHECK, &[], &file, 200);
    assert_eq!(hrefs(&skip_page, "tbody th a"), [""; 0]);
    let rows = cells(&skip_page, "Parts in the file");
    assert_eq!(
        rows,
        [
            [
                "10k resistor",
                "Skip",
                "You already have “10k resistor”.",
                "resistor",
                "0805",
                "Yageo RC0805",
                "1",
                "1",
                "",
            ],
            [
                "Wire",
                "Conflict",
                "It looks like “Wire”. If all such parts of the file are different components, \
                 import it again with “Import parts that may be duplicates”.",
                "other",
                "",
                "",
                "0",
                "0",
                "",
            ],
            [
                "Old relay",
                "Skip",
                "You already have “Old relay”.",
                "relay",
                "",
                "",
                "0",
                "0",
                "",
            ],
        ]
    );
    assert_eq!(
        hrefs(&skip_page, "tbody td a"),
        [
            format!("/parts/{resistor}"),
            format!("/parts/{similar}"),
            format!("/parts/{archived}"),
        ]
    );

    // Replace + allow_duplicates: Replace, Create, Conflict (archived).
    let replace_page = send(
        &site,
        CHECK,
        &[("on_conflict", "replace"), ("allow_duplicates", "true")],
        &file,
        200,
    );
    let rows = cells(&replace_page, "Parts in the file");
    assert_eq!(rows[0][1..3], ["Replace", "Replaces “10k resistor”."]);
    assert_eq!(rows[1][1..3], ["Create", ""]);
    assert_eq!(
        rows[2][1..3],
        [
            "Conflict",
            "“Old relay” is archived. Restore it, then import again.",
        ]
    );
    assert_eq!(
        hrefs(&replace_page, "tbody td a"),
        [format!("/parts/{resistor}"), format!("/parts/{archived}")]
    );
    // Nothing was imported.
    assert_eq!(parts(&site), 3);
    from.assert_consistent();
    site.assert_consistent();
}

/// Whatever the form says about an import.
#[test]
fn a_check_changes_nothing() {
    let (from, resistor, _) = sender();
    let site = Site::new();
    let first = package(
        &from,
        json!({"part_ids": [resistor], "include_stock": true}),
    );
    send(&site, IMPORT, &[("stock", "apply")], &first, 200);
    update(&from, &resistor, json!({"description": "Thick film."}));
    from.add_offer(&resistor, json!({"sku": "C2"}));
    attach(&from, &resistor, "new.txt", "");
    from.add_part(json!({"name": "LED", "category": "led", "initial_stock": 5}));
    let file = package(&from, json!({"all": true, "include_stock": true}));

    let state = || {
        let log = site.output("stock_log", &json!({}));
        (site.stored(&resistor), log, parts(&site), blobs(&site))
    };
    let before = state();
    let page = send(&site, CHECK, &CHANGED, &file, 200);
    assert_eq!(page.texts("h1"), ["Contents of the file"]);
    assert_eq!(state(), before);

    // The import of the same form does change all of it.
    let page = send(&site, IMPORT, &CHANGED, &file, 200);
    let counts = "Import finished: 2 parts created, 1 replaced, 0 skipped, 0 in conflict.";
    assert_eq!(page.texts(".alert-success"), [counts]);
    let after = state();
    assert_ne!(after.0["revision"], before.0["revision"]);
    assert_ne!(after.1, before.1);
    assert_eq!((after.2, after.3), (3, 2));
    site.assert_consistent();
}

#[test]
fn a_file_without_parts_says_so() {
    let (from, ..) = sender();
    let mut manifest = Package::open(Cursor::new(everything(&from)))
        .unwrap()
        .manifest;
    manifest.parts.clear();
    let mut file = Cursor::new(Vec::new());
    write_package(&manifest, |_| Ok(&b""[..]), &mut file).unwrap();
    let page = send(&Site::new(), CHECK, &[], file.get_ref(), 200);
    assert_eq!(page.texts("h1"), ["Contents of the file"]);
    assert_eq!(page.texts(".alert-success"), ["The file is valid."]);
    let empty = page.texts(".empty-state p");
    assert_eq!(
        empty,
        ["The file contains no parts.", "Choose another file."]
    );
    assert_eq!(page.texts("table").len(), 0);
}

#[test]
fn the_text_of_a_file_is_never_markup() {
    let from = Site::new();
    let part = from.add_part(json!({
        "name": HOSTILE, "initial_stock": 5, "location": HOSTILE, "manufacturer": HOSTILE,
        "mpn": HOSTILE, "package": HOSTILE, "tags": [HOSTILE], "description": HOSTILE,
        "params": {"unheard_of": HOSTILE}, "notes": HOSTILE, "extra": {HOSTILE: HOSTILE},
        "dimensions": {"notes": HOSTILE},
    }));
    let url = "https://example.com/?a=<b>";
    let offer = json!({"supplier": HOSTILE, "sku": HOSTILE, "url": url, "notes": HOSTILE});
    from.add_offer(&part, offer);
    attach(&from, &part, "a &'<b>.txt", HOSTILE);
    let about = json!({"all": true, "include_stock": true, "name": HOSTILE,
        "description": HOSTILE, "author": HOSTILE});
    let file = package(&from, about);
    let site = Site::new();
    // The second import skips the part.
    for (action, status) in [(CHECK, 200), (IMPORT, 200), (IMPORT, 200)] {
        let form = form(&site, action, &[("stock", "apply")]);
        let page = site.submit_file(&form, HOSTILE.replace('"', "").as_str(), &file);
        let page = page.assert_page_with(status, hostile(action));
        assert_eq!(page.texts("tbody th"), [HOSTILE]);
        // A listing is not shown before the part is.
        assert!(!page.text().contains("https://example.com"));
        if action == CHECK {
            assert_eq!(page.texts("dd")[..2], [HOSTILE, HOSTILE]);
        }
    }
    assert_eq!(site.stored(&part)["notes"], HOSTILE);
    site.assert_consistent();
}

// What can go wrong with the form.

/// Every other value than those of a new form.
const CHANGED: [(&str, &str); 3] = [
    ("on_conflict", "replace"),
    ("allow_duplicates", "true"),
    ("stock", "apply"),
];

/// What did not happen at an address.
fn not_done(action: &str) -> &'static str {
    match action {
        IMPORT => "Error: nothing was imported. Choose the file again.",
        _ => "Error: the file was not checked. Choose the file again.",
    }
}

#[track_caller]
fn assert_kept(page: &Answer) {
    let form = page.form("#import-form");
    assert_eq!(form.action, IMPORT);
    for (name, value) in CHANGED {
        assert_eq!(form.get(name), value, "{name}");
    }
}

#[test]
fn a_file_that_is_no_package_is_an_error_at_its_field() {
    let (from, ..) = sender();
    let file = everything(&from);
    let site = Site::new();
    for action in [IMPORT, CHECK] {
        for content in [&b"x"[..], b"", &file[..file.len() / 2]] {
            let page = send(&site, action, &CHANGED, content, 422);
            assert_eq!(page.invalid(), ["import-file"]);
            assert_eq!(page.texts(".alert-title"), [not_done(action)]);
            assert_eq!(page.texts("title"), ["Error: Import and export · Buhin"]);
            assert_kept(&page);
        }
    }
    assert_eq!((parts(&site), blobs(&site)), (0, 0));
    site.assert_consistent();
}

#[test]
fn a_form_without_a_file_asks_for_one() {
    let site = Site::new();
    for action in [IMPORT, CHECK] {
        let form = form(&site, action, &CHANGED);
        let fields = form.fields.iter();
        let mut parts: Vec<_> = fields
            .map(|(name, value)| (name.as_str(), None, value.as_bytes()))
            .collect();
        // What a browser sends when no file was chosen, and a form without the field.
        parts.push(("file", Some(""), b""));
        for _ in 0..2 {
            let answer = site.send(site.multipart_request(action, &parts));
            let page = answer.assert_page(422, action);
            let error = "Error: choose a file.".to_owned();
            assert_eq!(page.errors(), [("import-file".to_owned(), error)]);
            assert_eq!(page.texts(".alert-title"), [not_done(action)]);
            assert_kept(&page);
            parts.pop();
        }
    }
    site.assert_consistent();
}

#[test]
fn a_file_over_the_limit_is_refused() {
    let site = Site::with(sharing::routes(1024 * 1024));
    let file = vec![0; 1024 * 1024 + 1];
    for action in [IMPORT, CHECK] {
        // `submit_file` checks that no file is left.
        let page = send(&site, action, &CHANGED, &file, 413);
        let error = "Error: the file is larger than 1 MiB. Choose a smaller file.";
        assert_eq!(page.texts("#import-file-error"), [error]);
        assert_kept(&page);
        // The largest that is read: it is only no package.
        let page = send(&site, action, &CHANGED, &file[1..], 422);
        assert_eq!(page.invalid(), ["import-file"]);
    }
    site.assert_consistent();
}

#[test]
fn a_value_that_the_form_does_not_offer_is_an_error() {
    let (from, ..) = sender();
    let file = everything(&from);
    let site = Site::new();
    let wrong = [
        ("on_conflict", "x"),
        ("allow_duplicates", "x"),
        ("stock", "true"),
    ];
    for action in [IMPORT, CHECK] {
        let page = send(&site, action, &wrong, &file, 422);
        let controls = [
            "import-on_conflict",
            "import-allow_duplicates",
            "import-stock",
        ];
        assert_eq!(page.invalid(), controls);
        assert_eq!(page.texts(".alert-title"), [not_done(action)]);
        let links = hrefs(&page, ".alert a");
        assert_eq!(links[0], "#import-on_conflict-skip");
        let form = page.form("#import-form");
        assert_eq!(form.get("on_conflict"), "skip");
        assert_eq!(form.get("stock"), "");
    }
    // The radio group always sends a value.
    let page = send(&site, IMPORT, &[("on_conflict", "")], &file, 422);
    assert_eq!(page.invalid(), ["import-on_conflict"]);
    assert_eq!(parts(&site), 0);
    site.assert_consistent();
}

#[test]
fn an_old_form_comes_back_with_its_values() {
    let (from, ..) = sender();
    let file = everything(&from);
    let site = Site::new();
    for action in [IMPORT, CHECK] {
        let mut old = form(&site, action, &CHANGED);
        let csrf = old.get("csrf").to_owned();
        // The token comes first, as in the form.
        old.fields.retain(|(name, _)| name != "csrf");
        old.fields.insert(0, ("csrf".to_owned(), "old".to_owned()));
        let answer = site.submit_file(&old, "x.buhin", &file);
        let page = answer.assert_page(403, action);
        let says = "Error: this form was open for too long and nothing was saved. Submit it \
                    again. Choose the file again.";
        assert_eq!(page.alert(), says);
        assert_eq!(page.form("#import-form").get("csrf"), csrf);
    }
    assert_eq!((parts(&site), blobs(&site)), (0, 0));
    site.assert_consistent();
}

#[test]
fn a_busy_store_gives_the_form_back() {
    let (from, ..) = sender();
    let file = everything(&from);
    let site = Site::new();
    let form = form(&site, IMPORT, &CHANGED);
    let answer = while_busy(&site, || site.submit_file(&form, "x.buhin", &file));
    let page = answer.assert_page(503, IMPORT);
    let says = "Error: the inventory is busy and nothing was saved. Submit the form again. \
                Choose the file again.";
    assert_eq!(page.alert(), says);
    assert_kept(&page);
    assert_eq!(parts(&site), 0);
    let again = page.form("#import-form");
    let done = site.submit_file(&again, "x.buhin", &file);
    done.assert_page(200, IMPORT);
    assert_eq!(parts(&site), 2);
    site.assert_consistent();
}

#[test]
fn an_address_of_a_form_is_no_page() {
    let site = Site::new();
    for url in [IMPORT, CHECK] {
        let page = site.get(url).assert_page(405, url);
        assert_eq!(page.texts("h1"), ["Page not found"]);
    }
    // The operations take a path, so only these pages reach them.
    for op in ["package_import", "package_inspect", "package_export"] {
        site.call(op, &json!({})).error(404, "unknown_op");
    }
    site.assert_consistent();
}

#[test]
fn racing_imports_create_each_part_once() {
    let (from, resistor, wire) = sender();
    let file = package(&from, json!({"all": true, "include_stock": true}));
    let site = Site::new();
    let form = form(&site, IMPORT, &[("stock", "apply")]);
    let fields = form.fields.iter();
    let mut sent: Vec<_> = fields
        .map(|(name, value)| (name.as_str(), None, value.as_bytes()))
        .collect();
    sent.push(("file", Some("x.buhin"), &file));
    let requests = [(); 3].map(|()| site.multipart_request(IMPORT, &sent));
    let answers = site.runtime.block_on(async {
        let running = requests.map(|one| tokio::spawn(answer(site.router.clone(), one)));
        let mut answers = Vec::new();
        for one in running {
            answers.push(one.await.unwrap());
        }
        answers
    });
    let mut created = 0;
    for answer in answers {
        assert!([200, 503].contains(&answer.status.as_u16()));
        let status = answer.status.as_u16();
        let page = answer.assert_page(status, IMPORT);
        created += cells(&page, "Created").len();
    }
    assert_eq!(created, 2);
    assert_eq!((parts(&site), site.movements()), (2, 1));
    assert_eq!(site.stored(&resistor)["on_hand"], 250);
    assert_eq!(site.stored(&wire)["on_hand"], 0);
    site.assert_consistent();
}

// The export.

#[test]
fn all_parts_are_exported() {
    let (site, resistor, wire) = sender();
    let old = site.add_part(json!({"name": "Old"}));
    archive(&site, &old);
    let answer = site.get("/sharing/export");
    assert_eq!(answer.status, 200);
    assert_eq!(answer.header("content-type"), "application/octet-stream");
    assert_eq!(
        answer.header("content-disposition"),
        "attachment; filename=\"Buhin parts.buhin\"; filename*=UTF-8''Buhin%20parts.buhin"
    );
    let policy = answer.header("content-security-policy");
    assert_eq!(policy, "sandbox; default-src 'none'");
    // As the form sends it.
    let file = downloaded(&site, "/sharing/export?parts=all&project=");
    let rows = contents(&file);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row[8].is_empty()), "{rows:?}");
    let other = Site::new();
    let page = send(&other, CHECK, &[], &file, 200);
    assert_eq!(page.texts("dd")[0], "Buhin parts");
    send(&other, IMPORT, &[], &file, 200);
    for part in [&resistor, &wire] {
        assert_eq!(other.stored(part)["name"], site.stored(part)["name"]);
    }
    let with_stock = downloaded(&site, "/sharing/export?include_stock=true");
    let mut stock: Vec<_> = contents(&with_stock)
        .into_iter()
        .map(|mut row| row.remove(8))
        .collect();
    stock.sort();
    assert_eq!(stock, ["0 m", "250 pcs"]);
    site.assert_consistent();
}

#[test]
fn the_parts_of_a_project_are_exported() {
    let (site, resistor, _) = sender();
    let old = site.add_part(json!({"name": "Old"}));
    let slug = site.add_project("Desk lamp");
    let lines = [&resistor, &old].map(|part| json!({"part_id": part, "quantity": 1}));
    let lines = json!({"project": slug, "lines": lines});
    site.output("bom_set_lines", &lines);
    archive(&site, &old);
    let url = format!("/sharing/export?parts=project&project={slug}");
    let answer = site.get(&url);
    assert!(
        answer
            .header("content-disposition")
            .starts_with("attachment; filename=\"Desk lamp.buhin\";")
    );
    let page = send(&Site::new(), CHECK, &[], &answer.body, 200);
    assert_eq!(page.texts("dd")[0], "Desk lamp");
    for status in ["archived", "active"] {
        let rows = contents(&downloaded(&site, &url));
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0][0].as_str(), rows[0][8].as_str()),
            ("10k resistor", "")
        );
        let rows = contents(&downloaded(&site, &format!("{url}&include_stock=true")));
        assert_eq!(rows[0][8], "250 pcs");
        let patch = json!({"project": slug, "patch": {"status": status}});
        site.output("project_update", &patch);
    }
    site.assert_consistent();
}

#[test]
fn one_part_is_downloaded() {
    let (site, resistor, wire) = sender();
    let url = format!("/parts/{resistor}/package");
    assert_eq!(
        site.page(&format!("/parts/{resistor}"))
            .texts(".page-header a")
            .len(),
        3
    );
    for _ in 0..2 {
        let rows = contents(&downloaded(&site, &url));
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0][0].as_str(), rows[0][8].as_str()),
            ("10k resistor", "")
        );
        // An archived part is still handed out.
        archive(&site, &resistor);
    }
    let long = "a".repeat(200);
    let cut = format!("{}.buhin", "a".repeat(114));
    for (name, filename) in [
        ("Wire", "Wire.buhin"),
        ("a/", "file.buhin"),
        ("../../x", "x.buhin"),
        (HOSTILE, "_b title=_x__&'.buhin"),
        (long.as_str(), cut.as_str()),
    ] {
        update(&site, &wire, json!({"name": name}));
        let url = format!("/parts/{wire}/package");
        let disposition = site.get(&url).header("content-disposition").to_owned();
        let start = format!("attachment; filename=\"{filename}\";");
        assert!(disposition.starts_with(&start), "{disposition}");
        assert_eq!(names(&downloaded(&site, &url)), [name]);
    }
    for id in [UNKNOWN, "x"] {
        let url = format!("/parts/{id}/package");
        let page = site.get(&url).assert_page(404, &url);
        assert_eq!(page.texts("h1"), ["Part not found"]);
    }
    site.assert_consistent();
}

#[test]
fn an_export_that_fails_leaves_no_file() {
    let (site, resistor, _) = sender();
    let hash = site.stored(&resistor)["attachments"][0]["sha256"].take();
    let blob = home::blob(site.home(), hash.as_str().unwrap()).unwrap();
    let content = fs::read(&blob).unwrap();
    fs::remove_file(&blob).unwrap();
    for url in [
        "/sharing/export".to_owned(),
        format!("/parts/{resistor}/package"),
    ] {
        let page = site.get(&url).assert_page(500, &url);
        assert_eq!(page.texts("h1"), ["The page could not be loaded"]);
        let root = site.home().root().to_str().unwrap();
        assert!(!page.text().contains(root));
        assert!(!page.text().contains("tmp"), "{}", page.text());
        assert_eq!(fs::read_dir(home::tmp(site.home())).unwrap().count(), 0);
    }
    fs::write(&blob, content).unwrap();
    site.assert_consistent();
}

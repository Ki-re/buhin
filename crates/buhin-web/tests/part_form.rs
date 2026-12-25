//! The form that adds and edits a part (DESIGN section 4.4).
#![cfg(test)]

mod support;

use serde_json::{Value, json};
use support::busy::while_busy;
use support::check::Page;
use support::forms::{Filled, HOSTILE};
use support::http::{Answer, Site, answer};

const FORM: &str = "#part-form";

fn new_form(site: &Site, changes: &[(&str, &str)]) -> Filled {
    let start = [("name", "10k"), ("category", "resistor")];
    let form = site.page("/parts/new").form(FORM);
    form.with(&start).with(changes)
}

fn edit_form(site: &Site, part: &str, changes: &[(&str, &str)]) -> Filled {
    let url = format!("/parts/{part}/edit");
    site.page(&url).form(FORM).with(changes)
}

/// Follows the redirect after a success and returns the id of the part.
#[track_caller]
fn saved(answer: &Answer) -> String {
    let location = answer.header("location");
    let id = location.strip_prefix("/parts/").unwrap_or_default();
    let id = id.strip_suffix("?notice=saved").unwrap_or_default();
    answer.assert_leads_to(&format!("/parts/{id}?notice=saved"));
    id.to_owned()
}

fn total(site: &Site) -> i64 {
    let found = site.output("part_search", &json!({}));
    found["total"].as_i64().unwrap()
}

fn edit(site: &Site, part: &str, patch: Value) {
    site.output("part_update", &json!({"part_id": part, "patch": patch}));
}

#[test]
fn a_part_keeps_everything_that_was_entered() {
    let site = Site::new();
    let page = site.page("/parts/new");
    assert_eq!(page.texts("h1"), ["Add part"]);
    assert_eq!(page.form(FORM).get("stock_unit"), "pcs");
    assert_eq!(page.texts("input[type=checkbox]").len(), 0);
    assert_eq!(
        page.texts("#part-form label"),
        [
            "Name (required)",
            "Category (required)",
            "Stock unit",
            "Quantity in stock",
            "Location",
            "Manufacturer",
            "MPN",
            "Package",
            "Parameters",
            "Length in mm",
            "Width in mm",
            "Height in mm",
            "Diameter in mm",
            "Pin pitch in mm",
            "Pin count",
            "Row spacing in mm",
            "Weight in g",
            "Mounting holes",
            "Notes on dimensions",
            "Tags",
            "Description",
            "Notes",
            "Extra data"
        ]
    );
    assert_eq!(
        page.texts("#part-form .field-hint"),
        [
            "What you would search for, for example “10k 0805 1% resistor”.",
            "It cannot be changed later.",
            "One per line, for example “resistance: 4k7”.",
            "One per line: x, y and diameter in mm, for example “3.5, 3.5, 3.2”.",
            "One per line, for example “smd”.",
            "One JSON object, for example {\"reel\": 7}."
        ]
    );
    assert_eq!(page.attribute(".form a.button", "href"), "/parts");
    let form = new_form(
        &site,
        &[
            ("stock_unit", "m"),
            ("initial_stock", "12 m"),
            ("location", "Drawer A3"),
            ("manufacturer", "Yageo"),
            ("mpn", "RC0805"),
            ("package", "0805"),
            ("params", "resistance: 4k7\r\n\r\ntolerance: 1%"),
            ("dimensions-length_mm", "2.50"),
            ("dimensions-pin_count", "2"),
            ("dimensions-mounting_holes", "3.5, 3.5, 3.2\r\n1,2,3"),
            ("dimensions-notes", "With\r\nleads"),
            ("tags", "smd\r\nreel"),
            ("description", "Thick film."),
            ("notes", "one\r\ntwo"),
            ("extra", "{\"reel\": 7}"),
        ],
    );
    let part = saved(&site.submit(&form));
    // Pressed twice.
    assert_eq!(saved(&site.submit(&form)), part);
    assert_eq!((total(&site), site.movements()), (1, 1));
    let stored = site.stored(&part);
    assert_eq!(stored["on_hand"], 12);
    assert_eq!(stored["params"]["resistance"]["num"], 4700.0);
    assert_eq!(stored["dimensions"]["length_mm"], 2.5);
    assert_eq!(stored["notes"], "one\ntwo");
    assert_eq!(stored["tags"], json!(["smd", "reel"]));

    let url = format!("/parts/{part}/edit");
    let page = site.page(&url);
    assert_eq!(page.texts("h1"), ["Edit part"]);
    assert_eq!(page.texts(".breadcrumbs li"), ["Parts", "10k", "Edit part"]);
    assert_eq!(
        page.attribute(".form a.button", "href"),
        format!("/parts/{part}")
    );
    let shown = page.form(FORM);
    assert_eq!(shown.action, format!("/parts/{part}"));
    for (name, value) in [
        ("name", "10k"),
        ("category", "resistor"),
        ("location", "Drawer A3"),
        ("manufacturer", "Yageo"),
        ("mpn", "RC0805"),
        ("package", "0805"),
        ("params", "resistance: 4.7 kΩ\r\ntolerance: 1 %"),
        ("dimensions-length_mm", "2.5"),
        ("dimensions-width_mm", ""),
        ("dimensions-pin_count", "2"),
        ("dimensions-mounting_holes", "3.5, 3.5, 3.2\r\n1, 2, 3"),
        ("dimensions-notes", "With\r\nleads"),
        ("tags", "smd\r\nreel"),
        ("description", "Thick film."),
        ("notes", "one\r\ntwo"),
        ("extra", "{\r\n  \"reel\": 7\r\n}"),
        ("expected_revision", "1"),
        // They cannot be changed.
        ("stock_unit", ""),
        ("initial_stock", ""),
    ] {
        assert_eq!(shown.get(name), value, "{name}");
    }
    // Nothing was changed.
    assert_eq!(saved(&site.submit(&shown)), part);
    assert_eq!(site.stored(&part), stored);
    site.assert_consistent();
}

#[test]
fn all_errors_are_shown_at_once() {
    let site = Site::new();
    let form = new_form(
        &site,
        &[
            ("name", " "),
            ("category", ""),
            ("initial_stock", "1,5"),
            (
                "params",
                "resistance\r\nohms: 4k7k\r\nnope!: 3\r\ntolerance: 1%\r\ntolerance: 2%",
            ),
            ("dimensions-width_mm", "2,5"),
            ("dimensions-mounting_holes", "\r\n1, 2"),
            ("extra", "{\"reel\": }"),
            ("notes", "kept"),
        ],
    );
    let page = site.submit(&form).assert_page(422, "/parts");
    assert_eq!(page.texts("title"), ["Error: Add part · Buhin"]);
    assert!(page.alert().contains("the part was not saved."));
    let invalid = page.invalid();
    let expected = [
        "part-name",
        "part-category",
        "part-initial_stock",
        "part-params",
        "part-dimensions-width_mm",
        "part-dimensions-mounting_holes",
        "part-extra",
    ];
    assert_eq!(invalid, expected);
    let text = |id: &str| page.texts(&format!("#part-{id}-error")).concat();
    assert_eq!(text("name"), "Error: enter a name.");
    assert_eq!(text("category"), "Error: choose a category.");
    assert!(text("params").starts_with("Error: line 1: write a key, a colon"));
    assert!(text("dimensions-mounting_holes").starts_with("Error: line 2: "));
    assert!(
        text("extra").contains("line 1, column 10"),
        "{}",
        text("extra")
    );
    // The summary has every line, not only the first.
    let summary = page.texts(".alert li");
    assert_eq!(summary.len(), 10, "{summary:?}");
    for text in [
        "line 2: “4k7k” is not a resistance. Write 4.7k or 4k7.",
        "line 3: “nope!” cannot be a key. Start with a lowercase letter and use at most 64 \
         lowercase letters, digits and underscores.",
        "line 5: “tolerance” is already in an earlier line. Remove one of the two.",
    ] {
        assert!(summary.contains(&format!("Parameters: {text}")), "{text}");
    }
    let again = page.form(FORM);
    for (name, value) in &form.fields {
        assert_eq!(again.get(name), value, "{name}");
    }

    // Found by the operation.
    let long = "x".repeat(10_000);
    for (name, value, line) in [
        ("name", "a\r\nb".to_owned(), ""),
        ("category", "x".to_owned(), ""),
        ("stock_unit", "barrel".to_owned(), ""),
        ("tags", format!("smd\r\n\r\n{long}"), "line 3: "),
        ("initial_stock", "2000000000".to_owned(), ""),
    ] {
        let form = new_form(&site, &[(name, &value)]);
        let page = site.submit(&form).assert_page(422, "/parts");
        assert_eq!(page.invalid(), [format!("part-{name}")]);
        let text = &page.errors()[0].1;
        assert!(text.starts_with(&format!("Error: {line}")), "{text:.200}");
    }
    assert_eq!(total(&site), 0);
    site.assert_consistent();
}

#[test]
fn a_part_that_looks_the_same_needs_a_tick() {
    let site = Site::new();
    let similar = json!({"params": {"resistance": "10k"}, "package": "0805", "initial_stock": 3});
    let first = site.add_part(similar);
    let same = [("params", "resistance: 10k"), ("package", "0805")];
    let form = new_form(&site, &same);
    let page = site.submit(&form).assert_page(409, "/parts");
    assert!(
        page.alert()
            .contains("The inventory has a part that looks like this one.")
    );
    assert_eq!(
        page.attribute(".alert a", "href"),
        format!("/parts/{first}")
    );
    assert!(page.alert().contains("3\u{a0}pcs"));
    assert_eq!(
        page.texts("#part-form .choice label"),
        ["This is a different component. Save it anyway."]
    );
    let again = page.form(FORM);
    assert_eq!(again.get("allow_duplicate"), "");
    assert_eq!(again.get("idempotency_key"), form.get("idempotency_key"));

    let wrong = again.with(&[("allow_duplicate", "yes")]);
    let page = site.submit(&wrong).assert_page(422, "/parts");
    assert_eq!(page.invalid(), ["part-allow_duplicate"]);
    // It stays for the next error.
    let ticked = page
        .form(FORM)
        .with(&[("allow_duplicate", "true"), ("name", "")]);
    let page = site.submit(&ticked).assert_page(422, "/parts");
    let ticked = page.form(FORM);
    assert_eq!(ticked.get("allow_duplicate"), "true");
    let second = saved(&site.submit(&ticked.with(&[("name", "10k")])));
    assert_ne!(second, first);
    site.assert_consistent();
}

#[test]
fn a_manufacturer_and_mpn_belong_to_one_part() {
    let site = Site::new();
    let first = site.add_part(json!({"manufacturer": "Yageo", "mpn": "RC0805"}));
    let other = site.add_part(json!({"name": "other"}));
    let taken = [("manufacturer", "Yageo"), ("mpn", "RC0805")];
    for form in [new_form(&site, &taken), edit_form(&site, &other, &taken)] {
        let page = site.submit(&form).assert_page(409, &form.action);
        assert_eq!(
            page.attribute(".alert a", "href"),
            format!("/parts/{first}")
        );
        assert_eq!(page.form(FORM).get("mpn"), "RC0805");
    }
    assert_eq!(total(&site), 2);
    assert_eq!(site.stored(&other).get("mpn"), None);
    site.assert_consistent();
}

#[test]
fn the_same_form_with_other_values_is_not_saved() {
    let site = Site::new();
    let form = new_form(&site, &[]);
    let part = saved(&site.submit(&form));
    let page = site
        .submit(&form.with(&[("name", "11k")]))
        .assert_page(409, "/parts");
    assert!(
        page.alert()
            .contains("this form was already saved with other values.")
    );
    assert_eq!(page.attribute(".alert a", "href"), "/parts");
    assert_eq!(total(&site), 1);

    let form = edit_form(&site, &part, &[("name", "12k")]);
    saved(&site.submit(&form));
    let other = form.with(&[("name", "13k")]);
    let page = site.submit(&other).assert_page(409, &other.action);
    assert_eq!(page.attribute(".alert a", "href"), format!("/parts/{part}"));
    assert_eq!(site.stored(&part)["name"], "12k");
    site.assert_consistent();
}

#[test]
fn warnings_have_a_page_of_their_own() {
    let site = Site::new();
    let form = new_form(&site, &[("params", "sheen: red")]);
    let mut parts = Vec::new();
    // Loading it again repeats it.
    for _ in 0..2 {
        let page = site.submit(&form).assert_page(200, "/parts");
        assert_eq!(page.texts("h1"), ["Part saved"]);
        assert!(page.alert().starts_with("Warning: check these points."));
        assert!(page.alert().contains("sheen"));
        assert_eq!(
            page.texts(".breadcrumbs li"),
            ["Parts", "Add part", "Part saved"]
        );
        assert_eq!(page.texts("main a.button"), ["Open part"]);
        parts.push(page.attribute("main a.button", "href"));
    }
    assert_eq!(parts[0], parts[1]);
    assert_eq!(total(&site), 1);
    let part = parts[0].strip_prefix("/parts/").unwrap();
    let form = edit_form(&site, part, &[("params", "sheen: red\r\nshape: round")]);
    let page = site.submit(&form).assert_page(200, &form.action);
    assert!(page.alert().contains("shape") && !page.alert().contains("sheen"));
    assert_eq!(
        page.texts(".breadcrumbs li"),
        ["Parts", "10k", "Edit part", "Part saved"]
    );
    // The second time nothing is left to change.
    assert_eq!(saved(&site.submit(&form)), part);
    site.assert_consistent();
}

/// P34.
#[test]
fn a_line_break_of_the_browser_is_no_change() {
    for notes in ["one\ntwo", "one\r\ntwo"] {
        let site = Site::new();
        let part = site.add_part(json!({
            "location": "Drawer A3", "notes": notes, "extra": {"reel": 7, "box": 1},
            "params": {"resistance": "10k", "tolerance": "1%"},
        }));
        let mut expected = site.stored(&part);
        let changes = [
            ("location", ""),
            ("params", "resistance: 10 kΩ"),
            ("extra", "{\"box\": 1}"),
        ];
        let form = edit_form(&site, &part, &changes);
        assert_eq!(form.get("notes"), "one\r\ntwo");
        saved(&site.submit(&form));
        let stored = site.stored(&part);
        let object = expected.as_object_mut().unwrap();
        object.remove("location");
        object["params"]
            .as_object_mut()
            .unwrap()
            .remove("tolerance");
        object["extra"].as_object_mut().unwrap().remove("reel");
        for name in ["revision", "updated_at"] {
            object[name] = stored[name].clone();
        }
        assert_eq!(stored, expected);

        let form = edit_form(&site, &part, &[("location", "Drawer B1")]);
        edit(&site, &part, json!({"location": "Drawer C1"}));
        let page = site.submit(&form).assert_page(409, &form.action);
        assert_eq!(
            page.texts("#part-location-stored"),
            ["Now stored: Drawer C1"]
        );
        assert_eq!(page.texts("#part-notes-stored"), [""; 0]);
        site.assert_consistent();
    }
}

#[test]
fn an_entry_with_a_line_break_is_shown_and_kept() {
    let site = Site::new();
    let part = site.add_part(json!({
        "tags": ["smd", "two\nlines"], "params": {"remark": "a\nb", "tolerance": "1%"},
    }));
    let url = format!("/parts/{part}/edit");
    let page = site.page(&url);
    let says = "Not shown above, because it has a line break. Saving keeps it:";
    assert_eq!(page.texts("#part-form .sentence"), [says, says]);
    let kept = page.texts("#part-form .recorded-text");
    assert_eq!(kept, ["remark: a\nb", "two\nlines"]);
    let form = edit_form(&site, &part, &[("tags", "reel"), ("params", "")]);
    saved(&site.submit(&form));
    let stored = site.stored(&part);
    assert_eq!(stored["tags"], json!(["reel", "two\nlines"]));
    assert_eq!(stored["params"], json!({"remark": {"text": "a\nb"}}));
    site.assert_consistent();
}

#[test]
fn a_part_that_changed_meanwhile_is_compared() {
    let site = Site::new();
    let part = site.add_part(json!({
        "location": "A", "notes": "n", "tags": ["smd"], "dimensions": {"length_mm": 2.5},
        "extra": {"a": 1, "b": 2},
    }));
    let changes = [
        ("location", "B"),
        ("dimensions-length_mm", "2.50"),
        ("extra", "{\"b\":2,\"a\":1}"),
        ("package", "0805"),
    ];
    let form = edit_form(&site, &part, &changes);
    let patch = json!({"location": "C", "package": "0603", "notes": null, "manufacturer": "Yageo"});
    edit(&site, &part, patch);
    let page = site.submit(&form).assert_page(409, &form.action);
    assert!(
        page.alert()
            .contains("this record was changed while the form was open")
    );
    let stored = |id: &str| page.texts(&format!("#part-{id}-stored")).concat();
    assert_eq!(stored("location"), "Now stored: C");
    assert_eq!(stored("package"), "Now stored: 0603");
    assert_eq!(stored("notes"), "Now stored: nothing");
    assert_eq!(stored("manufacturer"), "Now stored: Yageo");
    // Those are only written in another way.
    assert_eq!(page.texts("[id$='-stored']").len(), 4);
    assert_eq!(page.texts(".alert a").len(), 4);
    assert_eq!(page.texts("[aria-invalid]").len(), 0);
    assert_eq!(site.stored(&part)["location"], "C");
    let again = page.form(FORM);
    assert_eq!(again.get("expected_revision"), "2");
    assert_eq!(again.get("location"), "B");
    // An error in between does not lose the revision that the user has seen.
    let bad = again.with(&[("name", "")]);
    edit(&site, &part, json!({"mpn": "X"}));
    let page = site.submit(&bad).assert_page(422, &form.action);
    let again = page.form(FORM).with(&[("name", "10k")]);
    assert_eq!(again.get("expected_revision"), "2");
    let page = site.submit(&again).assert_page(409, &form.action);
    assert_eq!(page.texts("#part-mpn-stored"), ["Now stored: X"]);
    saved(&site.submit(&page.form(FORM)));
    let now = site.stored(&part);
    assert_eq!(
        (&now["location"], &now["package"]),
        (&json!("B"), &json!("0805"))
    );
    assert_eq!((&now["notes"], now.get("mpn")), (&json!("n"), None));
    site.assert_consistent();
}

#[test]
fn a_second_submit_of_an_edit_changes_nothing() {
    let site = Site::new();
    let part = site.add_part(json!({"extra": {"a": 1}}));
    let changes = [
        ("params", "resistance: 4k7"),
        ("dimensions-length_mm", "2.50"),
        ("dimensions-mounting_holes", "3.50,3,3.20"),
        ("extra", "{\"a\":1,\"b\":[1,2]}"),
        ("location", "Drawer A3"),
    ];
    let form = edit_form(&site, &part, &changes);
    saved(&site.submit(&form));
    let stored = site.stored(&part);
    assert_eq!(stored["revision"], 2);
    saved(&site.submit(&form));
    assert_eq!(site.stored(&part), stored);
    site.assert_consistent();
}

#[test]
fn a_form_that_is_not_complete_or_too_old_is_refused() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let form = edit_form(&site, &part, &[("name", "11k"), ("expected_revision", "x")]);
    let page = site.submit(&form).assert_page(422, &form.action);
    assert!(
        page.alert()
            .contains("the form is not complete. Open it again.")
    );
    for form in [
        new_form(&site, &[("name", "11k"), ("csrf", "old")]),
        edit_form(&site, &part, &[("name", "11k"), ("csrf", "old")]),
    ] {
        let page = site.submit(&form).assert_page(403, &form.action);
        assert_eq!(page.form(FORM).get("name"), "11k");
        assert_ne!(page.form(FORM).get("csrf"), "old");
    }
    assert_eq!(site.stored(&part)["name"], "10k");
    assert_eq!(total(&site), 1);
    site.assert_consistent();
}

/// Takes as long as a write waits for another one: 30 seconds.
#[test]
fn a_busy_store_gives_the_form_and_the_question_back() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let archive = format!("/parts/{part}/archive");
    let forms = [
        new_form(&site, &[("name", "11k")]),
        edit_form(&site, &part, &[("name", "11k")]),
        site.get(&archive).form("main form"),
    ];
    let answers = while_busy(&site, || {
        site.runtime.block_on(async {
            let sent = forms.each_ref().map(|form| {
                let request = site.submit_request(form);
                tokio::spawn(answer(site.router.clone(), request))
            });
            let mut answers = Vec::new();
            for one in sent {
                answers.push(one.await.unwrap());
            }
            answers
        })
    });
    for (answer, form) in answers.into_iter().zip(&forms) {
        let page = Page {
            confirmation: form.action == archive,
            ..Page::new(&form.action, "")
        };
        let page = answer.assert_page_with(503, page);
        let says = "the inventory is busy and nothing was saved. Submit the form again.";
        assert!(page.alert().contains(says), "{}", page.alert());
        let again = page.form("main form");
        assert_eq!(again.action, form.action);
        for name in ["name", "idempotency_key"] {
            assert_eq!(again.get(name), form.get(name), "{name}");
        }
    }
    assert_eq!(total(&site), 1);
    assert_eq!(site.stored(&part)["name"], "10k");
    site.assert_consistent();
}

#[test]
fn an_archived_part_has_no_form() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let form = edit_form(&site, &part, &[("name", "11k")]);
    saved(&site.submit(&form));
    let late = edit_form(&site, &part, &[("name", "12k")]);
    site.output("part_archive", &json!({"part_id": part}));
    for form in [&late, &form] {
        let page = Page {
            archived: true,
            ..Page::new(&form.action, "")
        };
        let page = site.submit(form).assert_page_with(409, page);
        assert_eq!(
            page.alert(),
            "Error: this part is archived. Restore it to change it."
        );
    }
    assert_eq!(site.stored(&part)["name"], "11k");
    site.assert_consistent();
}

#[test]
fn recorded_text_is_escaped() {
    let site = Site::new();
    let part = site.add_part(json!({
        "name": HOSTILE, "location": HOSTILE, "manufacturer": HOSTILE, "mpn": HOSTILE,
        "package": HOSTILE, "tags": [HOSTILE, format!("{HOSTILE}\nx")], "description": HOSTILE,
        "params": {"unheard_of": format!("{HOSTILE}\nx")}, "notes": HOSTILE,
        "extra": {HOSTILE: HOSTILE}, "dimensions": {"notes": HOSTILE},
    }));
    let hostile = |url| Page {
        hostile: true,
        ..Page::new(url, "")
    };
    let url = format!("/parts/{part}/edit");
    let page = site.get(&url).assert_page_with(200, hostile(&url));
    let form = page.form(FORM);
    let more = json!({"notes": null, "location": format!("{HOSTILE}2")});
    edit(&site, &part, more);
    let page = site.submit(&form.with(&[("name", "x")]));
    let form = page.form(FORM);
    let page = page.assert_page_with(409, hostile(&form.action));
    assert!(
        page.texts("#part-location-stored")
            .concat()
            .contains(HOSTILE)
    );
    let names = [
        "stock_unit",
        "initial_stock",
        "params",
        "dimensions-length_mm",
        "extra",
    ];
    let bad: Vec<_> = names.into_iter().map(|name| (name, HOSTILE)).collect();
    let page = site.submit(&new_form(&site, &bad));
    page.assert_page_with(422, hostile("/parts"));

    // The breadcrumbs of the result page and the links to other parts have a stored name.
    let warned = edit_form(&site, &part, &[("params", "sheen: red")]);
    let page = site.submit(&warned);
    let page = page.assert_page_with(200, hostile(&warned.action));
    assert_eq!(page.texts(".breadcrumbs li")[1], HOSTILE);
    let twin = json!({"name": HOSTILE, "package": "0805", "params": {"resistance": "10k"}});
    site.add_part(twin);
    for changes in [
        [("package", "0805"), ("params", "resistance: 10k")],
        [("manufacturer", HOSTILE), ("mpn", HOSTILE)],
    ] {
        let page = site.submit(&new_form(&site, &changes));
        let page = page.assert_page_with(409, hostile("/parts"));
        assert_eq!(page.texts(".alert a")[0], HOSTILE);
    }
    site.assert_consistent();
}

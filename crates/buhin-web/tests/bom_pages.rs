//! A project with its bill of materials, the forms of its lines, taking its parts and its
//! downloads.
#![cfg(test)]

mod support;

use serde_json::{Value, json};
use support::busy::while_busy;
use support::http::{Answer, answer};
use support::projects::{Lamp, Sheet, Web, cells, hrefs, texts};

const PROJECT: &str = "/projects/lamp";
const TAKE: &str = "/projects/lamp/take";
const ADD: &str = "/projects/lamp/bom/new";
const LINES: &str = "/projects/lamp/bom";
const GONE: &str = "this choice is no longer available. Choose again.";
const ERRORS: &str = "[role=alert] a";

/// The names of the lines in the order of the table.
fn names(page: &Answer) -> Vec<String> {
    let rows = cells(page, "BOM lines");
    rows.into_iter().map(|row| row[0].clone()).collect()
}

/// The terms and the values of the first description list.
fn described(page: &Answer) -> Vec<(String, String)> {
    let terms = texts(page, "dl dt");
    terms.into_iter().zip(texts(page, "dl dd")).collect()
}

fn value(page: &Answer, term: &str) -> Option<String> {
    let mut items = described(page).into_iter();
    items.find(|(one, _)| one == term).map(|(_, value)| value)
}

// The project.

#[test]
fn a_project_shows_its_costed_bom() {
    let lamp = Lamp::new();
    lamp.take_part(&lamp.wire, 1, "lamp");
    let page = lamp.open(PROJECT, 200);
    assert_eq!(
        texts(&page, "thead th"),
        [
            "Part",
            "Required",
            "On hand",
            "Short",
            "References",
            "Allocated",
            "Offer",
            "Unit price",
            "Line cost",
            "Buy",
            "Buy cost",
            "Actions",
            "Part",
            "Quantity",
        ]
    );
    let rows = cells(&page, "BOM lines");
    assert_eq!(rows.len(), 3);
    let row = |name: &str| rows.iter().find(|row| row[0] == name).unwrap().join("|");
    assert_eq!(
        row("10k resistor"),
        "10k resistor|4 pcs|100 pcs||R1, R2|0 pcs|Example Parts, C1 (pinned)|0.5 USD|2 USD|||Edit 10k resistor"
    );
    assert_eq!(
        row("LED"),
        "LED|3 pcs|0 pcs|3 pcs Short||0 pcs|Example Shop|0.2 EUR|0.6 EUR|3 pcs|0.6 EUR|Edit LED"
    );
    assert_eq!(
        row("Wire"),
        "Wire|5 m|1 m|3 m Short||1 m||No price||3 m||Edit Wire"
    );
    assert_eq!(cells(&page, "Allocated parts"), [["Wire", "1 m"]]);
    let status = "3 lines, 2 short, 1 without a price";
    assert!(page.text().contains(status), "{}", page.text());
    let expected = [
        ("Parts cost", "0.6 EUR, 2 USD"),
        ("To buy", "0.6 EUR, 0 USD"),
    ];
    assert_eq!(
        described(&page),
        expected.map(|(term, sum)| (term.to_owned(), sum.to_owned()))
    );
    assert_eq!(
        hrefs(&page, ".page-header a"),
        [ADD, "/projects/lamp/edit", "/projects/lamp/archive"]
    );

    let page = lamp.open("/projects/lamp?builds=2&currency=EUR", 200);
    let rows = cells(&page, "BOM lines");
    let row = rows.iter().find(|row| row[0] == "10k resistor").unwrap();
    assert_eq!(row[1], "8 pcs");
}

#[test]
fn whole_packs_are_bought() {
    let lamp = Lamp::new();
    for (supplier, pack, price) in [("Small", 10, "1"), ("Large", 20, "4")] {
        let packs = json!({ "supplier": supplier, "pack_qty": pack });
        lamp.offer(&lamp.wire, packs, "USD", price);
    }
    let rows = cells(&lamp.open(PROJECT, 200), "BOM lines");
    let row = rows.iter().find(|row| row[0] == "Wire").unwrap();
    assert_eq!(
        row.join("|"),
        "Wire|5 m|2 m|3 m Short||0 m|Small|0.1 USD|0.5 USD|10 m|1 USD|Edit Wire"
    );
    let page = lamp.open(&lamp.line_page(&lamp.wire), 200);
    assert_eq!(value(&page, "Short").as_deref(), Some("3 m Short"));
    assert_eq!(value(&page, "Buy").as_deref(), Some("10 m"));
    assert_eq!(
        cells(&page, "Alternative offers"),
        [["Large", "", "0.2 USD", "1 USD", "20 m", "4 USD"]]
    );
}

#[test]
fn the_filter_chooses_the_currency_of_the_costs() {
    let lamp = Lamp::new();
    lamp.offer(
        &lamp.led,
        json!({ "supplier": "Example Dollar" }),
        "USD",
        "0.3",
    );
    for (currency, offer, unit, cost, sums) in [
        ("USD", "Example Dollar", "0.3", "0.9", "2.9 USD"),
        ("EUR", "Example Shop", "0.2", "0.6", "0.6 EUR, 2 USD"),
    ] {
        let page = lamp.open(&format!("{PROJECT}?currency={currency}"), 200);
        let rows = cells(&page, "BOM lines");
        let row = rows.iter().find(|row| row[0] == "LED").unwrap();
        let amount = |number: &str| format!("{number} {currency}");
        assert_eq!(
            row[6..11],
            [
                offer.to_owned(),
                amount(unit),
                amount(cost),
                "3 pcs".to_owned(),
                amount(cost),
            ]
        );
        assert_eq!(value(&page, "Parts cost").as_deref(), Some(sums));

        // The page shows what the operation answers for the same currency.
        let input = json!({ "project": "lamp", "currency": currency });
        let bom = lamp.site.output("bom_get", &input)["bom"].clone();
        let lines = bom["lines"].as_array().unwrap();
        let line = lines.iter().find(|line| line["name"] == "LED").unwrap();
        assert_eq!(line["pinned_offer_id"], Value::Null);
        assert_eq!(line["supplier"], offer);
        assert_eq!(line["currency"], currency);
        assert_eq!(line["unit_price"], unit);
        assert_eq!(line["line_cost"], cost);
        assert_eq!(line["buy_cost"], cost);
        for (term, sums) in [("Parts cost", "material_cost"), ("To buy", "buy_cost")] {
            let sums = bom[sums].as_object().unwrap().iter();
            let sums: Vec<_> = sums
                .map(|(code, sum)| format!("{} {code}", sum.as_str().unwrap()))
                .collect();
            assert_eq!(value(&page, term), Some(sums.join(", ")), "{term}");
        }
    }
}

/// The page of a project also answers for addresses that have no filter (DESIGN section 4.13).
#[test]
fn only_the_project_and_its_downloads_have_a_filter() {
    let lamp = Lamp::new();
    let assert_unfiltered = |page: &Answer| {
        assert_eq!(page.attribute("#filter-builds", "value"), "1");
        assert_eq!(page.attribute("#filter-currency", "value"), "");
        assert!(page.texts("#filter-form a").is_empty());
        assert_eq!(names(page), ["10k resistor", "LED", "Wire"]);
    };
    let query = "?builds=x&currency=usd&sort=part&dir=desc";
    let mut take = take_form(&lamp).with(&[("builds", "0")]);
    take.action += query;
    let page = lamp.send(&take, 422);
    assert_unfiltered(&page);
    assert_eq!(texts(&page, ERRORS).len(), 1);
    assert_eq!(Sheet::of(&page, TAKE).get("builds"), "0");

    let edit = format!("{PROJECT}/edit");
    let mut edit = Sheet::of(&lamp.open(&edit, 200), PROJECT);
    edit.action += query;
    let remove = format!("{}/remove", lamp.line_page(&lamp.led));
    lamp.archive("lamp");
    assert_unfiltered(&lamp.send(&edit, 409));
    for page in [
        &format!("{PROJECT}/edit"),
        &format!("{PROJECT}/archive"),
        ADD,
        &remove,
    ] {
        assert_unfiltered(&lamp.open(&format!("{page}{query}"), 409));
    }
    let restore = format!("{PROJECT}/restore");
    let mut restore = Sheet::of(&lamp.open(PROJECT, 200), &restore).with(&[("csrf", "x")]);
    restore.action += query;
    assert_unfiltered(&lamp.send(&restore, 403));
}

#[test]
fn an_empty_bom_says_how_to_start() {
    let web = Web::new();
    web.project("Lamp", json!({}));
    let page = web.open(PROJECT, 200);
    let empty = "#list .empty-state";
    assert_eq!(
        texts(&page, empty).concat(),
        "This project has no parts yet.Add a BOM line."
    );
    assert_eq!(hrefs(&page, "#list a"), [ADD]);
    assert!(page.text().contains("0 lines"));
    assert!(!page.text().contains("Take parts from stock"));
    assert!(!page.text().contains("Allocated parts"));
    web.archive("lamp");
    let page = web.open(PROJECT, 200);
    assert_eq!(
        texts(&page, empty).concat(),
        "This project has no parts yet."
    );
}

#[test]
fn a_warning_of_the_bom_is_part_of_the_list() {
    let lamp = Lamp::new();
    assert_eq!(lamp.remove_offer(&lamp.offer), "retired");
    let page = lamp.open("/projects/lamp?notice=saved", 200);
    let warnings = texts(&page, "#list > p");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].starts_with("Warning: "), "{warnings:?}");
    assert_eq!(texts(&page, ".alert"), ["Saved."]);
    let rows = cells(&page, "BOM lines");
    let row = rows.iter().find(|row| row[0] == "10k resistor").unwrap();
    assert_eq!(row[6], "Example Shop, example.com/item/7");
}

#[test]
fn the_bom_can_be_sorted() {
    let lamp = Lamp::new();
    lamp.take_part(&lamp.wire, 1, "lamp");
    let sorted = |sort: &str, dir: &str| {
        let page = lamp.open(&format!("{PROJECT}?sort={sort}&dir={dir}"), 200);
        names(&page).join(", ")
    };
    // The order of the operation is by name too.
    let as_read = names(&lamp.open(PROJECT, 200)).join(", ");
    assert_eq!(as_read, "10k resistor, LED, Wire");
    for (column, ascending, descending) in [
        ("part", "10k resistor, LED, Wire", "Wire, LED, 10k resistor"),
        (
            "required",
            "LED, 10k resistor, Wire",
            "Wire, 10k resistor, LED",
        ),
        (
            "on_hand",
            "LED, Wire, 10k resistor",
            "10k resistor, Wire, LED",
        ),
        // Both lack 3, and the resistor nothing.
        (
            "short",
            "LED, Wire, 10k resistor",
            "LED, Wire, 10k resistor",
        ),
        (
            "allocated",
            "10k resistor, LED, Wire",
            "Wire, 10k resistor, LED",
        ),
        ("none", &as_read, &as_read),
    ] {
        assert_eq!(sorted(column, "asc"), ascending, "{column}");
        assert_eq!(sorted(column, "desc"), descending, "{column}");
        // An unknown direction is ignored, and the column is not.
        assert_eq!(sorted(column, "up"), ascending, "{column}");
    }

    let page = lamp.open(
        "/projects/lamp?builds=2&currency=USD&sort=short&dir=asc",
        200,
    );
    let links = hrefs(&page, "thead a");
    let link = |rest: &str| format!("{PROJECT}?builds=2&currency=USD&sort={rest}");
    assert_eq!(
        links,
        [
            "part&dir=asc",
            "required&dir=asc",
            "on_hand&dir=asc",
            "short&dir=desc",
            "allocated&dir=asc"
        ]
        .map(link)
    );
    assert_eq!(page.hidden("sort"), "short");
    assert_eq!(page.hidden("dir"), "asc");
    let page_down = lamp.open("/projects/lamp?sort=short&dir=desc", 200);
    assert_eq!(page_down.hidden("sort"), "short");
    assert_eq!(page_down.hidden("dir"), "desc");
    // Only a filter can be cleared, not the order.
    let clear = "#filter-form .actions a";
    assert_eq!(texts(&page, clear), ["Clear filters"]);
    assert_eq!(hrefs(&page, clear), [PROJECT]);
    assert!(page_down.texts(clear).is_empty());
    let downloads = hrefs(&page, "#list .actions a");
    let expected = ["csv", "markdown", "json"]
        .map(|format| format!("{LINES}/export?builds=2&currency=USD&format={format}"));
    assert!(
        expected.iter().all(|href| downloads.contains(href)),
        "{downloads:?}"
    );
    // Capital letters do not come first.
    let input = json!({ "initial_stock": 5 });
    let parts = ["beta", "Gamma", "alpha"].map(|name| lamp.part(name, input.clone()));
    lamp.project("Radio", json!({}));
    lamp.lines(
        "radio",
        json!(parts.map(|part| json!({ "part_id": part, "quantity": 1 }))),
    );
    let page = lamp.open("/projects/radio?sort=part&dir=desc", 200);
    assert_eq!(names(&page), ["Gamma", "beta", "alpha"]);
    let page = lamp.open("/projects/lamp?sort=none&dir=up", 200);
    assert!(page.texts("input[name=sort]").is_empty());
}

#[test]
fn a_wrong_filter_shows_no_bom() {
    let lamp = Lamp::new();
    lamp.take_part(&lamp.wire, 1, "lamp");
    for (query, controls) in [
        ("builds=0", &["Builds"][..]),
        ("builds=x", &["Builds"]),
        ("currency=usd", &["Currency"]),
        ("builds=x&currency=usd", &["Builds", "Currency"]),
    ] {
        let page = lamp.open(&format!("{PROJECT}?{query}"), 422);
        let errors = texts(&page, ERRORS);
        assert_eq!(errors.len(), controls.len(), "{errors:?}");
        for (error, control) in errors.iter().zip(controls) {
            assert!(error.starts_with(&format!("{control}: ")), "{error}");
        }
        assert!(page.text().contains("the BOM is not shown."));
        assert!(names(&page).is_empty());
        assert!(!page.text().contains("Download CSV"));
        assert!(!page.text().contains("hx-"));
        assert_eq!(cells(&page, "Allocated parts").len(), 1);
        Sheet::of(&page, TAKE);
    }
    // The page still sends what is wrong, so that it can be corrected.
    let page = lamp.open("/projects/lamp?builds=x", 422);
    assert_eq!(page.attribute("#filter-builds", "value"), "x");
}

#[test]
fn a_cost_that_is_out_of_range_can_be_left_again() {
    let lamp = Lamp::new();
    let page = lamp.open("/projects/lamp?builds=1000000000", 200);
    let rows = cells(&page, "BOM lines");
    let row = rows.iter().find(|row| row[0] == "10k resistor").unwrap();
    assert_eq!(row[7], "No price");
    let warns = |page: &Answer, start: &str| {
        let warnings = texts(page, "#list > p");
        assert!(
            warnings.iter().any(|text| text.starts_with(start)),
            "{warnings:?}"
        );
    };
    warns(
        &page,
        "Warning: 10k resistor: the cost with the offer of Example Parts (SKU C1) is too large",
    );

    // Also when the cost of one build is, so that the line can be corrected.
    let supplier = json!({ "supplier": "Dear" });
    lamp.offer(&lamp.led, supplier, "USD", "900000000");
    warns(
        &lamp.open(PROJECT, 200),
        "Warning: LED: the cost with the offer of Dear is too large",
    );
    let line = lamp.line_page(&lamp.led);
    for page in [ADD, &line, &format!("{line}/remove")] {
        lamp.open(page, 200);
    }

    // The operation refuses more builds than a BOM can have.
    let page = lamp.open("/projects/lamp?builds=1000000001", 422);
    assert!(names(&page).is_empty());
    let errors = texts(&page, ERRORS);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].starts_with("Builds: "), "{errors:?}");
    assert_eq!(hrefs(&page, ERRORS), ["#filter-builds"]);
    assert_eq!(page.attribute("#filter-builds", "value"), "1000000001");
    lamp.open(PROJECT, 200);
}

#[test]
fn an_archived_project_is_read_only() {
    let lamp = Lamp::new();
    lamp.archive("lamp");
    let page = lamp.open(PROJECT, 200);
    let archived = ["This project is archived. Restore it to change it."];
    assert_eq!(texts(&page, ".alert"), archived);
    assert_eq!(texts(&page, ".page-header .badge"), ["Archived"]);
    assert_eq!(page.texts("form[method=post]").len(), 1);
    Sheet::of(&page, "/projects/lamp/restore");
    let actions: Vec<_> = cells(&page, "BOM lines")
        .iter()
        .map(|row| row[11].clone())
        .collect();
    assert_eq!(actions, ["View 10k resistor", "View LED", "View Wire"]);
    assert!(page.text().contains("Download CSV"));
    page.attribute("#filter-builds", "value");

    lamp.offer(&lamp.led, json!({ "supplier": "Other" }), "USD", "9");
    let page = lamp.open(&lamp.line_page(&lamp.resistor), 200);
    assert_eq!(texts(&page, ".alert-info"), archived);
    assert_eq!(texts(&page, "h1"), ["BOM line"]);
    assert_eq!(
        texts(&page, ".breadcrumbs li"),
        ["Projects", "Desk lamp", "BOM line"]
    );
    assert_eq!(hrefs(&page, ".breadcrumbs a"), ["/projects", PROJECT]);
    assert!(page.texts("main form").is_empty());
    assert!(page.texts("main button").is_empty());
    let shown: Vec<_> = described(&page)
        .into_iter()
        .map(|(term, value)| format!("{term}: {value}"))
        .collect();
    assert_eq!(
        shown,
        [
            "Part: 10k resistor",
            "On hand: 100 pcs",
            "Allocated: 0 pcs",
            "Unit price: 0.5 USD",
            "Line cost: 2 USD",
            "Quantity for one build: 4 pcs",
            "References: R1, R2",
            "Offer: Example Parts, C1",
        ]
    );
    let page = lamp.open(&lamp.line_page(&lamp.wire), 200);
    assert_eq!(value(&page, "Offer").as_deref(), Some("Cheapest"));
    assert_eq!(value(&page, "Notes").as_deref(), Some("red"));
    assert_eq!(lamp.remove_offer(&lamp.offer), "retired");
    let page = lamp.open(&lamp.line_page(&lamp.resistor), 200);
    let retired = "Example Parts, C1 (retired)";
    assert_eq!(value(&page, "Offer").as_deref(), Some(retired));
}

// Adding a line.

#[test]
fn a_line_is_added() {
    let lamp = Lamp::new();
    let traits = json!({
        "manufacturer": "Example", "mpn": "SW-1", "package": "THT", "location": "Drawer A3",
        "initial_stock": 7,
    });
    let switch = lamp.part("Switch", traits);
    let page = lamp.open(&format!("{ADD}?query=switch"), 200);
    assert_eq!(page.attribute("#filter-query", "value"), "switch");
    assert_eq!(hrefs(&page, "#filter-form .actions a"), [ADD]);
    assert_eq!(
        texts(&page, ".breadcrumbs li"),
        ["Projects", "Desk lamp", "Add BOM line"]
    );
    assert_eq!(hrefs(&page, ".breadcrumbs a"), ["/projects", PROJECT]);
    let options = texts(&page, "#line-part_id option, #line-part-id option");
    assert_eq!(
        options,
        [
            "Choose a part",
            "Switch (Example, SW-1, THT, 7 pcs, Drawer A3)"
        ]
    );
    let pin = "To pin an offer, save the line and then edit it.";
    let (sentence, form) = (page.text().find(pin), page.text().find("id=\"line-form\""));
    assert!(sentence.unwrap() < form.unwrap());
    let form = Sheet::of(&page, LINES);
    assert!(form.fields.iter().all(|(name, _)| name != "offer_id"));
    let form = form.with(&[
        ("part_id", &switch),
        ("quantity", "2 pcs"),
        ("refs", "S1"),
        ("notes", "Black\r\nor white"),
    ]);
    lamp.save(&form, PROJECT, "Saved.");
    lamp.save(&form, PROJECT, "Saved.");
    let line = lamp.line("lamp", &switch);
    assert_eq!(line["quantity"], 2);
    assert_eq!(line["refs"], "S1");
    assert_eq!(line["notes"], "Black\nor white");
}

#[test]
fn a_part_with_a_line_is_named_instead_of_offered() {
    let lamp = Lamp::new();
    let switch = lamp.part("Switch", json!({}));
    let page = lamp.open(ADD, 200);
    let sentence = "Already in this BOM: “10k resistor”, “LED”, “Wire”. Open their lines to \
                    change them.";
    let sorted = |page: &Answer| {
        let mut links = hrefs(page, "main p a");
        links.retain(|href| href.starts_with(LINES));
        links.sort();
        links
    };
    let mut expected = [&lamp.resistor, &lamp.led, &lamp.wire].map(|part| lamp.line_page(part));
    expected.sort();
    assert_eq!(sorted(&page), expected);
    let words = |text: &str| {
        let mut words: Vec<_> = text
            .split(' ')
            .map(|word| word.replace([',', '.'], ""))
            .collect();
        words.sort();
        words
    };
    let found = texts(&page, "main p")
        .into_iter()
        .find(|text| text.starts_with("Already"));
    assert_eq!(words(&found.unwrap()), words(sentence));

    // A second window added the line meanwhile, and then the form came back with an error.
    let form = Sheet::of(&page, LINES).with(&[("part_id", &switch), ("quantity", "0")]);
    lamp.lines("lamp", json!([{ "part_id": switch, "quantity": 1 }]));
    let page = lamp.send(&form, 422);
    assert!(sorted(&page).contains(&lamp.line_page(&switch)));
    assert_eq!(Sheet::of(&page, LINES).get("part_id"), "");

    let page = lamp.open(&format!("{ADD}?query=LED"), 200);
    let one = "Already in this BOM: “LED”. Open its line to change it.";
    assert!(texts(&page, "main p").contains(&one.to_owned()));
    let empty = "No other part matches.Search for another part or add a part.";
    assert_eq!(texts(&page, ".empty-state").concat(), empty);
    assert!(page.texts("#line-form").is_empty());
    assert!(hrefs(&page, ".empty-state a").contains(&"/parts/new".to_owned()));
}

#[test]
fn many_matches_say_how_to_find_the_right_one() {
    let web = Web::new();
    web.project("Lamp", json!({}));
    for number in 0..51 {
        web.part(&format!("Part {number}"), json!({}));
    }
    let page = web.open(ADD, 200);
    let options = page.texts("select[name=part_id] option").len();
    assert_eq!(options, 51, "50 parts and the first option");
    let hint = "Only the first 50 of 51 matches are listed. Add a word to the search.";
    assert_eq!(texts(&page, ".field-hint"), [hint]);

    // The submitted part stays an option, although no search finds it among the first.
    let listed = page.text().to_owned();
    let last = web.part("Zener", json!({}));
    let form = Sheet::of(&page, LINES).with(&[("part_id", &last), ("quantity", "x")]);
    assert!(!listed.contains(&last));
    let page = web.send(&form, 422);
    assert_eq!(Sheet::of(&page, LINES).get("part_id"), last);
}

#[test]
fn a_search_that_is_too_long_is_an_error_at_the_search() {
    let lamp = Lamp::new();
    let page = lamp.open(&format!("{ADD}?query={}", "x".repeat(5000)), 422);
    let errors = texts(&page, ERRORS);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].starts_with("Search: this value "), "{errors:?}");
    assert!(page.text().contains("the parts are not shown."));
    assert!(page.texts("#line-form").is_empty());

    // The address of the form has no search, so nothing in it can take the form away.
    lamp.part("Switch", json!({}));
    let mut form = Sheet::of(&lamp.open(ADD, 200), LINES).with(&[("notes", "Kept")]);
    form.action += &format!("?query={}", "x".repeat(5000));
    let page = lamp.send(&form, 422);
    assert_eq!(page.attribute("#filter-query", "value"), "");
    assert_eq!(Sheet::of(&page, LINES).get("notes"), "Kept");
}

#[test]
fn a_wrong_line_is_refused_at_its_controls() {
    let lamp = Lamp::new();
    let switch = lamp.part("Switch", json!({}));
    let form = Sheet::of(&lamp.open(ADD, 200), LINES).with(&[("notes", "Kept"), ("refs", "S1")]);
    let gone = format!("Part: {GONE}");
    let unknown = "00000000-0000-7000-8000-000000000000";
    for (part, quantity, errors) in [
        ("", "1", &["Part: choose a part."][..]),
        ("x", "1", &[&gone]),
        (unknown, "1", &[&gone]),
        (&switch, "", &["Quantity for one build: "]),
        (&switch, "0", &["Quantity for one build: this value "]),
        (&switch, "1,5", &["Quantity for one build: "]),
        (
            "",
            "x",
            &["Part: choose a part.", "Quantity for one build: "],
        ),
    ] {
        let page = lamp.send(
            &form.with(&[("part_id", part), ("quantity", quantity)]),
            422,
        );
        let found = texts(&page, ERRORS);
        assert_eq!(found.len(), errors.len(), "{found:?}");
        for (found, error) in found.iter().zip(errors) {
            assert!(found.starts_with(error), "{found}");
        }
        let again = Sheet::of(&page, LINES);
        assert_eq!(again.get("notes"), "Kept");
        assert_eq!(again.get("quantity"), quantity);
        assert_eq!(again.get("idempotency_key"), form.get("idempotency_key"));
        let is_there = part == switch;
        assert_eq!(again.get("part_id"), if is_there { part } else { "" });
    }
    let long = "x".repeat(20_000);
    for name in ["refs", "notes"] {
        let page = lamp.send(
            &form.with(&[("part_id", &switch), ("quantity", "1"), (name, &long)]),
            422,
        );
        assert_eq!(texts(&page, ERRORS).len(), 1);
    }
    assert_eq!(lamp.line("lamp", &switch), Value::Null);
}

#[test]
fn an_archived_part_cannot_be_added() {
    let lamp = Lamp::new();
    let switch = lamp.part("Switch", json!({}));
    let form = Sheet::of(&lamp.open(ADD, 200), LINES);
    let form = form.with(&[("part_id", &switch), ("quantity", "1")]);
    lamp.archive_part(&switch);
    let page = lamp.send(&form, 409);
    let alert = texts(&page, "[role=alert]").concat();
    assert!(alert.contains("the line was not saved."), "{alert}");
    assert!(alert.contains("archived"), "{alert}");
    assert_eq!(texts(&page, "h1"), ["Add BOM line"]);
    assert_eq!(Sheet::of(&page, LINES).get("part_id"), switch);

    // It is an option of that form only.
    lamp.part("Fuse", json!({}));
    let page = lamp.open(ADD, 200);
    assert_eq!(page.texts("select[name=part_id] option").len(), 2);
    assert!(!page.text().contains(&switch));
}

/// Takes as long as a write waits for another one: 30 seconds.
#[test]
fn a_gone_choice_keeps_the_status_of_the_failure() {
    let lamp = Lamp::new();
    lamp.part("Switch", json!({}));
    let url = lamp.line_page(&lamp.resistor);
    let add = Sheet::of(&lamp.open(ADD, 200), LINES);
    let add = add.with(&[("part_id", "x"), ("quantity", "1")]);
    let edit = Sheet::of(&lamp.open(&url, 200), &url);
    let edit = edit.with(&[("offer_id", &lamp.other_offer), ("quantity", "9")]);
    assert_eq!(lamp.remove_offer(&lamp.other_offer), "removed");
    let old = "Error: this form was open for too long and nothing was saved. Submit it again.";
    let busy = "Error: the inventory is busy and nothing was saved. Submit the form again.";
    let late = [("csrf", "x")];
    for (page, title, label) in [
        (lamp.send(&add.with(&late), 403), old, "Part"),
        (lamp.send(&edit.with(&late), 403), old, "Offer"),
        (
            while_busy(&lamp.site, || lamp.send(&edit, 503)),
            busy,
            "Offer",
        ),
    ] {
        assert_eq!(texts(&page, ".alert-title"), [title]);
        assert_eq!(texts(&page, ERRORS), [format!("{label}: {GONE}")]);
        assert_eq!(texts(&page, ".field-error"), [format!("Error: {GONE}")]);
    }
    assert_eq!(lamp.line("lamp", &lamp.resistor)["quantity"], 4);
}

// Changing a line.

#[test]
fn the_form_of_a_line_names_its_part_first() {
    let lamp = Lamp::new();
    let url = lamp.line_page(&lamp.led);
    let page = lamp.open(&url, 200);
    let shown = [
        ("Part", "LED"),
        ("On hand", "0 pcs"),
        ("Short", "3 pcs Short"),
        ("Allocated", "0 pcs"),
        ("Unit price", "0.2 EUR"),
        ("Line cost", "0.6 EUR"),
        ("Buy", "3 pcs"),
        ("Buy cost", "0.6 EUR"),
    ];
    let shown = shown.map(|(term, value)| (term.to_owned(), value.to_owned()));
    assert_eq!(described(&page), shown);
    let part = format!("/parts/{}", lamp.led);
    assert_eq!(hrefs(&page, "form dl a"), [part]);
    assert_eq!(texts(&page, "h1"), ["Edit BOM line"]);
    let labels = [
        "Quantity for one build (required)",
        "References",
        "Offer",
        "Notes",
    ];
    assert_eq!(texts(&page, "#line-form label"), labels);
    assert_eq!(
        texts(&page, ".breadcrumbs li"),
        ["Projects", "Desk lamp", "Edit BOM line"]
    );
    assert_eq!(hrefs(&page, ".breadcrumbs a"), ["/projects", PROJECT]);
    let actions = "main .actions a";
    assert_eq!(texts(&page, actions), ["Cancel", "Remove line"]);
    let remove = format!("{url}/remove");
    assert_eq!(hrefs(&page, actions), [PROJECT, &remove]);
    let failed = lamp.send(&Sheet::of(&page, &url).with(&[("quantity", "0")]), 422);
    assert_eq!(described(&failed), shown);
    assert_eq!(failed.texts("dl").len(), 1);

    let page = lamp.open(&lamp.line_page(&lamp.wire), 200);
    assert_eq!(value(&page, "Unit price").as_deref(), Some("No price"));
}

#[test]
fn a_line_is_changed() {
    let lamp = Lamp::new();
    let url = lamp.line_page(&lamp.wire);
    let form = Sheet::of(&lamp.open(&url, 200), &url);
    assert_eq!(form.get("notes"), "red");
    let form = form.with(&[("quantity", "7 m"), ("refs", "W1"), ("notes", "")]);
    lamp.save(&form, PROJECT, "Saved.");
    let line = lamp.line("lamp", &lamp.wire);
    assert_eq!(line["quantity"], 7);
    assert_eq!(line["refs"], "W1");
    assert_eq!(line["notes"], Value::Null);
    let form = Sheet::of(&lamp.open(&url, 200), &url);
    for quantity in ["", "0", "1,5", "7 pcs"] {
        let page = lamp.send(&form.with(&[("quantity", quantity)]), 422);
        let errors = texts(&page, ERRORS);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].starts_with("Quantity for one build: "),
            "{errors:?}"
        );
        assert_eq!(Sheet::of(&page, &url).get("quantity"), quantity);
    }
}

#[test]
fn saving_a_line_as_it_is_changes_nothing() {
    let lamp = Lamp::new();
    let text = "One\ntwo  \n\nthree";
    for (part, offer) in [
        (&lamp.resistor, Some(&lamp.offer)),
        (&lamp.led, None),
        (&lamp.wire, None),
    ] {
        lamp.lines(
            "lamp",
            json!([{ "part_id": part, "quantity": 4, "refs": text, "notes": text, "offer_id": offer }]),
        );
    }
    let assert_same = |part: &str| {
        let url = lamp.line_page(part);
        let before = lamp.line("lamp", part);
        let page = lamp.open(&url, 200);
        lamp.save(&Sheet::of(&page, &url), PROJECT, "Saved.");
        assert_eq!(lamp.line("lamp", part), before);
        page
    };
    assert_same(&lamp.wire);
    // Costs use an offer that the line is not pinned to, and saving does not pin it.
    let led = lamp.line("lamp", &lamp.led);
    assert_ne!(led["offer_id"], Value::Null);
    assert_eq!(led["pinned_offer_id"], Value::Null);
    let page = assert_same(&lamp.led);
    assert_eq!(
        Sheet::of(&page, &lamp.line_page(&lamp.led)).get("offer_id"),
        ""
    );
    let page = assert_same(&lamp.resistor);
    assert_eq!(
        texts(&page, "select option"),
        [
            "Cheapest",
            "Example Parts, C1",
            "Example Shop, example.com/item/7"
        ]
    );
    assert_eq!(lamp.remove_offer(&lamp.offer), "retired");
    let page = assert_same(&lamp.resistor);
    assert_eq!(
        texts(&page, "select option"),
        [
            "Cheapest",
            "Example Shop, example.com/item/7",
            "Example Parts, C1 (retired)"
        ]
    );
    let hint = "The pinned offer is retired, so costs use the cheapest one. Saving keeps the pin \
                unless you choose something else.";
    assert_eq!(texts(&page, ".field-hint"), [hint]);
    assert_eq!(
        lamp.line("lamp", &lamp.resistor)["pinned_offer_id"],
        *lamp.offer
    );
}

#[test]
fn an_offer_that_is_gone_has_to_be_chosen_again() {
    let lamp = Lamp::new();
    let url = lamp.line_page(&lamp.resistor);
    let form = Sheet::of(&lamp.open(&url, 200), &url);
    let form = form.with(&[("offer_id", &lamp.other_offer), ("notes", "Kept")]);
    let before = lamp.line("lamp", &lamp.resistor);
    // An archived and restored offer of a line elsewhere is retired, an unused one deleted.
    lamp.project("Radio", json!({}));
    let line = json!([{ "part_id": lamp.resistor, "quantity": 1, "offer_id": lamp.other_offer }]);
    lamp.lines("radio", line);
    assert_eq!(lamp.remove_offer(&lamp.other_offer), "retired");
    let third = lamp.offer(&lamp.resistor, json!({ "supplier": "Third" }), "USD", "9");
    assert_eq!(lamp.remove_offer(&third), "removed");
    for offer in [&*lamp.other_offer, &third, "x"] {
        for (quantity, errors) in [("9", 1), ("x", 2)] {
            let sent = form.with(&[("offer_id", offer), ("quantity", quantity)]);
            let page = lamp.send(&sent, 422);
            let found = texts(&page, ERRORS);
            assert_eq!(found.len(), errors, "{found:?}");
            assert_eq!(found[errors - 1], format!("Offer: {GONE}"));
            let again = Sheet::of(&page, &url);
            assert_eq!(again.get("offer_id"), "");
            assert_eq!(again.get("notes"), "Kept");
            assert_eq!(again.get("quantity"), quantity);
        }
    }
    let after = lamp.line("lamp", &lamp.resistor);
    assert_eq!(after["notes"], before["notes"]);
    assert_eq!(after["quantity"], 4);
    assert_eq!(after["pinned_offer_id"], before["pinned_offer_id"]);
}

#[test]
fn a_line_lists_its_other_offers() {
    let lamp = Lamp::new();
    let page = lamp.open(&lamp.line_page(&lamp.resistor), 200);
    let caption = "Alternative offers";
    assert_eq!(
        texts(&page, "thead th"),
        [
            "Supplier",
            "SKU",
            "Unit price (calculated)",
            "Line cost (calculated)",
            "Buy",
            "Buy cost (calculated)",
        ]
    );
    assert_eq!(
        cells(&page, caption),
        [[
            "Example Shop on example.com",
            "",
            "0.7 USD",
            "2.8 USD",
            "",
            ""
        ]]
    );
    assert_eq!(hrefs(&page, "table a"), ["https://example.com/item/7"]);
    let page = lamp.open(&lamp.line_page(&lamp.led), 200);
    assert!(!page.text().contains(caption));

    lamp.offer(
        &lamp.led,
        json!({ "supplier": "Dear", "sku": "D1" }),
        "EUR",
        "0.9",
    );
    let page = lamp.open(&lamp.line_page(&lamp.led), 200);
    assert_eq!(
        cells(&page, caption),
        [["Dear", "D1", "0.9 EUR", "2.7 EUR", "3 pcs", "2.7 EUR"]]
    );
}

#[test]
fn an_alternative_without_a_price_has_empty_amounts() {
    let lamp = Lamp::new();
    let unpriced = json!({
        "supplier": "Later", "sku": "L1", "url": "https://example.com/later", "prices": [],
    });
    lamp.offer(&lamp.led, unpriced, "USD", "0");
    let page = lamp.open(&lamp.line_page(&lamp.led), 200);
    assert_eq!(
        cells(&page, "Alternative offers"),
        [["Later on example.com", "L1", "", "", "3 pcs", ""]]
    );
    assert_eq!(hrefs(&page, "table a"), ["https://example.com/later"]);
    // A priced line does not repeat its offer.
    assert_eq!(value(&page, "Unit price").as_deref(), Some("0.2 EUR"));
    assert_eq!(value(&page, "Supplier"), None);
}

#[test]
fn a_line_without_a_price_shows_its_supplier() {
    let lamp = Lamp::new();
    // A SKU that stands for none does not tell offers apart, so the listing is shown.
    let unpriced = json!({
        "supplier": "Wires", "sku": "n/a", "url": "https://example.com/wire", "prices": [],
    });
    let offer = lamp.offer(&lamp.wire, unpriced, "USD", "0");
    let wires = "Wires, example.com/wire";
    let row = |page: &Answer| {
        let rows = cells(page, "BOM lines");
        let row = rows.iter().find(|row| row[0] == "Wire").unwrap();
        row.join("|")
    };
    assert_eq!(
        row(&lamp.open(PROJECT, 200)),
        format!("Wire|5 m|2 m|3 m Short||0 m|{wires}|No price||3 m||Edit Wire")
    );
    let url = lamp.line_page(&lamp.wire);
    let page = lamp.open(&url, 200);
    assert_eq!(value(&page, "Supplier").as_deref(), Some(wires));
    assert_eq!(value(&page, "Unit price").as_deref(), Some("No price"));
    assert_eq!(value(&page, "Line cost"), None);
    assert_eq!(value(&page, "Buy cost"), None);
    assert_eq!(texts(&page, "select option"), ["Cheapest", wires]);

    let pin = Sheet::of(&page, &url).with(&[("offer_id", &offer)]);
    let page = lamp.save(&pin, PROJECT, "Saved.");
    let pinned = format!("{wires} (pinned)");
    assert!(row(&page).contains(&format!("|{pinned}|No price|")));
    lamp.archive("lamp");
    let page = lamp.open(&url, 200);
    assert_eq!(value(&page, "Supplier"), Some(pinned));
    assert_eq!(value(&page, "Offer").as_deref(), Some(wires));
}

#[test]
fn a_line_is_removed_once() {
    let lamp = Lamp::new();
    let url = format!("{}/remove", lamp.line_page(&lamp.led));
    let form = Sheet::of(&lamp.open(&url, 200), &url);
    let second = Sheet::of(&lamp.open(&url, 200), &url);
    lamp.save(&form, PROJECT, "Removed.");
    assert_eq!(lamp.line("lamp", &lamp.led), Value::Null);
    lamp.save(&form, PROJECT, "Removed.");
    // Somebody else removed it first.
    lamp.save(&second, PROJECT, "Removed.");
}

// Taking the parts.

fn take_form(lamp: &Lamp) -> Sheet {
    Sheet::of(&lamp.open(PROJECT, 200), TAKE)
}

#[test]
fn the_parts_are_taken_from_stock() {
    let lamp = Lamp::new();
    let button = format!("form[action='{TAKE}'] button");
    let page = lamp.open(PROJECT, 200);
    assert_eq!(texts(&page, &button), ["Take from stock"]);
    lamp.add_stock(&lamp.led, 10);
    lamp.add_stock(&lamp.wire, 10);
    let form = take_form(&lamp).with(&[("builds", "2")]);
    let notice = "The parts were taken from stock.";
    let page = lamp.save(&form, PROJECT, notice);
    lamp.save(&form, PROJECT, notice);
    assert_eq!(
        cells(&page, "Allocated parts").concat().join(" "),
        "10k resistor 8 pcs LED 6 pcs Wire 10 m"
    );
    let left = [&lamp.resistor, &lamp.led, &lamp.wire].map(|part| lamp.on_hand(part));
    assert_eq!(left, [92, 4, 2]);
    // Nothing is left to take.
    let before = lamp.movements();
    lamp.save(&take_form(&lamp).with(&[("builds", "2")]), PROJECT, notice);
    assert_eq!(lamp.movements(), before);
}

#[test]
fn short_stock_is_named_and_nothing_is_taken() {
    let lamp = Lamp::new();
    let before = lamp.movements();
    let form = take_form(&lamp).with(&[("builds", "2")]);
    let page = lamp.send(&form, 409);
    let alert = texts(&page, "[role=alert]").concat();
    assert!(alert.contains("nothing was taken"), "{alert}");
    let items = texts(&page, "[role=alert] li");
    assert_eq!(items.len(), 2, "{items:?}");
    assert!(
        items[0].contains("LED") && items[0].contains("6 pcs"),
        "{items:?}"
    );
    assert!(
        items[1].contains("Wire") && items[1].contains("8 m"),
        "{items:?}"
    );
    let again = Sheet::of(&page, TAKE);
    assert_eq!(again.get("builds"), "2");
    assert_eq!(again.get("idempotency_key"), form.get("idempotency_key"));
    assert_eq!(lamp.movements(), before);
}

#[test]
fn what_is_there_is_taken_now_and_the_rest_later() {
    let lamp = Lamp::new();
    let form = take_form(&lamp).with(&[("partial", "true")]);
    let page = lamp.send(&form, 200);
    assert_eq!(texts(&page, "h1"), ["Not all parts were taken"]);
    let alert = texts(&page, ".alert-title");
    assert_eq!(alert, ["Warning: check these points."]);
    let items = texts(&page, ".alert li");
    assert_eq!(items, ["“LED”: 3 pcs short", "“Wire”: 3 m short"]);
    assert_eq!(hrefs(&page, ".breadcrumbs a"), ["/projects", PROJECT]);
    assert_eq!(hrefs(&page, "main .actions a"), [PROJECT]);
    assert_eq!(texts(&page, "main .actions a"), ["Open project"]);
    assert_eq!(lamp.on_hand(&lamp.wire), 0);

    // Loading the result again sends the form again, which repeats the answer only.
    let movements = lamp.movements();
    assert_eq!(lamp.send(&form, 200).text(), page.text());
    assert_eq!(lamp.movements(), movements);

    lamp.add_stock(&lamp.led, 10);
    lamp.add_stock(&lamp.wire, 10);
    lamp.save(
        &take_form(&lamp),
        PROJECT,
        "The parts were taken from stock.",
    );
    let left = [&lamp.resistor, &lamp.led, &lamp.wire].map(|part| lamp.on_hand(part));
    assert_eq!(left, [96, 7, 7]);
}

#[test]
fn a_bom_with_an_archived_part_is_not_taken() {
    let lamp = Lamp::new();
    let form = take_form(&lamp).with(&[("builds", "2"), ("partial", "true")]);
    lamp.archive_part(&lamp.wire);
    let before = lamp.movements();
    let page = lamp.send(&form, 409);
    let alert = texts(&page, "[role=alert]").concat();
    assert!(alert.contains("nothing was taken"), "{alert}");
    assert!(alert.contains("archived"), "{alert}");
    let again = Sheet::of(&page, TAKE);
    for name in ["builds", "partial", "idempotency_key"] {
        assert_eq!(again.get(name), form.get(name), "{name}");
    }
    assert_eq!(lamp.movements(), before);
}

#[test]
fn a_wrong_number_of_builds_is_refused_at_its_control() {
    let lamp = Lamp::new();
    let form = take_form(&lamp);
    let before = lamp.movements();
    for (builds, partial, errors) in [
        ("0", "", &["Builds: this value "][..]),
        ("", "", &["Builds: "]),
        ("1.5", "", &["Builds: "]),
        (
            "1",
            "yes",
            &["Take what is available when stock is short: this value "],
        ),
        ("x", "yes", &["Builds: ", "Take what is available"]),
    ] {
        let page = lamp.send(&form.with(&[("builds", builds), ("partial", partial)]), 422);
        let found = texts(&page, ERRORS);
        assert_eq!(found.len(), errors.len(), "{found:?}");
        for (found, error) in found.iter().zip(errors) {
            assert!(found.starts_with(error), "{found}");
        }
        assert_eq!(Sheet::of(&page, TAKE).get("builds"), builds);
    }
    // The last line is gone, and the errors still have a control to lead to.
    for part in [&lamp.resistor, &lamp.led, &lamp.wire] {
        let url = format!("{}/remove", lamp.line_page(part));
        lamp.save(&Sheet::of(&lamp.open(&url, 200), &url), PROJECT, "Removed.");
    }
    lamp.send(&form.with(&[("builds", "x")]), 422);
    assert_eq!(lamp.movements(), before);
}

#[test]
fn a_racing_partial_take_has_one_effect_and_one_answer() {
    let lamp = Lamp::new();
    let form = take_form(&lamp).with(&[("partial", "true")]);
    let before = lamp.movements();
    let site = &lamp.site;
    let answers = site.runtime.block_on(async {
        let sent = [&form, &form]
            .map(|form| tokio::spawn(answer(site.router.clone(), form.request(site))));
        let mut answers = Vec::new();
        for one in sent {
            answers.push(one.await.unwrap());
        }
        answers
    });
    for page in &answers {
        assert_eq!(page.status, 200);
        lamp.check(TAKE, page);
        assert_eq!(page.text(), answers[0].text());
    }
    // One for the resistor and one for the wire.
    assert_eq!(lamp.movements(), before + 2);
    let left = [&lamp.resistor, &lamp.led, &lamp.wire].map(|part| lamp.on_hand(part));
    assert_eq!(left, [96, 0, 0]);
}

#[test]
fn parts_are_never_taken_twice() {
    let lamp = Lamp::new();
    lamp.add_stock(&lamp.led, 3);
    lamp.add_stock(&lamp.wire, 3);
    let first = take_form(&lamp);
    let forms = [first.clone(), first, take_form(&lamp), take_form(&lamp)];
    let site = &lamp.site;
    let answers = site.runtime.block_on(async {
        let sent = forms.map(|form| tokio::spawn(answer(site.router.clone(), form.request(site))));
        let mut answers = Vec::new();
        for one in sent {
            answers.push(one.await.unwrap().status);
        }
        answers
    });
    assert_eq!(answers, [303; 4]);
    let left = [&lamp.resistor, &lamp.led, &lamp.wire].map(|part| lamp.on_hand(part));
    assert_eq!(left, [96, 0, 0]);
}

// The downloads.

#[test]
fn a_download_is_the_export_of_the_operation() {
    let lamp = Lamp::new();
    lamp.offer(&lamp.led, json!({ "supplier": "Dollar" }), "USD", "0.3");
    for format in ["csv", "markdown", "json"] {
        // Not the currency of the project, which would be used without the parameter.
        let url = format!("{LINES}/export?builds=2&currency=EUR&format={format}");
        let file = lamp.site.get(&url);
        assert_eq!(file.status, 200);
        let mut input = json!({ "project": "lamp", "builds": 2, "format": format });
        let default = lamp.site.output("bom_export", &input);
        input["currency"] = "EUR".into();
        let export = lamp.site.output("bom_export", &input);
        assert_ne!(export["content"], default["content"], "{format}");
        assert_eq!(file.text(), export["content"], "{format}");
        // No text type, so a browser never opens it as a page.
        assert_eq!(file.header("content-type"), "application/octet-stream");
        let disposition = file.header("content-disposition");
        assert!(disposition.starts_with("attachment"), "{disposition}");
        assert!(
            disposition.contains(export["filename"].as_str().unwrap()),
            "{disposition}"
        );
    }
    lamp.archive("lamp");
    assert_eq!(
        lamp.site.get(&format!("{LINES}/export?format=csv")).status,
        200
    );
}

#[test]
fn a_download_that_is_not_possible_shows_the_project() {
    let lamp = Lamp::new();
    for (query, errors) in [
        ("", 0),
        ("?format=pdf", 0),
        ("?format=csv&builds=0", 1),
        ("?builds=x&currency=usd", 2),
        ("?format=csv&builds=1000000001", 1),
    ] {
        let page = lamp.open(&format!("{LINES}/export{query}"), 422);
        assert_eq!(texts(&page, "h1"), ["Desk lamp"]);
        assert_eq!(
            texts(&page, ERRORS).len(),
            errors,
            "{query}: {}",
            page.text()
        );
        if query.ends_with("1000000001") {
            assert_eq!(hrefs(&page, ERRORS), ["#filter-builds"]);
        }
        let says_format = texts(&page, "[role=alert]")
            .concat()
            .contains("csv, markdown or json");
        assert_eq!(says_format, !query.contains("format=csv"), "{query}");
    }
}

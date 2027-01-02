//! The page of a part, its stock and its files (DESIGN sections 4.3 and 5.4).
#![cfg(test)]

mod support;

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use axum::body::Body;
use axum::http::Method;
use buhin_core::home;
use buhin_core::op::{CallMeta, Idempotency, Op, OpKind, Paths};
use buhin_core::ops::catalog::{CatalogDescribe, CatalogDescribeInput};
use buhin_core::{Env, Tx};
use buhin_web::pages::parts;
use serde_json::{Value, json};

use support::check::Page;
use support::forms::{HOSTILE, UNKNOWN};
use support::http::{Answer, Site, answer};

const GONE: &str = "Error: this choice is no longer available. Choose again.";

/// The page of a part in this state.
fn about(url: &str) -> Page<'_> {
    Page::new(url, "")
}

fn archived(url: &str) -> Page<'_> {
    Page {
        archived: true,
        ..about(url)
    }
}

fn hostile(url: &str) -> Page<'_> {
    Page {
        hostile: true,
        ..about(url)
    }
}

fn confirmation(url: &str) -> Page<'_> {
    Page {
        confirmation: true,
        ..about(url)
    }
}

fn archive(site: &Site, part: &str) {
    site.output("part_archive", &json!({"part_id": part}));
}

fn on_hand(site: &Site, part: &str) -> i64 {
    site.stored(part)["on_hand"].as_i64().unwrap()
}

/// The texts of the options of a select.
fn options(page: &Answer, id: &str) -> Vec<String> {
    page.texts(&format!("#{id} option"))
}

#[test]
fn the_page_shows_everything_that_is_known() {
    let site = Site::new();
    let slug = site.add_project("Desk lamp");
    let part = site.add_part(json!({
        "initial_stock": 255, "location": "Drawer A3", "manufacturer": "Yageo", "mpn": "RC0805",
        "package": "0805", "tags": ["smd", "reel"], "description": "Thick film.",
        "params": {"resistance": "10k"}, "notes": "Keep dry.", "extra": {"reel": 7},
        "dimensions": {
            "length_mm": 2.0, "pin_count": 2, "weight_g": 0.5, "notes": "With leads.",
            "mounting_holes": [{"x_mm": 1.0, "y_mm": 2.5, "diameter_mm": 3.0}],
        },
    }));
    let used = json!({"part_id": part, "quantity": 5, "reason": "use", "project": slug,
        "note": "first board"});
    site.create("stock_remove", used);
    let url = format!("/parts/{part}");
    let page = site.page(&url);
    assert_eq!(page.texts("title"), ["10k · Buhin"]);
    assert_eq!(page.texts("h1"), ["10k"]);
    assert_eq!(
        page.texts("h2"),
        [
            "Stock",
            "Specifications",
            "Dimensions",
            "Notes",
            "Extra data",
            "Change stock",
            "Files",
            "Offers",
            "Stock movements"
        ]
    );
    let main = page.texts("main").concat();
    for text in [
        "250\u{a0}pcs in Drawer A3",
        "5\u{a0}pcs",
        "Yageo",
        "RC0805",
        "smd, reel",
        "Thick film.",
        "10 kΩ",
        "2\u{a0}mm",
        "0.5\u{a0}g",
        "With leads.",
        "Keep dry.",
        "\"reel\": 7",
        "first board",
        "\u{2212}5\u{a0}pcs",
    ] {
        assert!(main.contains(text), "{text}");
    }
    let terms = page.texts("dt").into_iter().zip(page.texts("dd"));
    let terms: Vec<_> = terms.collect();
    let holes = "Mounting holes (x, y, diameter)";
    for (term, value) in [
        (format!("Allocated to {slug}"), "5\u{a0}pcs"),
        ("Category".to_owned(), "resistor"),
        (holes.to_owned(), "1, 2.5, 3\u{a0}mm"),
    ] {
        assert!(terms.contains(&(term, value.to_owned())), "{terms:?}");
    }
    assert_eq!(page.texts("caption"), ["Stock movements, newest first"]);
    assert_eq!(
        page.texts("thead th"),
        [
            "When",
            "Change",
            "Reason",
            "On hand after",
            "Project",
            "By",
            "Note"
        ]
    );
    let newest = site.output("stock_log", &json!({"limit": 1}))["items"][0].take();
    let day = &newest["created_at"].as_str().unwrap()[..10];
    let when = page.texts("tbody tr:first-child th").concat();
    assert!(when.starts_with(day), "{when}");
    assert_eq!(page.texts(".button-primary"), ["Record change"]);
    let actions = [
        ("Edit part", format!("{url}/edit")),
        ("Download .buhin file", format!("{url}/package")),
        ("Archive part", format!("{url}/archive")),
    ];
    assert_eq!(
        page.texts(".page-header a"),
        actions.clone().map(|(text, _)| text)
    );
    for (text, href) in actions {
        let link = format!(".page-header a[href='{href}']");
        assert_eq!(page.texts(&link), [text]);
    }
    for to_form in [
        ".panel a[href='#change-stock-title']",
        "#change-stock-title",
    ] {
        assert_eq!(page.texts(to_form), ["Change stock"]);
    }
    let log = page.attribute(
        "#stock-movements-title ~ a, .panel-header a[href^='/stock']",
        "href",
    );
    assert_eq!(log, format!("/stock?part={part}"));

    // What has no content is left out.
    let bare = site.add_part(json!({"location": "Drawer B1"}));
    let page = site.page(&format!("/parts/{bare}"));
    assert_eq!(
        page.texts("h2"),
        [
            "Stock",
            "Specifications",
            "Change stock",
            "Files",
            "Offers",
            "Stock movements"
        ]
    );
    assert_eq!(
        page.texts(".empty-state"),
        [
            "No files yet.",
            "No offers yet.Add an offer to record a supplier and price.",
            "No stock movements yet."
        ]
    );
    assert_eq!(
        page.attribute(".empty-state a", "href"),
        format!("/parts/{bare}/offers/new")
    );
    assert_eq!(page.texts(".sentence"), ["Out of stock in Drawer B1"]);
    site.assert_consistent();
}

#[test]
fn the_forms_say_what_they_need() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let page = site.page(&format!("/parts/{part}"));
    let labels = [
        "What happened (required)",
        "Quantity (required)",
        "Project",
        "Note",
        "Offer",
        "Unit cost",
        "Currency",
    ];
    assert_eq!(page.texts("#stock-form label"), labels);
    assert_eq!(page.texts("#stock-form summary"), ["Purchase details"]);
    assert_eq!(
        page.texts("#stock-form .field-hint"),
        [
            "For a count, enter the number you counted.",
            "Needed when the part was used in or came back from a project."
        ]
    );
    for (value, text) in [
        ("", "Choose what happened"),
        ("purchase", "Bought"),
        ("return", "Came back from a project"),
        ("use", "Used in a project"),
        ("broken", "Broken"),
        ("lost", "Lost"),
        ("count", "Counted"),
    ] {
        let option = format!("#stock-change option[value='{value}']");
        assert_eq!(page.texts(&option), [text]);
    }
    let first = page.texts("#file-kind option:first-child[value='']");
    assert_eq!(first, ["Other"]);
    let labels = ["Kind", "Notes", "File (required)"];
    assert_eq!(page.texts("#file-form label"), labels);
    let hint = "Any type, at most 256 MiB.";
    assert_eq!(page.texts("#file-form .field-hint"), [hint]);
    site.assert_consistent();
}

#[test]
fn offers_have_a_row_for_each_price() {
    let site = Site::new();
    let part = site.add_part(json!({"stock_unit": "m", "initial_stock": 1}));
    let add = |more: Value| site.add_offer(&part, more);
    let retired = add(json!({"sku": "OLD"}));
    let bought = json!({"part_id": part, "quantity": 1, "reason": "purchase", "offer_id": retired});
    site.create("stock_add", bought);
    let removed = site.output("offer_remove", &json!({"offer_id": retired}));
    assert_eq!(removed["outcome"], "retired");
    let prices =
        json!([{"min_qty": 100, "pack_price": "0.21"}, {"min_qty": 1, "pack_price": "0.5"}]);
    let offer = add(json!({
        "sku": "C1", "url": "https://example.com/1", "pack_qty": 10, "prices": prices,
        "checked_at": "2026-12-24T10:00:00.000Z",
    }));
    add(json!({"sku": "C2"}));
    let url = format!("/parts/{part}");
    let page = site.page(&url);
    let rows = page.texts("tbody tr");
    let cells = |row: &[&str]| {
        rows.iter()
            .any(|one| row.iter().all(|text| one.contains(text)))
    };
    assert!(
        cells(&[
            "1\u{a0}m",
            "0.5\u{a0}USD",
            "0.05\u{a0}USD",
            "C1",
            "2026-12-24"
        ]),
        "{rows:?}"
    );
    assert!(
        cells(&["100\u{a0}m", "0.21\u{a0}USD", "0.021\u{a0}USD", "C1"]),
        "{rows:?}"
    );
    assert_eq!(
        page.texts("caption"),
        [
            "Offers, oldest first, retired offers last",
            "Stock movements, newest first"
        ]
    );
    assert_eq!(
        page.texts("thead th")[..7],
        [
            "Supplier",
            "From quantity",
            "Pack price",
            "Unit price (calculated)",
            "SKU",
            "Checked",
            "Actions"
        ]
    );
    // C1 has two rows. An offer without a price has empty cells.
    let without = page.texts("tbody tr:nth-child(3) td");
    assert_eq!(without[..5], ["", "", "", "C2", ""]);
    let last = page.texts("tr:last-child th");
    assert!(last.iter().any(|text| text.contains("Retired")), "{last:?}");
    assert_eq!(page.attribute("a[rel]", "href"), "https://example.com/1");
    // Two offers of one supplier are told apart.
    let edit = page.texts(&format!("a[href^='/parts/{part}/offers/']"));
    assert!(edit.iter().any(|text| text.contains("Example Parts, C1")));
    assert!(edit.iter().any(|text| text.contains("Example Parts, C2")));
    assert!(
        page.text()
            .contains(&format!("/parts/{part}/offers/{offer}"))
    );
    // Only the offers that can be bought from.
    assert_eq!(
        options(&page, "stock-offer_id"),
        ["None", "Example Parts, C1", "Example Parts, C2"]
    );
    site.assert_consistent();
}

#[test]
fn an_archived_part_can_only_be_restored() {
    let site = Site::new();
    let slug = site.add_project("Desk lamp");
    let part = site.add_part(json!({"stock_unit": "m", "initial_stock": 100}));
    site.add_offer(&part, json!({"sku": "C1"}));
    for quantity in 1..=11 {
        let used = json!({"part_id": part, "quantity": quantity, "reason": "use", "project": slug});
        site.create("stock_remove", used);
    }
    let url = format!("/parts/{part}");
    let open = site.page(&url);
    let file = open.form("#file-form");
    site.submit_file(&file, "a.txt", b"x")
        .assert_leads_to(&format!("{url}?notice=saved"));
    let stock = open.form("#stock-form");
    archive(&site, &part);

    let page = site.get(&url).assert_page_with(200, archived(&url));
    assert_eq!(
        page.alert(),
        "This part is archived. Restore it to change it."
    );
    assert_eq!(page.texts("main button"), ["Restore part"]);
    assert!(page.texts("h1").concat().contains("10k"));
    assert!(page.texts("main").concat().contains("Archived"));
    assert_eq!(page.texts("form").len(), 1);
    let attachment = site.stored(&part)["attachments"][0]["id"].clone();
    let attachment = attachment.as_str().unwrap();
    // Every link: none of them leads to a form.
    assert_eq!(
        page.texts("main div a, main section a")[..6],
        [
            "Download .buhin file",
            &slug,
            "a.txt",
            "View Example Parts, C1",
            "All movements of this part",
            &slug
        ]
    );
    // Each quantity has the unit of the part (P28), and the list has the ten newest.
    assert_eq!(page.texts(".sentence, dd")[..2], ["34\u{a0}m", "66\u{a0}m"]);
    let numbers = page.texts("section:last-child .cell-number");
    let mut left = 100;
    let movements = (1..=11).map(|quantity| {
        left -= quantity;
        [
            format!("\u{2212}{quantity}\u{a0}m"),
            format!("{left}\u{a0}m"),
        ]
    });
    let movements: Vec<_> = movements.skip(1).collect();
    let newest_first: Vec<_> = movements.into_iter().rev().flatten().collect();
    // The first two are the headers.
    assert_eq!(numbers[2..], newest_first);

    // What was open before, and what an address leads to.
    let refused = "Error: this part is archived. Restore it to change it.";
    let filled = stock.with(&[("change", "count"), ("quantity", "5")]);
    let answers = [
        (filled.action.clone(), site.submit(&filled)),
        (file.action.clone(), site.submit_file(&file, "b.txt", b"y")),
    ];
    for (path, answer) in answers {
        let page = answer.assert_page_with(409, archived(&path));
        assert_eq!(page.alert(), refused);
    }
    for end in [
        "/edit".to_owned(),
        "/archive".to_owned(),
        format!("/attachments/{attachment}/remove"),
    ] {
        let path = format!("{url}{end}");
        let page = site.get(&path).assert_page_with(409, archived(&path));
        assert_eq!(page.alert(), refused);
        assert_eq!(page.texts("title"), ["Error: 10k · Buhin"]);
    }
    assert_eq!(on_hand(&site, &part), 34);

    let restore = page.form("main form");
    let restored = format!("{url}?notice=restored");
    site.submit(&restore).assert_leads_to(&restored);
    // Pressed twice, also after it was archived again.
    archive(&site, &part);
    site.submit(&restore).assert_leads_to(&restored);
    assert_eq!(site.stored(&part)["archived"], true);
    site.assert_consistent();
}

#[test]
fn a_notice_is_shown_by_its_code() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    for (code, text) in [
        ("saved", "Saved."),
        ("restored", "Restored."),
        ("removed", "Removed."),
        ("stock-recorded", "Stock change recorded."),
        ("no-such-code", ""),
    ] {
        let page = site.page(&format!("/parts/{part}?notice={code}"));
        assert_eq!(page.alert(), text, "{code}");
    }
    site.assert_consistent();
}

#[test]
fn a_part_that_does_not_exist_is_not_found() {
    let site = Site::new();
    for id in [UNKNOWN, "x"] {
        for end in ["", "/edit", "/archive", &format!("/attachments/{UNKNOWN}")] {
            let path = format!("/parts/{id}{end}");
            let page = site.get(&path).assert_page(404, &path);
            assert_eq!(page.texts("h1"), ["Part not found"]);
        }
    }
    let part = site.add_part(json!({}));
    for end in ["", "/remove"] {
        for id in [UNKNOWN, "x"] {
            let path = format!("/parts/{part}/attachments/{id}{end}");
            let page = site.get(&path).assert_page(404, &path);
            assert_eq!(page.texts("h1"), ["File not found"]);
        }
    }
    let page = site.page(&format!("/parts/{part}"));
    let mut form = page.form("#stock-form");
    form = form.with(&[("change", "count"), ("quantity", "1")]);
    form.action = format!("/parts/{UNKNOWN}/stock");
    let page = site.submit(&form).assert_page(404, &form.action);
    assert_eq!(page.texts("h1"), ["Part not found"]);
    site.assert_consistent();
}

#[test]
fn recorded_text_is_escaped() {
    let site = Site::new();
    let slug = site.add_project(HOSTILE);
    let part = site.add_part(json!({
        "name": HOSTILE, "initial_stock": 5, "location": HOSTILE, "manufacturer": HOSTILE,
        "mpn": HOSTILE, "package": HOSTILE, "tags": [HOSTILE], "description": HOSTILE,
        "params": {"unheard_of": HOSTILE}, "notes": HOSTILE, "extra": {HOSTILE: HOSTILE},
        "dimensions": {"notes": HOSTILE},
    }));
    site.add_offer(
        &part,
        json!({"supplier": HOSTILE, "sku": HOSTILE, "notes": HOSTILE}),
    );
    let used = json!({"part_id": part, "quantity": 1, "reason": "use", "project": slug,
        "note": HOSTILE});
    site.create("stock_remove", used);
    let url = format!("/parts/{part}");
    let page = site.get(&url).assert_page_with(200, hostile(&url));
    let file = page.form("#file-form").with(&[("notes", HOSTILE)]);
    let saved = site.submit_file(&file, "a &'<b>.txt", b"x");
    saved.assert_leads_to(&format!("{url}?notice=saved"));
    let page = site.get(&url).assert_page_with(200, hostile(&url));
    let names = [
        "quantity",
        "project",
        "note",
        "offer_id",
        "unit_cost",
        "currency",
    ];
    let bad = names.map(|name| (name, HOSTILE));
    for change in [HOSTILE, "purchase", "count"] {
        let form = page.form("#stock-form").with(&bad);
        let form = form.with(&[("change", change)]);
        let refused = site.submit(&form);
        refused.assert_page_with(422, hostile(&form.action));
    }
    let name = site.stored(&part)["attachments"][0]["id"].clone();
    let path = format!("{url}/attachments/{}/remove", name.as_str().unwrap());
    for path in [path, format!("{url}/archive")] {
        let page = Page {
            hostile: true,
            ..confirmation(&path)
        };
        site.get(&path).assert_page_with(200, page);
    }
    archive(&site, &part);
    for (path, status) in [(url.clone(), 200), (format!("{url}/edit"), 409)] {
        let page = Page {
            hostile: true,
            ..archived(&path)
        };
        site.get(&path).assert_page_with(status, page);
    }
    site.assert_consistent();
}

/// A part with 100 pieces, a project and an offer, and the form that changes its stock.
struct Stock {
    site: Site,
    part: String,
    slug: String,
    offer: String,
}

impl Stock {
    fn new() -> Self {
        let site = Site::new();
        let slug = site.add_project("Desk lamp");
        let part = site.add_part(json!({"initial_stock": 100}));
        let offer = site.add_offer(&part, json!({"sku": "C1"}));
        Self {
            site,
            part,
            slug,
            offer,
        }
    }

    fn url(&self) -> String {
        format!("/parts/{}", self.part)
    }

    fn change(&self, changes: &[(&str, &str)]) -> Answer {
        let form = self.site.page(&self.url()).form("#stock-form");
        self.site.submit(&form.with(changes))
    }

    #[track_caller]
    fn refused(&self, status: u16, changes: &[(&str, &str)]) -> Answer {
        let movements = self.site.movements();
        let path = format!("{}/stock", self.url());
        let page = self.change(changes).assert_page(status, &path);
        assert_eq!(self.site.movements(), movements);
        let form = page.form("#stock-form");
        for (name, value) in changes {
            let is_select = matches!(*name, "change" | "project" | "offer_id");
            assert!(is_select || form.get(name) == *value, "{name}");
        }
        page
    }
}

#[test]
fn each_option_records_its_change() {
    let stock = Stock::new();
    let (slug, offer) = (stock.slug.as_str(), stock.offer.as_str());
    let recorded = format!("{}?notice=stock-recorded", stock.url());
    for (changes, reason, quantity) in [
        (
            &[
                ("change", "purchase"),
                ("offer_id", offer),
                ("unit_cost", "0.21"),
                ("currency", "USD"),
            ][..],
            "purchase",
            5,
        ),
        (&[("change", "use"), ("project", slug)], "use", -5),
        (&[("change", "return"), ("project", slug)], "return", 5),
        (&[("change", "broken")], "broken", -5),
        (&[("change", "lost")], "lost", -5),
        (&[("change", "count")], "adjust", -90),
    ] {
        let all = [changes, &[("quantity", "5"), ("note", "by hand")]].concat();
        stock.change(&all).assert_leads_to(&recorded);
        let log = stock.site.output("stock_log", &json!({"limit": 1}));
        let entry = &log["items"][0];
        assert_eq!(entry["reason"], reason);
        assert_eq!(entry["quantity"], quantity, "{reason}");
        assert_eq!(entry["note"], "by hand");
        let is_for_project = matches!(reason, "use" | "return");
        assert_eq!(entry.get("project_slug").is_some(), is_for_project);
        let is_purchase = reason == "purchase";
        assert_eq!(entry.get("offer_id").is_some(), is_purchase);
        assert_eq!(entry.get("unit_cost").is_some(), is_purchase);
    }
    assert_eq!(on_hand(&stock.site, &stock.part), 5);

    let same = stock.change(&[("change", "count"), ("quantity", "5 pcs")]);
    same.assert_leads_to(&format!("{}?notice=stock-unchanged", stock.url()));
    stock
        .change(&[("change", "count"), ("quantity", "0")])
        .assert_leads_to(&recorded);
    assert_eq!(on_hand(&stock.site, &stock.part), 0);
    stock.site.assert_consistent();
}

#[test]
fn what_an_option_does_not_use_is_an_error() {
    let stock = Stock::new();
    let unused = [
        ("project", stock.slug.as_str()),
        ("offer_id", stock.offer.as_str()),
        ("unit_cost", "1"),
        ("currency", "USD"),
    ];
    let start = [("quantity", "1")];
    for (change, subject, used) in [
        (
            "purchase",
            "a purchase",
            &["offer_id", "unit_cost", "currency"][..],
        ),
        ("return", "a return", &["project"]),
        ("use", "used stock", &["project"]),
        ("broken", "broken stock", &[]),
        ("lost", "lost stock", &[]),
        ("count", "a count", &[]),
    ] {
        let page = stock.refused(422, &[&unused[..], &start, &[("change", change)]].concat());
        let names = unused.iter().map(|(name, _)| *name);
        let expected: Vec<_> = names
            .filter(|name| !used.contains(name))
            .map(|name| format!("stock-{name}"))
            .collect();
        assert_eq!(page.invalid(), expected, "{change}");
        for (_, text) in page.errors() {
            assert!(
                text.starts_with(&format!("Error: {subject} has no ")),
                "{text}"
            );
        }
        assert_eq!(page.texts("details[open]").len(), 1);
    }
    let texts = stock.refused(
        422,
        &[("change", "count"), ("quantity", "1"), unused[0], unused[2]],
    );
    let texts: Vec<_> = texts.errors().into_iter().map(|(_, text)| text).collect();
    assert_eq!(
        texts,
        [
            "Error: a count has no project. Choose “None” or change what happened.",
            "Error: a count has no unit cost. Empty this field or change what happened."
        ]
    );
    // Nobody can say yet what is not used.
    let page = stock.refused(422, &[&unused[..], &start].concat());
    assert_eq!(page.invalid(), ["stock-change"]);
    let page = stock.refused(422, &[&start[..], &[("change", "adjust")]].concat());
    let option = "Error: this value is not one of the options. Choose one of them.";
    assert_eq!(
        page.errors(),
        [("stock-change".to_owned(), option.to_owned())]
    );
    stock.site.assert_consistent();
}

#[test]
fn a_value_that_cannot_be_read_is_an_error_at_its_field() {
    let stock = Stock::new();
    for (change, quantity, says) in [
        ("lost", "", "enter a quantity of 1 or more."),
        ("lost", "0", "enter a quantity of 1 or more."),
        ("count", "", "enter the number you counted."),
        ("lost", "1,5", "no comma"),
        (
            "lost",
            "many",
            "enter a whole number, for example 100 or 100 pcs.",
        ),
        ("lost", "-1", "enter a whole number"),
        ("lost", "99999999999999999999", "too large"),
        ("lost", "2000000000", "1000000000"),
    ] {
        let page = stock.refused(422, &[("change", change), ("quantity", quantity)]);
        assert_eq!(page.invalid(), ["stock-quantity"], "{quantity}");
        assert!(page.errors()[0].1.contains(says), "{:?}", page.errors());
    }
    let purchase = [("change", "purchase"), ("quantity", "1")];
    for (more, control, says) in [
        (
            &[("unit_cost", "1")][..],
            "currency",
            "enter the currency of the unit cost, for example USD.",
        ),
        (
            &[("currency", "USD")],
            "unit_cost",
            "enter the unit cost, or empty the field “Currency”.",
        ),
        (
            &[("unit_cost", "1,5"), ("currency", "USD")],
            "unit_cost",
            "use a point for decimals, not a comma, for example 2.5.",
        ),
        (
            &[("unit_cost", "1"), ("currency", "dollar")],
            "currency",
            "a currency must be three capital letters such as USD.",
        ),
        (
            &[("offer_id", "x")],
            "offer_id",
            "this choice is no longer available. Choose again.",
        ),
    ] {
        let page = stock.refused(422, &[&purchase[..], more].concat());
        let expected = (format!("stock-{control}"), format!("Error: {says}"));
        assert_eq!(page.errors(), [expected], "{more:?}");
    }
    for change in ["use", "return"] {
        let page = stock.refused(422, &[("change", change), ("quantity", "1")]);
        assert_eq!(page.errors()[0].1, "Error: choose the project.");
    }
    stock.site.assert_consistent();
}

#[test]
fn the_stock_that_is_not_there_is_an_error_at_the_quantity() {
    let stock = Stock::new();
    let slug = stock.slug.as_str();
    let page = stock.refused(409, &[("change", "lost"), ("quantity", "101")]);
    assert_eq!(
        page.texts(".alert-title"),
        ["Error: the stock was not changed."]
    );
    let text = "Error: the stock on hand is 100\u{a0}pcs. Enter a smaller quantity.";
    assert_eq!(
        page.errors(),
        [("stock-quantity".to_owned(), text.to_owned())]
    );
    let back = [("change", "return"), ("quantity", "1"), ("project", slug)];
    let page = stock.refused(409, &back);
    assert_eq!(page.invalid(), ["stock-quantity"]);
    stock.site.assert_consistent();
}

#[test]
fn a_record_that_is_gone_is_an_error_at_its_select() {
    let stock = Stock::new();
    let (slug, offer) = (stock.slug.as_str(), stock.offer.as_str());
    let site = &stock.site;
    let form = |changes: &[(&str, &str)]| {
        let form = site.page(&stock.url()).form("#stock-form");
        form.with(changes)
    };
    let bought = form(&[
        ("change", "purchase"),
        ("quantity", "7"),
        ("offer_id", offer),
    ]);
    let used = form(&[("change", "use"), ("quantity", "7"), ("project", slug)]);
    let archived = site.add_project("Clock");
    let clock = form(&[("change", "use"), ("quantity", "7"), ("project", &archived)]);

    site.output("offer_remove", &json!({"offer_id": offer}));
    let update = |project: &str, patch: Value| {
        site.output(
            "project_update",
            &json!({"project": project, "patch": patch}),
        );
    };
    update(slug, json!({"slug": "renamed"}));
    update(&archived, json!({"status": "archived"}));
    let movements = site.movements();
    for (form, control, status) in [
        (&bought, "offer_id", 422),
        (&used, "project", 422),
        (&clock, "project", 409),
    ] {
        let page = site.submit(form).assert_page(status, &form.action);
        let expected = (format!("stock-{control}"), GONE.to_owned());
        assert_eq!(page.errors(), [expected]);
        assert_eq!(page.form("#stock-form").get("quantity"), "7");
        assert_eq!(page.form("#stock-form").get(control), "");
    }
    // Together with what the page finds itself, and with a form that is too old.
    let bad = form(&[("change", "use"), ("project", slug)]);
    let page = site.submit(&bad).assert_page(422, &bad.action);
    assert_eq!(page.invalid(), ["stock-quantity", "stock-project"]);
    let old = form(&[
        ("change", "use"),
        ("quantity", "1"),
        ("project", slug),
        ("csrf", "x"),
    ]);
    let page = site.submit(&old).assert_page(403, &old.action);
    assert!(page.alert().contains("this form was open for too long"));
    assert_eq!(page.invalid(), ["stock-project"]);
    assert_eq!(site.movements(), movements);
    site.assert_consistent();
}

#[test]
fn projects_with_the_same_name_are_told_apart() {
    let site = Site::new();
    for slug in ["lamp", "lamp-2"] {
        site.create("project_create", json!({"name": "Desk lamp", "slug": slug}));
    }
    let part = site.add_part(json!({}));
    let mut texts = options(&site.page(&format!("/parts/{part}")), "stock-project");
    texts.sort();
    assert_eq!(texts, ["Desk lamp (lamp)", "Desk lamp (lamp-2)", "None"]);
    site.assert_consistent();
}

#[test]
fn a_project_beyond_the_limit_can_stay_chosen() {
    let stock = Stock::new();
    let site = &stock.site;
    // One handle for all of them, because each request opens the store again.
    let buhin = buhin_core::open(site.home()).unwrap();
    let add = |number| {
        let name = format!("Project {number:03}");
        let meta = CallMeta {
            idempotency_key: Some(name.clone()),
            ..CallMeta::default()
        };
        let output = buhin
            .call("project_create", json!({"name": name}), &meta)
            .unwrap();
        output["project"]["slug"].as_str().unwrap().to_owned()
    };
    let slugs: Vec<_> = (0..500).map(add).collect();
    let page = site.page(&stock.url());
    let listed = options(&page, "stock-project");
    assert_eq!(listed.len(), 501);
    let hint = page.texts("#stock-project-hint").concat();
    let expected = "Only the first 500 of 501 projects are listed.";
    assert!(hint.ends_with(expected), "{hint}");
    let is_listed = |slug: &&String| page.text().contains(&format!("value=\"{slug}\""));
    let mut all = slugs.iter().chain([&stock.slug]);
    let last = all.find(|slug| !is_listed(slug)).unwrap();
    let page = stock.refused(422, &[("change", "use"), ("project", last)]);
    assert_eq!(page.invalid(), ["stock-quantity"]);
    assert_eq!(page.form("#stock-form").get("project"), last);
    let used = stock.change(&[("change", "use"), ("project", last), ("quantity", "1")]);
    used.assert_leads_to(&format!("{}?notice=stock-recorded", stock.url()));
    site.assert_consistent();
}

#[test]
fn a_form_that_is_sent_twice_counts_once() {
    let stock = Stock::new();
    let site = &stock.site;
    let form = || site.page(&stock.url()).form("#stock-form");
    let once = form().with(&[("change", "lost"), ("quantity", "1")]);
    let recorded = format!("{}?notice=stock-recorded", stock.url());
    for _ in 0..2 {
        site.submit(&once).assert_leads_to(&recorded);
        assert_eq!(on_hand(site, &stock.part), 99);
    }
    let other = once.with(&[("quantity", "2")]);
    let page = site.submit(&other).assert_page(409, &other.action);
    assert!(
        page.alert()
            .contains("this form was already saved with other values.")
    );
    assert_eq!(page.attribute(".alert a", "href"), stock.url());
    assert_eq!(
        page.form("#stock-form").get("idempotency_key"),
        other.get("idempotency_key")
    );
    assert_eq!(on_hand(site, &stock.part), 99);
    site.assert_consistent();
}

/// A key belongs to one operation (SPEC R33), and three of them are behind this form. An option
/// of another operation is a change of its own (DESIGN 5.2).
#[test]
fn one_key_covers_the_options_of_one_operation() {
    let stock = Stock::new();
    let (site, slug) = (&stock.site, stock.slug.as_str());
    let form = site.page(&stock.url()).form("#stock-form");
    let form = form.with(&[("quantity", "5"), ("project", "")]);
    let recorded = format!("{}?notice=stock-recorded", stock.url());
    let movements = site.movements();
    let form = form.with(&[("change", "purchase")]);
    site.submit(&form).assert_leads_to(&recorded);
    let form = form.with(&[("change", "return"), ("project", slug)]);
    let page = site.submit(&form).assert_page(409, &form.action);
    assert!(
        page.alert()
            .contains("this form was already saved with other values.")
    );
    assert_eq!(site.movements(), movements + 1);

    let form = form.with(&[("change", "lost"), ("project", "")]);
    site.submit(&form).assert_leads_to(&recorded);
    let form = form.with(&[("change", "broken")]);
    site.submit(&form).assert_page(409, &form.action);
    let form = form.with(&[("change", "count"), ("quantity", "50")]);
    site.submit(&form).assert_leads_to(&recorded);
    let form = form.with(&[("quantity", "51")]);
    site.submit(&form).assert_page(409, &form.action);
    assert_eq!(site.movements(), movements + 3);
    assert_eq!(on_hand(site, &stock.part), 50);
    site.assert_consistent();
}

/// Sends forms at the same time and returns the status of each answer.
fn race(site: &Site, forms: &[&support::forms::Filled]) -> Vec<u16> {
    let requests: Vec<_> = forms.iter().map(|form| site.submit_request(form)).collect();
    let mut statuses: Vec<_> = site.runtime.block_on(async {
        let sent = requests
            .into_iter()
            .map(|request| tokio::spawn(answer(site.router.clone(), request)));
        let mut statuses = Vec::new();
        for answer in sent.collect::<Vec<_>>() {
            statuses.push(answer.await.unwrap().status.as_u16());
        }
        statuses
    });
    statuses.sort_unstable();
    statuses
}

#[test]
fn racing_forms_never_break_the_ledger() {
    let stock = Stock::new();
    let site = &stock.site;
    let form = |quantity| {
        let form = site.page(&stock.url()).form("#stock-form");
        form.with(&[("change", "lost"), ("quantity", quantity)])
    };
    // Each wants more than half of what is there.
    let (one, two) = (form("60"), form("60"));
    assert_eq!(race(site, &[&one, &two]), [303, 409]);
    assert_eq!(on_hand(site, &stock.part), 40);
    let same = form("10");
    assert_eq!(race(site, &[&same, &same, &same]), [303, 303, 303]);
    assert_eq!(on_hand(site, &stock.part), 30);
    site.assert_consistent();
}

/// An operation that keeps the store locked until the test lets it go.
struct Hold;

thread_local! {
    static HELD: std::cell::RefCell<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>> =
        const { std::cell::RefCell::new(None) };
}

impl Op<Env> for Hold {
    const NAME: &'static str = "test_hold";
    const DESCRIPTION: &'static str = "";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = CatalogDescribeInput;
    type Output = <CatalogDescribe as Op<Env>>::Output;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> buhin_core::Result<Self::Output> {
        HELD.with_borrow(|held| {
            let (started, done) = held.as_ref().unwrap();
            started.send(()).unwrap();
            // Longer than any test waits.
            let _ = done.recv_timeout(Duration::from_secs(60));
        });
        CatalogDescribe::run(tx, input, ())
    }
}

#[test]
fn a_busy_store_gives_the_form_back() {
    let stock = Stock::new();
    let site = &stock.site;
    let form = site.page(&stock.url()).form("#stock-form");
    let form = form.with(&[("change", "use"), ("quantity", "7"), ("project", "gone")]);
    let buhin = buhin_core::open(site.home()).unwrap();
    let (started, is_started) = mpsc::channel();
    let (done, is_done) = mpsc::channel();
    let holder = thread::spawn(move || {
        HELD.set(Some((started, is_done)));
        buhin
            .run::<Hold>(CatalogDescribeInput {}, &CallMeta::default())
            .map(drop)
    });
    is_started.recv().unwrap();
    let answer = site.submit(&form);
    done.send(()).unwrap();
    holder.join().unwrap().unwrap();
    let page = answer.assert_page(503, &form.action);
    assert!(
        page.alert()
            .contains("the inventory is busy and nothing was saved.")
    );
    assert_eq!(page.invalid(), ["stock-project"]);
    assert_eq!(page.form("#stock-form").get("quantity"), "7");
    assert_eq!(on_hand(site, &stock.part), 100);
    site.assert_consistent();
}

#[test]
fn an_old_form_comes_back_with_its_values() {
    let stock = Stock::new();
    let site = &stock.site;
    let page = site.page(&stock.url());
    let changes = [("change", "lost"), ("quantity", "7"), ("csrf", "old")];
    let form = page.form("#stock-form").with(&changes);
    let again = site.submit(&form).assert_page(403, &form.action);
    assert!(again.alert().contains("Submit it again."));
    let form = again.form("#stock-form");
    assert_eq!((form.get("change"), form.get("quantity")), ("lost", "7"));
    assert_eq!(on_hand(site, &stock.part), 100);
    site.submit(&form)
        .assert_leads_to(&format!("{}?notice=stock-recorded", stock.url()));

    let form = page
        .form("#file-form")
        .with(&[("notes", "kept"), ("csrf", "old")]);
    let again = site
        .submit_file(&form, "a.txt", b"x")
        .assert_page(403, &form.action);
    assert!(again.alert().contains("Choose the file again."));
    assert_eq!(again.form("#file-form").get("notes"), "kept");

    let archive = format!("{}/archive", stock.url());
    let page = site.get(&archive);
    let page = page.assert_page_with(200, confirmation(&archive));
    let form = page.form("main form").with(&[("csrf", "old")]);
    let again = site.submit(&form);
    let again = again.assert_page_with(403, confirmation(&archive));
    assert_eq!(again.texts(".breadcrumbs li")[2], "Archive part");
    assert_eq!(site.stored(&stock.part)["archived"], false);
    let archived = format!("{}?notice=archived", stock.url());
    let key = form.get("idempotency_key");
    let form = again.form("main form");
    assert_eq!(form.get("idempotency_key"), key);
    site.submit(&form).assert_leads_to(&archived);

    let page = site.get(&stock.url());
    let page = page.assert_page_with(200, crate::archived(&stock.url()));
    let form = page.form("main form").with(&[("csrf", "old")]);
    let again = site.submit(&form);
    let again = again.assert_page_with(403, crate::archived(&form.action));
    assert_eq!(site.stored(&stock.part)["archived"], true);
    let restored = format!("{}?notice=restored", stock.url());
    let key = form.get("idempotency_key");
    let form = again.form("main form");
    assert_eq!(form.get("idempotency_key"), key);
    site.submit(&form).assert_leads_to(&restored);
    assert_eq!(site.stored(&stock.part)["attachments"], Value::Null);
    site.assert_consistent();
}

#[test]
fn an_address_of_a_write_changes_nothing_when_it_is_only_opened() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let url = format!("/parts/{part}");
    let file = site.page(&url).form("#file-form");
    site.submit_file(&file, "a.txt", b"x")
        .assert_leads_to(&format!("{url}?notice=saved"));
    let before = site.stored(&part);
    for end in ["/stock", "/restore", "/attachments"] {
        let path = format!("{url}{end}");
        site.get(&path).assert_page(405, &path);
    }
    let id = before["attachments"][0]["id"].as_str().unwrap();
    for (end, header, sentence, button) in [
        (
            "/archive".to_owned(),
            "Archive “10k”?",
            "It disappears from searches and cannot be changed until you restore it. Its stock \
             and history are kept.",
            "Archive part",
        ),
        (
            format!("/attachments/{id}/remove"),
            "Remove “a.txt”?",
            "The file is no longer attached to this part. To undo this you need the original file.",
            "Remove file",
        ),
    ] {
        let path = format!("{url}{end}");
        let page = site.get(&path).assert_page_with(200, confirmation(&path));
        assert_eq!(page.texts("h1"), [header]);
        assert_eq!(page.texts(".breadcrumbs li"), ["Parts", "10k", button]);
        assert_eq!(page.texts(".sentence"), [sentence]);
        assert_eq!(page.texts("main button"), [button]);
        assert_eq!(page.form("form[method=post]").action, path);
        assert_eq!(page.attribute(".actions a.button", "href"), url);
        assert_eq!(page.texts(".actions a.button"), ["Cancel"]);
        assert!(
            !site
                .page(&url)
                .text()
                .contains(&format!("action=\"{path}\""))
        );
    }
    assert_eq!(site.stored(&part), before);
    site.assert_consistent();
}

#[test]
fn a_part_is_archived_once() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let url = format!("/parts/{part}");
    let path = format!("{url}/archive");
    let page = site.get(&path).assert_page_with(200, confirmation(&path));
    let form = page.form("main form");
    let archived = format!("{url}?notice=archived");
    site.submit(&form).assert_leads_to(&archived);
    let page = site.get(&archived);
    let page = page.assert_page_with(200, crate::archived(&archived));
    assert_eq!(page.alert(), "Archived.");
    let revision = site.stored(&part)["revision"].clone();
    site.submit(&form).assert_leads_to(&archived);
    assert_eq!(site.stored(&part)["revision"], revision);
    let page = site.get(&url).assert_page_with(200, crate::archived(&url));
    assert_eq!(
        page.texts(".empty-state")[..2],
        ["No files yet.", "No offers yet."]
    );
    assert_eq!(site.stored(&part)["archived"], true);
    site.assert_consistent();
}

#[test]
fn a_file_is_added_handed_out_and_removed() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let url = format!("/parts/{part}");
    let form = site.page(&url).form("#file-form");
    let (saved, other) = (format!("{url}?notice=saved"), form.action.clone());
    let picture = form.with(&[("kind", "image"), ("notes", "The label.")]);
    // The same file again changes nothing.
    for _ in 0..2 {
        site.submit_file(&picture, "../reel.png", b"png")
            .assert_leads_to(&saved);
    }
    let files = site.stored(&part)["attachments"].take();
    assert_eq!(files.as_array().unwrap().len(), 1);
    let file = &files[0];
    assert_eq!(file["filename"], "reel.png");
    assert_eq!(
        (&file["kind"], &file["notes"]),
        (&json!("image"), &json!("The label."))
    );
    let again = site
        .submit_file(&picture, "reel.png", b"other")
        .assert_page(409, &other);
    let text = "Error: this part already has another file with this name. Rename your file, or \
                remove the other one first.";
    assert_eq!(again.errors(), [("file-file".to_owned(), text.to_owned())]);
    assert_eq!(again.form("#file-form").get("kind"), "image");

    let page = site.page(&url);
    let href = format!("{url}/attachments/{}", file["id"].as_str().unwrap());
    assert_eq!(page.attribute(".attachment-list a", "href"), href);
    assert_eq!(page.attribute(".attachment-preview", "src"), href);
    let sent = site.get(&href);
    assert_eq!((sent.status.as_u16(), sent.text()), (200, "png"));
    assert_eq!(sent.header("content-type"), "image/png");
    assert!(
        sent.header("content-disposition")
            .starts_with("attachment; filename=\"reel.png\"")
    );
    assert!(
        sent.header("content-security-policy")
            .starts_with("sandbox")
    );
    assert_eq!(
        std::fs::read_dir(home::tmp(site.home())).unwrap().count(),
        0
    );

    // Not through the address of another part.
    let stranger = site.add_part(json!({"name": "other"}));
    let wrong = href.replace(&part, &stranger);
    site.get(&wrong).assert_page(404, &wrong);
    let remove = format!("{href}/remove");
    let page = site.get(&remove);
    let page = page.assert_page_with(200, confirmation(&remove));
    let mut form = page.form("main form");
    form.action = wrong + "/remove";
    site.submit(&form).assert_page(404, &form.action);
    assert_ne!(site.stored(&part)["attachments"], Value::Null);
    form.action = remove;
    for _ in 0..2 {
        site.submit(&form)
            .assert_leads_to(&format!("{url}?notice=removed"));
        assert_eq!(site.stored(&part)["attachments"], Value::Null);
    }
    site.get(&href).assert_page(404, &href);
    site.assert_consistent();
}

#[test]
fn a_file_that_cannot_be_added_leaves_the_form() {
    let site = Site::with(parts::routes(4 * 1024));
    let part = buhin_core::open(site.home()).unwrap();
    let meta = CallMeta {
        idempotency_key: Some("k".to_owned()),
        ..CallMeta::default()
    };
    let input = json!({"name": "10k", "category": "resistor"});
    let part = part.call("part_create", input, &meta).unwrap()["part"].take();
    let url = format!("/parts/{}", part["id"].as_str().unwrap());
    let form = site
        .page(&url)
        .form("#file-form")
        .with(&[("notes", "kept"), ("kind", "datasheet")]);
    let path = form.action.clone();
    let check = |answer: Answer, status| {
        let page = answer.assert_page(status, &path);
        assert_eq!(page.invalid(), ["file-file"]);
        assert!(
            page.alert()
                .contains("the file was not added. Choose the file again.")
        );
        let form = page.form("#file-form");
        assert_eq!((form.get("notes"), form.get("kind")), ("kept", "datasheet"));
    };
    check(site.submit_file(&form, "big.bin", &[7; 5 * 1024]), 413);
    // A browser sends a field without a file like this.
    check(site.submit_file(&form, "", b""), 422);
    let form = form.with(&[("kind", "x")]);
    let page = site
        .submit_file(&form, "a.txt", b"x")
        .assert_page(422, &path);
    assert_eq!(page.invalid(), ["file-kind"]);
    site.assert_consistent();
}

#[test]
fn only_a_page_can_be_asked_for() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let url = format!("/parts/{part}");
    let mut request = site.request(Method::DELETE, &url);
    *request.body_mut() = Body::empty();
    site.send(request).assert_page(405, &url);
    site.assert_consistent();
}

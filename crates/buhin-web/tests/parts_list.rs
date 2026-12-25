//! The list of parts (DESIGN section 4.2).
#![cfg(test)]

mod support;

use axum::http::Method;
use serde_json::json;
use support::check::Page;
use support::forms::HOSTILE;
use support::http::{Answer, Site, set};

/// The names in the first column.
fn names(page: &Answer) -> Vec<String> {
    page.texts("tbody th a")
}

fn count(page: &Answer) -> String {
    page.texts("#list-count").concat()
}

#[test]
fn a_list_without_rows_says_why() {
    let site = Site::new();
    let empty = |url: &str| site.page(url).texts(".empty-state");
    let inventory = "The inventory is empty.Add a part or import a .buhin file.";
    assert_eq!(empty("/parts"), [inventory]);
    site.add_part(json!({}));
    let way = "Clear the filters or add a part.";
    assert_eq!(
        empty("/parts?query=diode&in_stock=true"),
        [format!("No part matches “diode”.{way}")]
    );
    assert_eq!(
        empty("/parts?in_stock=true"),
        [format!("No part matches the filters.{way}")]
    );
    assert_eq!(
        empty("/parts?page=9"),
        ["This page is after the last one.Show the first page"]
    );
    let first = site.page("/parts?category=resistor&page=9");
    let first = first.attribute(".empty-state a", "href");
    assert_eq!(first, "/parts?category=resistor");
    // As far as a number can go.
    site.page(&format!("/parts?page={}", u64::MAX));
    site.assert_consistent();
}

#[test]
fn a_list_of_archived_parts_alone_leads_to_them() {
    let site = Site::new();
    let archived = "a[href='/parts?archived=true']";
    assert_eq!(site.page("/parts").texts(archived), [""; 0]);
    let part = site.add_part(json!({}));
    site.output("part_archive", &json!({"part_id": part}));
    let page = site.page("/parts");
    assert_eq!(
        page.texts(".empty-state"),
        ["The inventory is empty.Add a part or import a .buhin file.Show archived parts."]
    );
    assert_eq!(page.texts(archived), ["Show archived parts"]);
    let page = site.page(&page.attribute(archived, "href"));
    assert_eq!(names(&page), ["10k"]);
    // A filter that finds nothing says so, and the ways out are those of any filter.
    let page = site.page("/parts?in_stock=true");
    assert_eq!(page.texts(archived), [""; 0]);
    site.assert_consistent();
}

#[test]
fn a_row_shows_what_is_known() {
    let site = Site::new();
    let price = |supplier: &str, currency: &str, price: &str| {
        json!({"supplier": supplier, "currency": currency,
            "prices": [{"min_qty": 1, "pack_price": price}]})
    };
    let full = site.add_part(json!({
        "name": "A", "initial_stock": 250, "location": "Drawer A3", "package": "0805",
        "manufacturer": "Yageo", "mpn": "RC0805",
        "offers": [price("One", "USD", "0.21"), price("Two", "EUR", "0.3"), price("Three", "EUR", "0.2")],
    }));
    let bare = site.add_part(json!({"name": "B", "category": "other"}));
    let archived = site.add_part(json!({"name": "C", "mpn": "X1"}));
    site.output("part_archive", &json!({"part_id": archived}));

    let page = site.page("/parts?archived=true");
    assert_eq!(count(&page), "3 parts");
    assert_eq!(page.texts("caption"), ["Parts"]);
    assert_eq!(names(&page), ["A", "B", "C"]);
    assert_eq!(page.attribute("tbody a", "href"), format!("/parts/{full}"));
    let header = page.texts("thead th");
    assert_eq!(
        header,
        [
            "Name",
            "Stock",
            "Location",
            "Category",
            "Package",
            "Manufacturer and MPN",
            "Best price"
        ]
    );
    // The others remain on a narrow screen.
    assert_eq!(page.texts("thead .cell-optional"), header[3..]);
    let cells = |row: u8| page.texts(&format!("tbody tr:nth-child({row}) td"));
    let prices = site.stored(&full)["offers"].as_array().unwrap().len();
    assert_eq!(prices, 3);
    let best = &cells(1)[5];
    assert!(best.contains("0.21\u{a0}USD") && best.contains("0.2\u{a0}EUR"));
    assert_eq!(
        cells(1)[..5],
        [
            "250\u{a0}pcs",
            "Drawer A3",
            "resistor",
            "0805",
            "Yageo RC0805"
        ]
    );
    assert_eq!(cells(2), ["Out of stock", "", "other", "", "", ""]);
    assert_eq!(cells(3)[4], "X1");
    assert_eq!(page.texts("tbody tr:nth-child(3) th"), ["C Archived"]);

    let page = site.page("/parts");
    assert_eq!(count(&page), "2 parts");
    assert_eq!(
        page.attribute("tbody tr:nth-child(2) a", "href"),
        format!("/parts/{bare}")
    );
    assert_eq!(page.texts("a.button-primary"), ["Add part"]);
    site.assert_consistent();
}

#[test]
fn every_filter_works_and_stays_in_its_control() {
    let site = Site::new();
    site.add_part(json!({
        "name": "match", "initial_stock": 1, "tags": ["smd"], "params": {"resistance": "4k7"},
        "offers": [{"supplier": "Example Parts", "currency": "USD"}],
    }));
    site.add_part(json!({"name": "other", "category": "diode"}));
    let archived = site.add_part(json!({"name": "old", "category": "diode"}));
    site.output("part_archive", &json!({"part_id": archived}));
    let page = site.page("/parts");
    for (value, text) in [
        ("", "Any stock"),
        ("true", "In stock"),
        ("false", "Out of stock"),
    ] {
        let option = format!("#filter-in_stock option[value='{value}']");
        assert_eq!(page.texts(&option), [text]);
    }
    for (name, text) in [
        ("category", "Any category"),
        ("supplier", "Any supplier"),
        ("param", "Any parameter"),
    ] {
        let first = format!("#filter-{name} option:first-child[value='']");
        assert_eq!(page.texts(&first), [text]);
    }
    for (query, found, active) in [
        ("query=match", &["match"][..], 0),
        ("category=resistor", &["match"], 0),
        ("in_stock=true", &["match"], 0),
        ("in_stock=false", &["other"], 0),
        ("supplier=Example%20Parts", &["match"], 1),
        ("tag=smd", &["match"], 1),
        ("param=resistance&min=1k&max=10k", &["match"], 3),
        ("param=resistance&min=5k", &[], 2),
        ("param=resistance&max=4.7k", &["match"], 2),
        ("archived=true", &["match", "old", "other"], 1),
        // An empty or unknown name is ignored.
        (
            "query=&category=&in_stock=&sort=name",
            &["match", "other"],
            0,
        ),
    ] {
        let page = site.page(&format!("/parts?{query}"));
        assert_eq!(names(&page), *found, "{query}");
        let form = page.form("#filter-form");
        for pair in query.split('&') {
            let (name, value) = pair.split_once('=').unwrap();
            let shown = form.get(name);
            assert!(
                name == "sort" || shown == value.replace("%20", " "),
                "{query}"
            );
        }
        let summary = match active {
            0 => "More filters (none active)".to_owned(),
            active => format!("More filters ({active} active)"),
        };
        assert_eq!(page.texts("summary"), [summary], "{query}");
        assert_eq!(page.texts("details[open]").len(), usize::from(active > 0));
        let clear = page.texts(".filter-form a");
        let is_filtered = !query.contains("sort");
        assert_eq!(clear.len(), usize::from(is_filtered), "{query}");
    }
    site.assert_consistent();
}

#[test]
fn a_filter_that_is_not_valid_is_an_error_at_its_control() {
    let site = Site::new();
    site.add_part(json!({"params": {"resistance": "4k7"}}));
    let option = "this value is not one of the options. Choose one of them.";
    let bad = "“bad” is not a resistance. Write 4.7k or 4k7.";
    for (query, controls, says) in [
        ("param=resistance&min=bad", &["min"][..], bad),
        ("param=resistance&max=bad", &["max"], bad),
        (
            "param=resistance&min=bad&max=bad&category=x",
            &["category", "min", "max"],
            bad,
        ),
        (
            "param=resistance&min=2k&max=1k",
            &["param"],
            "“From” is above “To”. Swap the two values.",
        ),
        ("min=1k", &["param"], "choose what the range is of."),
        (
            "param=resistance",
            &["param"],
            "enter a value in “From”, in “To” or in both.",
        ),
        ("param=colour&min=1", &["param"], option),
        ("category=x", &["category"], option),
        ("in_stock=maybe", &["in_stock"], option),
        (
            "archived=yes",
            &["archived"],
            "this value is not valid. Tick the box or leave it empty.",
        ),
    ] {
        let url = format!("/parts?{query}");
        let page = site.get(&url).assert_page(422, &url);
        let ids: Vec<_> = controls
            .iter()
            .map(|name| format!("filter-{name}"))
            .collect();
        let mut invalid = page.invalid();
        invalid.sort_by_key(|id| ids.iter().position(|one| one == id));
        assert_eq!(invalid, ids, "{query}");
        let last = page.errors().pop().unwrap().1;
        assert_eq!(last, format!("Error: {says}"), "{query}");
        assert!(
            page.alert()
                .contains("the list cannot be shown with this filter.")
        );
        assert_eq!(page.texts("table, #list-count, .empty-state"), [""; 0]);
        assert_eq!(page.texts("title"), ["Error: Parts · Buhin"]);
        let form = page.form("#filter-form");
        for pair in query.split('&') {
            let (name, value) = pair.split_once('=').unwrap();
            let is_select = matches!(name, "category" | "in_stock" | "param" | "archived");
            assert!(is_select || form.get(name) == value, "{query}");
        }
    }
    site.assert_consistent();
}

#[test]
fn a_longer_list_has_pages_that_keep_the_filter() {
    let site = Site::new();
    for number in 0..51 {
        site.add_part(json!({"name": format!("part {number:02}")}));
    }
    for first in ["", "&page=0", "&page=x", "&page=1"] {
        let page = site.page(&format!("/parts?category=resistor{first}"));
        assert_eq!(names(&page).len(), 50);
        assert_eq!(count(&page), "51 parts");
        assert_eq!(page.texts(".pagination p"), ["1 to 50 of 51"]);
        assert_eq!(page.texts(".pagination a"), ["Next page"]);
        let next = page.attribute("a[rel=next]", "href");
        assert_eq!(next, "/parts?category=resistor&page=2");
        let page = site.page(&next);
        assert_eq!(names(&page), ["part 50"]);
        assert_eq!(page.texts(".pagination p"), ["51 to 51 of 51"]);
        let back = page.attribute("a[rel=prev]", "href");
        assert_eq!(back, "/parts?category=resistor&page=1");
    }
    site.assert_consistent();
}

#[test]
fn a_supplier_that_is_not_listed_stays_chosen() {
    let site = Site::new();
    let hint = |page: &Answer| page.texts("#filter-supplier-hint");
    let url = "/parts?supplier=Nobody";
    let page = site.page(url);
    assert_eq!(page.form("#filter-form").get("supplier"), "Nobody");
    assert_eq!(hint(&page), [""; 0]);
    // A part has at most 100 offers.
    for start in (0..501).step_by(100) {
        let numbers = start..501.min(start + 100);
        let offer = |number| json!({"supplier": format!("Shop {number:03}"), "currency": "USD"});
        let offers: Vec<_> = numbers.map(offer).collect();
        site.add_part(json!({"offers": offers}));
    }
    let page = site.page("/parts?supplier=Shop%20500");
    assert_eq!(
        hint(&page),
        [
            "Only the first 500 of 501 suppliers are listed. For another one, use “Show parts” on \
             the page “Suppliers”."
        ]
    );
    assert_eq!(page.form("#filter-form").get("supplier"), "Shop 500");
    assert_eq!(names(&page).len(), 1);
    site.assert_consistent();
}

#[test]
fn a_script_gets_the_same_page() {
    let site = Site::new();
    site.add_part(json!({}));
    let url = "/parts?query=10k";
    let mut request = site.request(Method::GET, url);
    set(&mut request, "hx-request", "true");
    let scripted = site.send(request).assert_page(200, url);
    assert_eq!(scripted.text(), site.page(url).text());
    site.assert_consistent();
}

#[test]
fn recorded_text_is_escaped() {
    let site = Site::new();
    site.add_part(json!({
        "name": HOSTILE, "location": HOSTILE, "package": HOSTILE, "manufacturer": HOSTILE,
        "mpn": HOSTILE, "tags": [HOSTILE],
        "offers": [{"supplier": HOSTILE, "currency": "USD"}],
    }));
    let encoded: String = HOSTILE.bytes().map(|byte| format!("%{byte:02X}")).collect();
    for url in [
        "/parts".to_owned(),
        format!("/parts?query={encoded}&tag={encoded}&supplier={encoded}"),
        format!("/parts?query=zzz{encoded}&in_stock=true"),
    ] {
        site.get(&url).assert_page_with(
            200,
            Page {
                hostile: true,
                ..Page::new(&url, "")
            },
        );
    }
    let url = format!("/parts?category={encoded}&param={encoded}&min={encoded}");
    let page = site.get(&url);
    page.assert_page_with(
        422,
        Page {
            hostile: true,
            ..Page::new(&url, "")
        },
    );
    site.assert_consistent();
}

//! Suppliers page (`/suppliers`, DESIGN section 4.8).
#![cfg(test)]

mod support;

use serde_json::json;
use support::check::Page;
use support::forms::HOSTILE;
use support::http::Site;
use support::projects::{cells, hrefs};

const NOTE: &str = "A supplier is created when you add an offer to a part and cannot be edited.";

#[test]
fn an_empty_store_explains_how_suppliers_appear() {
    let site = Site::new();
    let page = site.page("/suppliers");
    assert_eq!(page.texts("title"), ["Suppliers · Buhin"]);
    assert_eq!(page.texts("h1"), ["Suppliers"]);
    assert_eq!(page.texts("#list-count"), ["0 suppliers"]);
    assert_eq!(page.texts(".site-nav [aria-current=page]"), ["Suppliers"]);
    assert_eq!(page.texts(".sentence"), [NOTE]);
    assert_eq!(page.texts(".button-primary"), [""; 0]);
    assert_eq!(page.texts("table"), [""; 0]);
    assert_eq!(
        page.texts(".empty-state"),
        ["No suppliers yet.A supplier appears when you add an offer to a part."]
    );
    site.assert_consistent();
}

#[test]
fn suppliers_are_listed_and_link_to_their_parts() {
    let site = Site::new();
    let resistor = site.add_part(json!({"name": "10k resistor"}));
    let cap = site.add_part(json!({"name": "100nF cap"}));
    site.add_offer(&resistor, json!({"supplier": "Zeta & Sons"}));
    let removed = site.add_offer(&cap, json!({"supplier": "Alpha Parts"}));
    site.output("offer_remove", &json!({"offer_id": removed}));

    let page = site.page("/suppliers");
    assert_eq!(page.texts("#list-count"), ["2 suppliers"]);
    assert_eq!(page.texts("caption"), ["Suppliers"]);
    assert_eq!(page.texts("thead th"), ["Supplier", "Actions"]);
    // First cell is plain text (no link); action repeats supplier name as visually hidden text.
    assert_eq!(hrefs(&page, "tbody th a"), [""; 0]);
    assert_eq!(
        cells(&page, "Suppliers"),
        [
            ["Alpha Parts", "Show parts Alpha Parts"],
            ["Zeta & Sons", "Show parts Zeta & Sons"],
        ]
    );
    let links = hrefs(&page, "tbody td a");
    assert_eq!(
        links,
        [
            "/parts?supplier=Alpha%20Parts",
            "/parts?supplier=Zeta%20%26%20Sons",
        ]
    );

    // Following "Show parts" filters the parts list to that supplier.
    let parts = site.page(&links[1]);
    assert_eq!(parts.texts("#list-count"), ["1 part"]);
    assert_eq!(parts.texts("tbody th a"), ["10k resistor"]);
    site.assert_consistent();
}

#[test]
fn a_long_supplier_list_has_pages() {
    let site = Site::new();
    let part = site.add_part(json!({"name": "Resistor"}));
    for number in 0..51 {
        site.add_offer(&part, json!({"supplier": format!("Supplier {number:02}")}));
    }
    for first in ["/suppliers", "/suppliers?page=0", "/suppliers?page=bad"] {
        let page = site.page(first);
        assert_eq!(page.texts("#list-count"), ["51 suppliers"]);
        assert_eq!(cells(&page, "Suppliers").len(), 50);
        assert_eq!(hrefs(&page, "[rel=next]"), ["/suppliers?page=2"]);
        assert!(hrefs(&page, "[rel=prev]").is_empty());
    }
    let second = site.page("/suppliers?page=2");
    assert_eq!(cells(&second, "Suppliers").len(), 1);
    assert_eq!(hrefs(&second, "[rel=prev]"), ["/suppliers?page=1"]);
    assert!(hrefs(&second, "[rel=next]").is_empty());

    let beyond = site.page("/suppliers?page=3");
    assert_eq!(
        beyond.texts(".empty-state"),
        ["This page is after the last one.Show the first page"]
    );
    assert_eq!(hrefs(&beyond, ".empty-state a"), ["/suppliers"]);
    site.assert_consistent();
}

#[test]
fn supplier_names_are_escaped() {
    let site = Site::new();
    let part = site.add_part(json!({"name": "Part"}));
    site.add_offer(&part, json!({"supplier": HOSTILE}));
    let page = site.get("/suppliers").assert_page_with(
        200,
        Page {
            hostile: true,
            ..Page::new("/suppliers", "")
        },
    );
    assert_eq!(page.texts("tbody th"), [HOSTILE]);
    site.assert_consistent();
}

//! The dashboard (DESIGN section 4.1).
#![cfg(test)]

mod support;

use serde_json::json;
use support::check::Page;
use support::forms::HOSTILE;
use support::http::Site;

#[test]
fn an_empty_store_has_one_sentence() {
    let site = Site::new();
    let page = site.page("/");
    assert_eq!(page.texts("h1"), ["Dashboard"]);
    let empty = "The inventory is empty.Add a part or import a .buhin file.";
    assert_eq!(page.texts(".empty-state"), [empty]);
    assert_eq!(page.texts(".stats, .panel, table"), [""; 0]);
    site.assert_consistent();
}

#[test]
fn archived_parts_alone_are_an_empty_inventory() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    site.output("part_archive", &json!({"part_id": part}));
    let page = site.page("/");
    let empty = "The inventory is empty.Add a part or import a .buhin file.";
    assert_eq!(page.texts(".empty-state"), [empty]);
    assert_eq!(page.texts(".stats, .panel, table"), [""; 0]);
    site.assert_consistent();
}

#[test]
fn a_panel_without_rows_says_so() {
    let site = Site::new();
    site.add_part(json!({}));
    let page = site.page("/");
    assert_eq!(
        page.texts(".empty-state"),
        [
            "No stock movements yet.",
            "No active projects.Add a project."
        ]
    );
    site.assert_consistent();
}

#[test]
fn each_number_is_that_of_the_list_behind_it() {
    let site = Site::new();
    for stock in [0, 0, 5] {
        site.add_part(json!({"initial_stock": stock}));
    }
    let archived = site.add_part(json!({}));
    site.output("part_archive", &json!({"part_id": archived}));
    site.add_project("Desk lamp");
    let project = site.add_project("Clock");
    let archive = json!({"project": project, "patch": {"status": "archived"}});
    site.output("project_update", &archive);
    let page = site.page("/");
    assert_eq!(page.texts(".stats a"), ["3", "2", "1"]);
    assert_eq!(page.texts("tbody a[href^='/projects/']"), ["Desk lamp"]);
    let href = |at| page.attribute(&format!(".stats > :nth-child({at}) a"), "href");
    let hrefs = [href(1), href(2), href(3)];
    assert_eq!(hrefs, ["/parts", "/parts?in_stock=false", "/projects"]);
    assert_eq!(site.page(&hrefs[0]).texts("tbody tr").len(), 3);
    assert_eq!(site.page(&hrefs[1]).texts("tbody tr").len(), 2);
    site.assert_consistent();
}

#[test]
fn it_shows_the_newest_movements_with_their_unit_and_actor() {
    let site = Site::new();
    let slug = site.add_project("Desk lamp");
    let wire = site.add_part(json!({"name": "Wire", "stock_unit": "m", "initial_stock": 100}));
    for quantity in 1..=10 {
        let input =
            json!({"part_id": wire, "quantity": quantity, "reason": "use", "project": slug});
        site.create("stock_remove", input);
    }
    let page = site.page("/");
    assert_eq!(
        page.texts("caption"),
        ["Recent stock movements, newest first", "Active projects"]
    );
    let all = |at| {
        let link = format!(".panel:nth-of-type({at}) .panel-header a");
        (page.texts(&link).concat(), page.attribute(&link, "href"))
    };
    let link = |text: &str, href: &str| (text.to_owned(), href.to_owned());
    assert_eq!(all(1), link("All movements", "/stock"));
    assert_eq!(all(2), link("All projects", "/projects"));
    let changes = page.texts(".panel:first-of-type tbody tr");
    assert_eq!(changes.len(), 10);
    for (row, quantity) in changes.iter().zip((1..=10).rev()) {
        assert!(row.contains(&format!("\u{2212}{quantity}\u{a0}m")), "{row}");
        assert!(row.starts_with("Wire") && row.contains("Used"), "{row}");
        assert!(row.contains("lamp"), "{row}");
    }
    assert_eq!(
        page.texts("thead th"),
        [
            "Part", "Change", "Reason", "When", "Project", "By", "Project", "Updated"
        ]
    );
    let updated = page.texts(".panel:nth-of-type(2) tbody td");
    let stored = site.output("project_get", &json!({"project": slug}))["project"].take();
    let day = &stored["updated_at"].as_str().unwrap()[..10];
    assert_eq!(updated, [day]);
    let log = site.output("stock_log", &json!({"limit": 1}));
    let newest = &log["items"][0];
    let day = &newest["created_at"].as_str().unwrap()[..10];
    let when = &page.texts(".panel:first-of-type tbody tr:first-child td")[2];
    assert!(when.starts_with(day), "{when}");
    let actor = newest["actor"].as_str().unwrap();
    assert!(changes[0].ends_with(actor), "{}", changes[0]);
    site.assert_consistent();
}

#[test]
fn recorded_text_is_escaped_and_the_search_needs_no_script() {
    let site = Site::new();
    site.add_part(json!({"name": HOSTILE, "initial_stock": 1}));
    site.add_project(HOSTILE);
    let page = site.get("/").assert_page_with(
        200,
        Page {
            hostile: true,
            ..Page::new("/", "")
        },
    );
    let search = page.form("#filter-form");
    assert_eq!(search.action, "/parts");
    assert_eq!(search.fields, [("query".to_owned(), String::new())]);
    assert!(!page.text().contains("hx-"));
    site.assert_consistent();
}

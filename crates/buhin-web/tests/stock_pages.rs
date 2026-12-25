//! Stock movements page (`/stock`, DESIGN section 4.5).
#![cfg(test)]

mod support;

use axum::http::Method;
use buhin_core::Buhin;
use buhin_core::op::CallMeta;
use serde_json::json;
use support::check::Page;
use support::forms::{HOSTILE, UNKNOWN};
use support::http::{Site, set};
use support::projects::{cells, hrefs};

const NOTE: &str = "To correct the stock of a part, open the part and record a count.";

#[test]
fn an_empty_store_has_a_message_and_no_table() {
    let site = Site::new();
    let page = site.page("/stock");
    assert_eq!(page.texts("title"), ["Stock movements · Buhin"]);
    assert_eq!(page.texts("h1"), ["Stock movements"]);
    assert_eq!(page.texts("#list-count"), ["0 movements"]);
    assert_eq!(page.texts(".site-nav [aria-current=page]"), ["Stock"]);
    assert_eq!(page.texts(".sentence"), [NOTE]);
    assert_eq!(page.texts(".button-primary"), [""; 0]);
    assert_eq!(page.texts(".empty-state"), ["No stock movements yet."]);
    assert_eq!(page.texts("table"), [""; 0]);
    assert_eq!(page.texts("#filter-project option"), ["Any project"]);
    assert_eq!(page.texts("#filter-form .actions a"), [""; 0]);
    site.assert_consistent();
}

#[test]
fn movements_show_newest_first_with_units_and_filters() {
    let site = Site::new();
    let lamp = site.add_project("Desk lamp");
    let clock = site.add_project("Clock");
    site.output(
        "project_update",
        &json!({"project": clock, "patch": {"status": "archived"}}),
    );
    let resistor = site.add_part(json!({
        "name": "10k resistor",
        "stock_unit": "pcs",
        "initial_stock": 20,
    }));
    let wire = site.add_part(json!({
        "name": "Hookup wire",
        "stock_unit": "m",
        "initial_stock": 50,
    }));
    site.create(
        "stock_remove",
        json!({
            "part_id": wire,
            "quantity": 3,
            "reason": "use",
            "project": lamp,
            "note": "Power leads",
        }),
    );

    let page = site.page("/stock");
    assert_eq!(page.texts("#list-count"), ["3 movements"]);
    assert_eq!(page.texts("caption"), ["Stock movements, newest first"]);
    assert_eq!(
        page.texts("thead th"),
        [
            "When",
            "Part",
            "Change",
            "Reason",
            "On hand after",
            "Project",
            "By",
            "Note",
        ]
    );
    let rows = cells(&page, "Stock movements, newest first");
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0][1..],
        [
            "Hookup wire",
            "\u{2212}3 m",
            "Used",
            "47 m",
            "desk-lamp",
            "http",
            "Power leads",
        ]
    );
    assert!(page.text().contains("\u{2212}3\u{a0}m"));
    assert!(page.text().contains("47\u{a0}m"));
    assert_eq!(
        rows[1][1..],
        [
            "Hookup wire",
            "+50 m",
            "Adjusted",
            "50 m",
            "",
            "http",
            "initial stock",
        ]
    );
    assert_eq!(
        rows[2][1..],
        [
            "10k resistor",
            "+20 pcs",
            "Adjusted",
            "20 pcs",
            "",
            "http",
            "initial stock",
        ]
    );
    assert_eq!(
        hrefs(&page, "tbody td:nth-of-type(1) a"),
        [
            format!("/parts/{wire}"),
            format!("/parts/{wire}"),
            format!("/parts/{resistor}"),
        ]
    );
    assert_eq!(
        hrefs(&page, "tbody td:nth-of-type(5) a"),
        ["/projects/desk-lamp"]
    );
    assert_eq!(
        page.texts("#filter-project option"),
        [
            "Any project",
            "Clock (clock, archived)",
            "Desk lamp (desk-lamp)",
        ]
    );

    // Filter by part (including an archived part).
    site.output("part_archive", &json!({"part_id": wire}));
    let by_part = site.page(&format!("/stock?part={wire}"));
    assert_eq!(by_part.texts("#list-count"), ["2 movements"]);
    assert_eq!(by_part.texts("#filter-form dt"), ["Part"]);
    assert_eq!(by_part.texts("#filter-form dd"), ["Hookup wire"]);
    assert_eq!(
        by_part.attribute("#filter-form dd a", "href"),
        format!("/parts/{wire}")
    );
    assert_eq!(by_part.form("#filter-form").get("part"), wire);
    assert_eq!(by_part.texts("#filter-form .actions a"), ["Clear filters"]);
    assert_eq!(
        by_part.attribute("#filter-form .actions a", "href"),
        "/stock"
    );

    // Filter by project alone, and by part + project together.
    let by_project = site.page("/stock?project=desk-lamp");
    assert_eq!(by_project.texts("#list-count"), ["1 movement"]);
    assert_eq!(by_project.form("#filter-form").get("project"), "desk-lamp");
    assert_eq!(cells(&by_project, "Stock movements, newest first").len(), 1);

    let both = site.page(&format!("/stock?part={resistor}&project=desk-lamp"));
    assert_eq!(both.texts("#list-count"), ["0 movements"]);
    assert_eq!(
        both.texts(".empty-state"),
        ["No movement matches.Clear the filters."]
    );
    assert_eq!(hrefs(&both, ".empty-state a"), ["/stock"]);
    site.assert_consistent();
}

#[test]
fn invalid_and_missing_filters_report_clear_errors() {
    let site = Site::new();
    let part = site.add_part(json!({"name": "Relay", "initial_stock": 1}));
    let slug = site.add_project("Lamp");

    // Non-UUID part id: 422 error in summary only, no description list or hidden input.
    let bad_part = site
        .get("/stock?part=not-an-id")
        .assert_page(422, "/stock?part=not-an-id");
    assert_eq!(bad_part.texts("#list-count"), [""; 0]);
    assert_eq!(bad_part.texts("table"), [""; 0]);
    assert_eq!(bad_part.texts("#filter-form dl"), [""; 0]);
    assert_eq!(bad_part.texts("#filter-form input[name=part]"), [""; 0]);
    assert_eq!(
        bad_part.texts(".alert-title"),
        ["Error: the list cannot be shown with this filter."]
    );
    assert_eq!(bad_part.texts(".alert-danger li a"), [""; 0]);
    assert!(!bad_part.text().contains("hx-"));

    // Unknown part UUID: 404 Part not found error page.
    let missing_part = site
        .get(&format!("/stock?part={UNKNOWN}"))
        .assert_page(404, &format!("/stock?part={UNKNOWN}"));
    assert_eq!(missing_part.texts("h1"), ["Part not found"]);

    // Unknown project slug: 422 error at the project select, which resets to "Any project".
    let missing_project = site
        .get("/stock?project=no-such-project")
        .assert_page(422, "/stock?project=no-such-project");
    assert_eq!(missing_project.texts("#list-count"), [""; 0]);
    assert_eq!(missing_project.texts("table"), [""; 0]);
    assert_eq!(missing_project.form("#filter-form").get("project"), "");
    assert_eq!(
        missing_project.errors(),
        [(
            "filter-project".to_owned(),
            "Error: this choice is no longer available. Choose again.".to_owned()
        )]
    );

    // Valid part kept while project is gone (satisfies P27).
    let url = format!("/stock?part={part}&project=no-such-project");
    let part_ok = site.get(&url).assert_page(422, &url);
    assert_eq!(part_ok.texts("#filter-form dd"), ["Relay"]);
    assert_eq!(part_ok.form("#filter-form").get("part"), part);
    assert_eq!(part_ok.invalid(), ["filter-project"]);

    // A project id is rejected because the select offers slugs only.
    let project = site.output("project_get", &json!({"project": slug}));
    let project_id = project["project"]["id"].as_str().unwrap();
    let url = format!("/stock?project={project_id}");
    let by_id = site.get(&url).assert_page(422, &url);
    assert_eq!(by_id.invalid(), ["filter-project"]);

    // Both invalid part and missing project are reported together.
    let url = "/stock?part=bad&project=no-such-project";
    let both = site.get(url).assert_page(422, url);
    assert_eq!(both.invalid(), ["filter-project"]);
    assert_eq!(both.texts(".alert-danger li").len(), 2);
    site.assert_consistent();
}

#[test]
fn a_long_log_paginates_and_keeps_filters() {
    let site = Site::new();
    let part = site.add_part(json!({"name": "Cap", "initial_stock": 1}));
    for _ in 0..50 {
        site.create(
            "stock_add",
            json!({"part_id": part, "quantity": 1, "reason": "purchase"}),
        );
    }
    let query = format!("/stock?part={part}");
    for first in [
        query.clone(),
        format!("{query}&page=0"),
        format!("{query}&page=abc"),
    ] {
        let page = site.page(&first);
        assert_eq!(page.texts("#list-count"), ["51 movements"]);
        assert_eq!(cells(&page, "Stock movements, newest first").len(), 50);
        assert_eq!(hrefs(&page, "[rel=next]"), [format!("{query}&page=2")]);
        assert!(hrefs(&page, "[rel=prev]").is_empty());
    }
    let second = site.page(&format!("{query}&page=2"));
    assert_eq!(cells(&second, "Stock movements, newest first").len(), 1);
    assert_eq!(hrefs(&second, "[rel=prev]"), [format!("{query}&page=1")]);
    assert!(hrefs(&second, "[rel=next]").is_empty());

    let beyond = site.page(&format!("{query}&page=3"));
    assert_eq!(
        beyond.texts(".empty-state"),
        ["This page is after the last one.Show the first page"]
    );
    assert_eq!(hrefs(&beyond, ".empty-state a"), [query]);
    site.assert_consistent();
}

#[test]
fn a_project_beyond_the_limit_can_still_be_filtered() {
    let site = Site::new();
    let buhin = Buhin::open(site.home()).unwrap();
    for number in 0..501 {
        let project = json!({"name": format!("p{number:03}")});
        let meta = CallMeta {
            idempotency_key: Some(format!("project-{number}")),
            ..CallMeta::default()
        };
        buhin.call("project_create", project, &meta).unwrap();
    }
    let page = site.page("/stock");
    assert_eq!(
        page.texts("#filter-project-hint"),
        ["Only the first 500 of 501 projects are listed."]
    );
    assert_eq!(page.texts("#filter-project option").len(), 501);
    let filtered = site.page("/stock?project=p500");
    assert_eq!(filtered.form("#filter-form").get("project"), "p500");
    site.assert_consistent();
}

#[test]
fn htmx_gets_the_complete_page_and_hostile_text_is_escaped() {
    let site = Site::new();
    let slug = site.add_project(HOSTILE);
    let part = site.add_part(json!({"name": HOSTILE, "initial_stock": 5}));
    site.create(
        "stock_remove",
        json!({
            "part_id": part,
            "quantity": 1,
            "reason": "use",
            "project": slug,
            "note": HOSTILE,
        }),
    );

    let url = format!("/stock?part={part}");
    let full = site.get(&url).assert_page_with(
        200,
        Page {
            hostile: true,
            ..Page::new(&url, "")
        },
    );
    let mut request = site.request(Method::GET, &url);
    set(&mut request, "hx-request", "true");
    let partial = site.send(request);
    assert_eq!(partial.status, 200);
    assert_eq!(partial.text(), full.text());
    site.assert_consistent();
}

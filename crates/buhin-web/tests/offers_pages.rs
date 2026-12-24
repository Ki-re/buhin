//! The offer form and the page that removes an offer (DESIGN sections 4.4 and 5.4).
#![cfg(test)]

mod support;

use serde_json::{Value, json};
use support::check::Page;
use support::forms::{Filled, HOSTILE, UNKNOWN};
use support::http::Site;

const FORM: &str = "#offer-form";

/// A store with one part.
struct Offers {
    site: Site,
    part: String,
}

impl Offers {
    fn new() -> Self {
        let site = Site::new();
        let part = site.add_part(json!({}));
        Self { site, part }
    }

    /// The address of the part, with an end.
    fn url(&self, end: &str) -> String {
        format!("/parts/{}{end}", self.part)
    }

    fn saved(&self) -> String {
        self.url("?notice=saved")
    }

    fn new_form(&self, changes: &[(&str, &str)]) -> Filled {
        let start = [("supplier", "Example Parts"), ("currency", "USD")];
        let form = self.site.page(&self.url("/offers/new")).form(FORM);
        form.with(&start).with(changes)
    }

    fn edit_form(&self, offer: &str, changes: &[(&str, &str)]) -> Filled {
        let url = self.url(&format!("/offers/{offer}"));
        self.site.page(&url).form(FORM).with(changes)
    }

    fn add(&self, more: Value) -> String {
        self.site.add_offer(&self.part, more)
    }

    fn stored(&self) -> Value {
        self.site.stored(&self.part)["offers"].take()
    }
}

#[test]
fn an_offer_keeps_everything_that_was_entered() {
    let offers = Offers::new();
    let site = &offers.site;
    let page = site.page(&offers.url("/offers/new"));
    assert_eq!(page.texts("h1"), ["Add offer"]);
    let about = page.texts(".sentence").concat();
    assert!(about.starts_with("A part has one offer per supplier and SKU"));
    assert!(!page.texts("main a").contains(&"Remove offer".to_owned()));

    let form = offers.new_form(&[
        ("sku", "C1"),
        ("url", "https://example.com/1"),
        ("pack_qty", "10 pcs"),
        ("moq", "20"),
        ("prices", "100: 0.21\r\n\r\n20 pcs: 0.50"),
        ("notes", "one\r\ntwo"),
        ("checked_at", "2026-12-24"),
    ]);
    for _ in 0..2 {
        site.submit(&form).assert_leads_to(&offers.saved());
        assert_eq!(offers.stored().as_array().unwrap().len(), 1);
    }
    let stored = offers.stored();
    let offer = &stored[0];
    let expected = json!({
        "id": offer["id"], "supplier": "Example Parts", "sku": "C1",
        "url": "https://example.com/1", "currency": "USD", "pack_qty": 10, "moq": 20,
        "prices": [
            {"min_qty": 20, "pack_price": "0.5", "unit_price": "0.05"},
            {"min_qty": 100, "pack_price": "0.21", "unit_price": "0.021"},
        ],
        "notes": "one\ntwo", "checked_at": "2026-12-24T00:00:00.000Z", "retired": false,
    });
    assert_eq!(*offer, expected);

    let url = offers.url(&format!("/offers/{}", offer["id"].as_str().unwrap()));
    let page = site.page(&url);
    assert_eq!(page.texts("h1"), ["Edit offer"]);
    assert_eq!(page.texts(".sentence"), [""; 0]);
    assert_eq!(page.texts("datalist option").len(), 1);
    let shown = page.form(FORM);
    for (name, value) in [
        ("supplier", "Example Parts"),
        ("pack_qty", "10"),
        ("moq", "20"),
        ("prices", "20: 0.5\r\n100: 0.21"),
        ("checked_at", "2026-12-24"),
    ] {
        assert_eq!(shown.get(name), value);
    }
    site.submit(&shown).assert_leads_to(&offers.saved());
    assert_eq!(offers.stored(), stored);

    // What is emptied is not sent.
    let names = [
        "sku",
        "url",
        "pack_qty",
        "moq",
        "prices",
        "notes",
        "checked_at",
    ];
    let empty: Vec<_> = names.into_iter().map(|name| (name, "")).collect();
    let shown = offers.edit_form(offer["id"].as_str().unwrap(), &[]);
    site.submit(&shown.with(&empty))
        .assert_leads_to(&offers.saved());
    let bare = json!([{
        "id": expected["id"], "supplier": "Example Parts", "currency": "USD", "pack_qty": 1,
        "moq": 1, "retired": false,
    }]);
    assert_eq!(offers.stored(), bare);
    site.assert_consistent();
}

#[test]
fn the_same_listing_is_replaced() {
    let offers = Offers::new();
    let offer = offers.add(json!({"sku": "C1", "notes": "old"}));
    let form = offers.new_form(&[("sku", "c1"), ("notes", "new")]);
    offers.site.submit(&form).assert_leads_to(&offers.saved());
    let stored = offers.stored();
    assert_eq!(stored.as_array().unwrap().len(), 1);
    assert_eq!(
        (&stored[0]["id"], &stored[0]["notes"]),
        (&json!(offer), &json!("new"))
    );
    offers.site.assert_consistent();
}

#[test]
fn the_time_of_the_last_check_stays_with_its_day() {
    let offers = Offers::new();
    let at = "2026-12-24T10:15:00.000Z";
    let offer = offers.add(json!({"checked_at": at}));
    let site = &offers.site;
    let form = offers.edit_form(&offer, &[("notes", "x")]);
    assert_eq!(form.get("checked_at"), "2026-12-24");
    site.submit(&form).assert_leads_to(&offers.saved());
    assert_eq!(offers.stored()[0]["checked_at"], at);
    let form = offers.edit_form(&offer, &[("checked_at", "2026-12-25")]);
    for _ in 0..2 {
        site.submit(&form).assert_leads_to(&offers.saved());
        assert_eq!(offers.stored()[0]["checked_at"], "2026-12-25T00:00:00.000Z");
    }
    site.assert_consistent();
}

#[test]
fn errors_come_back_with_the_form() {
    let offers = Offers::new();
    let site = &offers.site;
    let path = offers.url("/offers");
    let form = offers.new_form(&[
        ("supplier", ""),
        ("currency", "dollar"),
        ("pack_qty", "1,5"),
        ("moq", "x"),
        ("prices", "1: 0.5\r\n\r\n5\r\nx: 1\r\n7: 0,5"),
        ("checked_at", "24.12.2026"),
        ("notes", "kept"),
    ]);
    let page = site.submit(&form).assert_page(422, &path);
    let names = [
        "supplier",
        "currency",
        "pack_qty",
        "moq",
        "prices",
        "checked_at",
    ];
    assert_eq!(page.invalid(), names.map(|name| format!("offer-{name}")));
    let lines = page.texts(".alert li");
    for line in ["line 3: ", "line 4: ", "line 5: "] {
        let start = format!("Price breaks: {line}");
        assert!(
            lines.iter().any(|item| item.starts_with(&start)),
            "{lines:?}"
        );
    }
    for (name, value) in &form.fields {
        assert_eq!(page.form(FORM).get(name), value, "{name}");
    }
    let page = site
        .submit(&offers.new_form(&[("currency", "")]))
        .assert_page(422, &path);
    assert_eq!(
        page.errors()[0].1,
        "Error: enter a currency code, for example USD."
    );

    // Found by the operation.
    for (name, value, says) in [
        ("prices", "1: 1\r\n\r\n1: 2", "line 3: "),
        ("prices", "0: 1", "line 1: "),
        ("pack_qty", "0", ""),
        ("url", "ftp://example.com", ""),
    ] {
        let form = offers.new_form(&[(name, value)]);
        let page = site.submit(&form).assert_page(422, &path);
        assert_eq!(page.invalid(), [format!("offer-{name}")]);
        let text = &page.errors()[0].1;
        assert!(text.starts_with(&format!("Error: {says}")), "{text}");
    }
    assert_eq!(offers.stored(), Value::Null);
    site.assert_consistent();
}

#[test]
fn an_offer_cannot_become_another_one() {
    let offers = Offers::new();
    let first = offers.add(json!({"sku": "C1"}));
    let second = offers.add(json!({"sku": "C2"}));
    let form = offers.edit_form(&second, &[("sku", "C1")]);
    let page = offers.site.submit(&form).assert_page(409, &form.action);
    let href = offers.url(&format!("/offers/{first}"));
    assert_eq!(page.attribute(".alert a", "href"), href);
    assert_eq!(page.form(FORM).get("sku"), "C1");

    let form = offers.new_form(&[("sku", "C3")]);
    offers.site.submit(&form).assert_leads_to(&offers.saved());
    let other = form.with(&[("sku", "C4")]);
    let page = offers.site.submit(&other).assert_page(409, &other.action);
    assert!(
        page.alert()
            .contains("this form was already saved with other values.")
    );
    let old = offers.new_form(&[("sku", "C5"), ("csrf", "old")]);
    let page = offers.site.submit(&old).assert_page(403, &old.action);
    assert_eq!(page.form(FORM).get("sku"), "C5");
    assert_eq!(offers.stored().as_array().unwrap().len(), 3);
    offers.site.assert_consistent();
}

#[test]
fn an_offer_of_another_part_is_not_found() {
    let offers = Offers::new();
    let site = &offers.site;
    let own = offers.add(json!({}));
    let stranger = site.add_part(json!({"name": "other"}));
    let other = site.add_offer(&stranger, json!({}));
    let edit = offers.edit_form(&own, &[]);
    let remove = format!("{}/remove", edit.action);
    let mut remove = site.get(&remove).form("main form");
    for id in [other.as_str(), UNKNOWN, "x"] {
        let path = offers.url(&format!("/offers/{id}"));
        let mut edit = offers.edit_form(&own, &[]);
        edit.action.clone_from(&path);
        remove.action = format!("{path}/remove");
        for answer in [
            site.get(&path),
            site.get(&remove.action),
            site.submit(&edit),
            site.submit(&remove),
        ] {
            assert_eq!(answer.status, 404, "{id}");
            assert_eq!(answer.texts("h1"), ["Offer not found"]);
        }
    }
    assert_eq!(offers.stored().as_array().unwrap().len(), 1);
    assert_ne!(site.stored(&stranger)["offers"], Value::Null);
    site.assert_consistent();
}

#[test]
fn an_offer_is_removed_or_retired_after_a_question() {
    let offers = Offers::new();
    let site = &offers.site;
    for outcome in ["removed", "retired"] {
        let offer = offers.add(json!({"sku": outcome}));
        if outcome == "retired" {
            let bought = json!({"part_id": offers.part, "quantity": 1, "reason": "purchase",
                "offer_id": offer});
            site.create("stock_add", bought);
        }
        let edit = offers.url(&format!("/offers/{offer}"));
        let path = site.page(&edit).attribute("main > .actions a", "href");
        assert_eq!(path, format!("{edit}/remove"));
        let before = offers.stored();
        let page = Page {
            confirmation: true,
            ..Page::new(&path, "")
        };
        let page = site.get(&path).assert_page_with(200, page);
        assert_eq!(offers.stored(), before);
        assert_eq!(
            page.texts("h1"),
            [format!("Remove the offer “Example Parts, {outcome}”?")]
        );
        assert_eq!(
            page.texts(".breadcrumbs li"),
            ["Parts", "10k", "Edit offer", "Remove offer"]
        );
        assert_eq!(page.attribute(".actions a.button", "href"), edit);
        let form = page.form("main form");
        assert_eq!(form.action, path);
        for _ in 0..2 {
            site.submit(&form)
                .assert_leads_to(&offers.url(&format!("?notice={outcome}")));
        }
    }
    let stored = offers.stored();
    assert_eq!(stored.as_array().unwrap().len(), 1);
    assert_eq!(stored[0]["retired"], true);
    let page = site.page(&offers.url("?notice=retired"));
    assert!(page.alert().starts_with("The offer is kept as retired"));

    // Saving it makes it active again.
    let offer = stored[0]["id"].as_str().unwrap();
    let page = site.page(&offers.url(&format!("/offers/{offer}")));
    assert_eq!(
        page.texts(".sentence"),
        ["This offer is retired. Saving makes it active again."]
    );
    assert!(page.texts("main a").contains(&"Remove offer".to_owned()));
    site.submit(&page.form(FORM))
        .assert_leads_to(&offers.saved());
    assert_eq!(offers.stored()[0]["retired"], false);
    site.assert_consistent();
}

#[test]
fn the_offers_of_an_archived_part_are_only_shown() {
    let offers = Offers::new();
    let site = &offers.site;
    let prices = json!([{"min_qty": 1, "pack_price": "0.5"}]);
    let more = json!({"sku": "C1", "prices": prices, "notes": "Reel.",
        "checked_at": "2026-12-24T10:00:00.000Z"});
    let offer = offers.add(more);
    let add = offers.new_form(&[]);
    let edit = offers.edit_form(&offer, &[]);
    let remove = format!("{}/remove", edit.action);
    let remove = site.get(&remove).form("main form");
    site.output("part_archive", &json!({"part_id": offers.part}));
    let archived = |url| Page {
        archived: true,
        ..Page::new(url, "")
    };
    let part = offers.url("");
    let page = site.get(&part).assert_page_with(200, archived(&part));
    assert!(page.text().contains(&edit.action));
    let page = site
        .get(&edit.action)
        .assert_page_with(200, archived(&edit.action));
    assert_eq!(page.texts("h1"), ["Offer"]);
    assert_eq!(
        page.alert(),
        "This part is archived. Restore it to change it."
    );
    assert_eq!(page.texts("form, .button"), [""; 0]);
    assert_eq!(
        page.texts("dt"),
        [
            "Supplier",
            "SKU",
            "Currency",
            "Pack quantity",
            "Minimum order",
            "Price breaks",
            "Notes",
            "Last checked"
        ]
    );
    assert_eq!(page.texts("dd")[5], "1: 0.5");
    let new = offers.url("/offers/new");
    for (path, answer) in [
        (&new, site.get(&new)),
        (&remove.action, site.get(&remove.action)),
        (&remove.action, site.submit(&remove)),
        (&edit.action, site.submit(&edit)),
        (&add.action, site.submit(&add)),
    ] {
        let page = answer.assert_page_with(409, archived(path));
        assert_eq!(
            page.alert(),
            "Error: this part is archived. Restore it to change it."
        );
        assert_eq!(page.texts("main button"), ["Restore part"]);
    }
    assert_eq!(offers.stored().as_array().unwrap().len(), 1);
    site.assert_consistent();
}

#[test]
fn recorded_text_is_escaped() {
    let offers = Offers::new();
    let site = &offers.site;
    let offer = offers.add(json!({"supplier": HOSTILE, "sku": HOSTILE, "notes": HOSTILE}));
    let path = offers.url(&format!("/offers/{offer}"));
    let hostile = |url| Page {
        hostile: true,
        ..Page::new(url, "")
    };
    site.get(&path).assert_page_with(200, hostile(&path));
    let new = offers.url("/offers/new");
    site.get(&new).assert_page_with(200, hostile(&new));
    let names = [
        "supplier",
        "sku",
        "url",
        "currency",
        "pack_qty",
        "prices",
        "checked_at",
    ];
    let bad: Vec<_> = names.into_iter().map(|name| (name, HOSTILE)).collect();
    let form = offers.new_form(&bad);
    site.submit(&form)
        .assert_page_with(422, hostile(&form.action));
    let remove = format!("{path}/remove");
    let page = Page {
        confirmation: true,
        ..hostile(&remove)
    };
    site.get(&remove).assert_page_with(200, page);
    assert_eq!(site.get(&offers.url("/offers")).status, 405);
    site.output("part_archive", &json!({"part_id": offers.part}));
    let page = Page {
        archived: true,
        ..hostile(&path)
    };
    site.get(&path).assert_page_with(200, page);
    site.assert_consistent();
}

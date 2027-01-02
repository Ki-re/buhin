//! The offer form and the page that removes an offer (DESIGN sections 4.4 and 5.4).
#![cfg(test)]

mod support;

use serde_json::{Value, json};
use support::busy::while_busy;
use support::check::Page;
use support::forms::{Filled, HOSTILE, UNKNOWN};
use support::http::{Answer, Site, answer};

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

    /// The confirmation page of an offer, also after a failure.
    #[track_caller]
    fn question(&self, answer: Answer, status: u16, offer: &str) -> Answer {
        let path = self.url(&format!("/offers/{offer}/remove"));
        let page = Page {
            confirmation: true,
            ..Page::new(&path, "")
        };
        answer.assert_page_with(status, page)
    }

    #[track_caller]
    fn remove_form(&self, offer: &str) -> Filled {
        let path = self.url(&format!("/offers/{offer}/remove"));
        self.question(self.site.get(&path), 200, offer)
            .form("main form")
    }

    /// Sends forms at the same time.
    fn submit_together(&self, forms: &[&Filled]) -> Vec<Answer> {
        let requests = forms.iter().map(|form| self.site.submit_request(form));
        let requests: Vec<_> = requests.collect();
        self.site.runtime.block_on(async {
            let sent = requests.into_iter();
            let sent = sent.map(|one| tokio::spawn(answer(self.site.router.clone(), one)));
            let mut answers = Vec::new();
            for one in sent.collect::<Vec<_>>() {
                answers.push(one.await.unwrap());
            }
            answers
        })
    }
}

/// The page of the part leads to every page of its offers.
#[test]
fn the_links_of_the_part_lead_to_these_pages() {
    let offers = Offers::new();
    let site = &offers.site;
    let part = offers.url("");
    let follow = |page: &Answer, end: &str, text: &str, heading: &str, archived| {
        let href = format!("{part}/offers/{end}");
        let link = format!("main a[href='{href}']");
        for shown in page.texts(&link) {
            assert!(shown.contains(text), "{shown}");
        }
        // Panics without such a link.
        let href = page.attribute(&link, "href");
        let to = Page {
            archived,
            ..Page::new(&href, "")
        };
        let page = site.get(&href).assert_page_with(200, to);
        assert_eq!(page.texts("h1"), [heading]);
    };
    let page = site.page(&part);
    assert_eq!(page.texts("main a[href$='/offers/new']").len(), 2);
    follow(&page, "new", "Add ", "Add offer", false);
    let offer = offers.add(json!({}));
    let page = site.page(&part);
    follow(&page, "new", "Add offer", "Add offer", false);
    follow(&page, &offer, "Edit Example Parts", "Edit offer", false);
    site.output("part_archive", &json!({"part_id": offers.part}));
    follow(
        &site.get(&part),
        &offer,
        "View Example Parts",
        "Offer",
        true,
    );
    site.assert_consistent();
}

#[test]
fn the_add_form_says_what_it_needs() {
    let offers = Offers::new();
    let page = offers.site.page(&offers.url("/offers/new"));
    assert_eq!(page.texts("h1"), ["Add offer"]);
    assert_eq!(page.texts(".breadcrumbs li"), ["Parts", "10k", "Add offer"]);
    assert_eq!(
        page.texts(".sentence"),
        [
            "A part has one offer per supplier and SKU, or per supplier and listing URL when \
             there is no SKU. If this offer already exists, saving replaces it."
        ]
    );
    assert_eq!(
        page.texts("#offer-form label"),
        [
            "Supplier (required)",
            "SKU",
            "Listing URL",
            "Currency (required)",
            "Pack quantity",
            "Minimum order",
            "Price breaks",
            "Notes",
            "Last checked"
        ]
    );
    assert_eq!(
        page.texts("#offer-form .field-hint"),
        [
            "One per line: smallest quantity and price of a pack, for example “100: 0.21”.",
            "For example 2026-12-24."
        ]
    );
    assert_eq!(page.attribute("#offer-url", "type"), "url");
    for name in ["pack_qty", "moq"] {
        let control = format!("#offer-{name}");
        assert_eq!(page.attribute(&control, "inputmode"), "numeric", "{name}");
    }
    assert_eq!(page.texts(".button-primary"), ["Save offer"]);
    assert_eq!(page.texts("#offer-form a.button"), ["Cancel"]);
    let cancel = page.attribute("#offer-form a.button", "href");
    assert_eq!(cancel, offers.url(""));
    assert!(!page.texts("main a").contains(&"Remove offer".to_owned()));
    offers.site.assert_consistent();
}

#[test]
fn an_offer_keeps_everything_that_was_entered() {
    let offers = Offers::new();
    let site = &offers.site;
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
    assert_eq!(
        page.texts(".breadcrumbs li"),
        ["Parts", "10k", "Edit offer"]
    );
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
    assert_eq!(
        page.texts(".alert-title"),
        ["Error: the offer was not saved."]
    );
    assert_eq!(page.errors()[0].1, "Error: enter a supplier.");
    let lines = page.texts(".alert li");
    let no_colon = "Price breaks: line 3: write the smallest quantity, a colon and the price of a \
                    pack, for example “100: 0.21”.";
    assert!(lines.iter().any(|item| item == no_colon), "{lines:?}");
    for line in ["line 4: ", "line 5: "] {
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
    let (long, too_long) = ("x".repeat(3000), "x".repeat(200_000));
    let many: Vec<_> = (1..=51).map(|quantity| format!("{quantity}: 1")).collect();
    let many = many.join("\r\n");
    for (name, value, says) in [
        ("prices", "1: 1\r\n\r\n1: 2", "line 3: "),
        ("prices", "0: 1", "line 1: "),
        ("supplier", &long, "this value must have at most"),
        ("sku", &long, "this value must have at most"),
        ("pack_qty", "0", "this value must be from 1"),
        ("moq", "0", "this value must be from 1"),
        ("moq", "1000000001", "this value must be"),
        ("prices", &many, "this value must have at most 50 entries"),
        ("prices", "1: 1000000001", "line 1: "),
        ("notes", &too_long, "this value must have at most"),
        ("url", "ftp://example.com", "this value must start with"),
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

    assert_eq!(page.texts(".alert a"), ["Example Parts, C1"]);
    let says = "this part already has an offer for this listing. Open Example Parts, C1.";
    assert_eq!(page.texts(".alert li"), [says]);
    assert!(!page.texts("body").concat().contains(&first));
    let url = ("url", "https://example.com/1");
    offers.add(json!({"url": url.1}));
    let form = offers.edit_form(&second, &[("sku", ""), url]);
    let page = offers.site.submit(&form).assert_page(409, &form.action);
    assert_eq!(page.texts(".alert a"), ["Example Parts, example.com/1"]);

    // One key is one offer, for each of the forms.
    let edit = offers.edit_form(&second, &[("notes", "x")]);
    for form in [offers.new_form(&[("sku", "C3")]), edit] {
        offers.site.submit(&form).assert_leads_to(&offers.saved());
        let other = form.with(&[("notes", "other")]);
        let page = offers.site.submit(&other).assert_page(409, &other.action);
        let says = "this form was already saved with other values. Open the record to see it.";
        assert!(page.alert().contains(says));
        assert_eq!(page.texts(".alert a"), ["10k"]);
        assert_eq!(page.attribute(".alert a", "href"), offers.url(""));
        let again = page.form(FORM);
        for name in ["idempotency_key", "notes"] {
            assert_eq!(again.get(name), other.get(name));
        }
        // Still the same key, so still nothing is saved.
        offers.site.submit(&again).assert_page(409, &other.action);
    }
    let old = offers.new_form(&[("sku", "C5"), ("csrf", "old")]);
    let page = offers.site.submit(&old).assert_page(403, &old.action);
    assert!(page.alert().contains("Submit it again."));
    assert_eq!(page.form(FORM).get("sku"), "C5");
    assert_eq!(offers.stored().as_array().unwrap().len(), 4);
    let again = offers.site.submit(&page.form(FORM));
    again.assert_leads_to(&offers.saved());
    assert_eq!(offers.stored().as_array().unwrap().len(), 5);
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
        for (path, answer) in [
            (&path, site.get(&path)),
            (&remove.action, site.get(&remove.action)),
            (&path, site.submit(&edit)),
            (&remove.action, site.submit(&remove)),
        ] {
            let page = answer.assert_page(404, path);
            assert_eq!(page.texts("h1"), ["Offer not found"]);
        }
    }
    let nowhere = format!("/parts/{UNKNOWN}/offers");
    let mut add = offers.new_form(&[]);
    add.action.clone_from(&nowhere);
    let new = format!("{nowhere}/new");
    for (path, answer) in [(&new, site.get(&new)), (&nowhere, site.submit(&add))] {
        let page = answer.assert_page(404, path);
        assert_eq!(page.texts("h1"), ["Part not found"]);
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
        let page = offers.question(site.get(&path), 200, &offer);
        assert_eq!(
            page.texts(".sentence"),
            [
                "The offer and its prices are deleted, which cannot be undone. If a stock \
                 movement or a BOM line refers to the offer, it is kept as retired instead."
            ]
        );
        assert_eq!(page.texts(".button-danger"), ["Remove offer"]);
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
    let remove = offers.url(&format!("/offers/{offer}/remove"));
    let question = offers.question(site.get(&remove), 200, offer);
    assert_eq!(
        question.texts("h1"),
        ["Remove the offer “Example Parts, retired”?"]
    );
    site.submit(&page.form(FORM))
        .assert_leads_to(&offers.saved());
    assert_eq!(offers.stored()[0]["retired"], false);
    site.assert_consistent();
}

#[test]
fn a_removal_that_fails_asks_again() {
    let offers = Offers::new();
    let site = &offers.site;
    let (first, second) = (
        offers.add(json!({"sku": "C1"})),
        offers.add(json!({"sku": "C2"})),
    );
    let form = offers.remove_form(&first);
    let key = form.get("idempotency_key").to_owned();
    let old = form.with(&[("csrf", "old")]);
    let page = offers.question(site.submit(&old), 403, &first);
    assert!(page.alert().contains("Submit it again."));
    assert_eq!(offers.stored().as_array().unwrap().len(), 2);
    let again = page.form("main form");
    assert_eq!(again.get("idempotency_key"), key);
    let removed = offers.url("?notice=removed");
    site.submit(&again).assert_leads_to(&removed);

    let other = offers.remove_form(&second);
    let other = other.with(&[("idempotency_key", &key)]);
    let page = offers.question(site.submit(&other), 409, &second);
    let says = "this form was already saved with other values.";
    assert!(page.alert().contains(says));
    assert_eq!(page.attribute(".alert a", "href"), offers.url(""));
    assert_eq!(page.form("main form").get("idempotency_key"), key);
    assert_eq!(offers.stored().as_array().unwrap().len(), 1);
    site.assert_consistent();
}

#[test]
fn a_part_with_too_many_offers_says_so() {
    let offers = Offers::new();
    let site = &offers.site;
    let form = offers.new_form(&[("sku", "one more")]);
    let offer =
        |sku: i32| json!({"supplier": "Example Parts", "currency": "USD", "sku": sku.to_string()});
    let all: Vec<_> = (0..100).map(offer).collect();
    let full = site.add_part(json!({"name": "full", "offers": all}));
    let action = format!("/parts/{full}/offers");
    let form = Filled { action, ..form };
    let page = site.submit(&form).assert_page(422, &form.action);
    assert_eq!(page.invalid(), [""; 0]);
    assert!(page.alert().contains("at most 100"), "{}", page.alert());
    assert_eq!(page.form(FORM).get("sku"), "one more");
    site.assert_consistent();
}

/// Takes as long as a write waits for another one: 30 seconds.
#[test]
fn a_busy_store_gives_the_forms_back() {
    let offers = Offers::new();
    let offer = offers.add(json!({"notes": "old"}));
    let changes = [("sku", "C1"), ("notes", "kept")];
    let (add, edit) = (
        offers.new_form(&changes),
        offers.edit_form(&offer, &changes),
    );
    let remove = offers.remove_form(&offer);
    let before = offers.stored();
    let answers = while_busy(&offers.site, || {
        offers.submit_together(&[&add, &edit, &remove])
    });
    let [added, edited, removed]: [Answer; 3] = answers.try_into().unwrap();
    let pages = [
        (added.assert_page(503, &add.action), FORM, &add),
        (edited.assert_page(503, &edit.action), FORM, &edit),
        (offers.question(removed, 503, &offer), "main form", &remove),
    ];
    for (page, selector, sent) in &pages {
        let says = "the inventory is busy and nothing was saved. Submit the form again.";
        assert!(page.alert().contains(says));
        let again = page.form(selector);
        for (name, value) in &sent.fields {
            assert_eq!(again.get(name), value, "{name}");
        }
    }
    assert_eq!(offers.stored(), before);
    offers.site.assert_consistent();
}

#[test]
fn racing_forms_save_one_offer() {
    let offers = Offers::new();
    // The same form three times, and another one for the same listing.
    let (one, other) = (
        offers.new_form(&[("sku", "C1")]),
        offers.new_form(&[("sku", "C1")]),
    );
    for answer in offers.submit_together(&[&one, &one, &one, &other]) {
        answer.assert_leads_to(&offers.saved());
    }
    let stored = offers.stored();
    assert_eq!(stored.as_array().unwrap().len(), 1);
    let remove = offers.remove_form(stored[0]["id"].as_str().unwrap());
    for answer in offers.submit_together(&[&remove, &remove]) {
        answer.assert_leads_to(&offers.url("?notice=removed"));
    }
    assert_eq!(offers.stored(), Value::Null);
    offers.site.assert_consistent();
}

#[test]
fn the_offers_of_an_archived_part_are_only_shown() {
    let offers = Offers::new();
    let site = &offers.site;
    let prices =
        json!([{"min_qty": 1, "pack_price": "0.5"}, {"min_qty": 20, "pack_price": "0.21"}]);
    let more = json!({"sku": "C1", "url": "https://example.com/1", "pack_qty": 10,
        "prices": prices, "notes": "Reel.", "checked_at": "2026-12-24T10:00:00.000Z"});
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
    assert_eq!(page.texts(".breadcrumbs li"), ["Parts", "10k", "Offer"]);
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
            "Listing URL",
            "Currency",
            "Pack quantity",
            "Minimum order",
            "Price breaks",
            "Notes",
            "Last checked"
        ]
    );
    assert_eq!(
        page.texts("dd"),
        [
            "Example Parts",
            "C1",
            "Example Parts on example.com",
            "USD",
            "10\u{a0}pcs",
            "1\u{a0}pcs",
            "1\u{a0}pcs: 0.5\u{a0}USD\n20\u{a0}pcs: 0.21\u{a0}USD",
            "Reel.",
            "2026-12-24"
        ]
    );
    let link = "dd a[href='https://example.com/1']";
    assert_eq!(page.attribute(link, "rel"), "noopener noreferrer");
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
fn the_quantities_of_an_archived_offer_have_the_unit_of_the_part() {
    let site = Site::new();
    let part = site.add_part(json!({"stock_unit": "m"}));
    let prices = json!([{"min_qty": 20, "pack_price": "0.21"}]);
    let more = json!({"pack_qty": 10, "moq": 5, "prices": prices});
    let offer = site.add_offer(&part, more);
    site.output("part_archive", &json!({"part_id": part}));
    let path = format!("/parts/{part}/offers/{offer}");
    let page = Page {
        archived: true,
        ..Page::new(&path, "")
    };
    let page = site.get(&path).assert_page_with(200, page);
    assert_eq!(
        page.texts("dd"),
        [
            "Example Parts",
            "USD",
            "10\u{a0}m",
            "5\u{a0}m",
            "20\u{a0}m: 0.21\u{a0}USD"
        ]
    );
    site.assert_consistent();
}

#[test]
fn an_offer_that_is_removed_meanwhile_is_not_added_again() {
    let offers = Offers::new();
    let offer = offers.add(json!({}));
    let form = offers.edit_form(&offer, &[("notes", "late")]);
    let removed = offers
        .site
        .output("offer_remove", &json!({"offer_id": offer}));
    assert_eq!(removed["outcome"], "removed");
    let page = offers.site.submit(&form).assert_page(404, &form.action);
    assert_eq!(page.texts("h1"), ["Offer not found"]);
    assert_eq!(offers.stored(), Value::Null);
    offers.site.assert_consistent();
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
        "moq",
        "prices",
        "notes",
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
    let list = offers.url("/offers");
    site.get(&list).assert_page(405, &list);
    site.output("part_archive", &json!({"part_id": offers.part}));
    let page = Page {
        archived: true,
        ..hostile(&path)
    };
    site.get(&path).assert_page_with(200, page);
    site.assert_consistent();
}

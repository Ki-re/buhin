#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use buhin_core::Buhin;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::{Value, json};

use common::{add_part, add_project, call, fails, keyed, number, rejects, sql};

const UNKNOWN: &str = "0193f1c0-0000-7000-8000-000000000001";
const OFFERS: &str = "SELECT count(*) FROM offers";
const SUPPLIERS: &str = "SELECT count(*) FROM suppliers";
const PRICES: &str = "SELECT count(*) FROM price_breaks";
/// A time before every test, to see whether a column is written.
const PAST: &str = "2020-01-01T00:00:00.000Z";

/// The least that names a new offer of `part`, with the fields of `more` over it.
fn offer(part: &str, more: Value) -> Value {
    let mut input = json!({"part_id": part, "supplier": "LCSC", "currency": "USD"});
    let fields = input.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    input
}

#[track_caller]
fn set(buhin: &Buhin, part: &str, more: Value) -> Value {
    call(buhin, "offer_set", offer(part, more)).unwrap()
}

/// Sets an offer and returns its id.
#[track_caller]
fn add(buhin: &Buhin, part: &str, more: Value) -> String {
    let output = set(buhin, part, more);
    assert_eq!(output["created"], true, "{output}");
    output["offer"]["id"].as_str().unwrap().to_owned()
}

fn remove(buhin: &Buhin, offer: &str) -> Value {
    call(buhin, "offer_remove", json!({"offer_id": offer})).unwrap()
}

fn part_of(buhin: &Buhin, part: &str) -> Value {
    call(buhin, "part_get", json!({"part_id": part})).unwrap()["part"].take()
}

/// The offers on the part, `null` when there are none.
fn offers_of(buhin: &Buhin, part: &str) -> Value {
    part_of(buhin, part)["offers"].take()
}

/// Records a purchase from the offer.
fn buy(buhin: &Buhin, part: &str, offer: &str) {
    let input = json!({
        "part_id": part, "quantity": 1, "reason": "purchase", "offer_id": offer,
    });
    call(buhin, "stock_add", input).unwrap();
}

#[test]
fn the_same_listing_is_one_offer() {
    let home = TestHome::new();
    let buhin = home.open();
    let url = "https://www.example.com/item/7/?utm_source=mail&id=3#reviews";
    for (first, again) in [
        (json!({"sku": "C1 a"}), json!({"sku": " c1A"})),
        // The SKU decides, whatever the URL.
        (
            json!({"sku": "C2", "url": url}),
            json!({"sku": "C2", "url": "https://example.com/2"}),
        ),
        (
            json!({"url": url}),
            json!({"url": "http://EXAMPLE.com/item/7?id=3"}),
        ),
        // A SKU that says nothing leaves it to the URL.
        (json!({"url": url, "sku": " "}), json!({"url": url})),
        (json!({"url": url, "sku": "n/a"}), json!({"url": url})),
        (json!({}), json!({"supplier": " lcsc "})),
    ] {
        let part = add_part(&buhin, &format!("{first}"), 0);
        let created = set(&buhin, &part, first.clone());
        assert_eq!(created["created"], true, "{first}");
        if first["sku"] == " " {
            assert_eq!(created["offer"].get("sku"), None);
        }
        for input in [first, again] {
            let updated = set(&buhin, &part, input.clone());
            assert_eq!(updated["created"], false, "{input}");
            assert_eq!(updated["offer"]["id"], created["offer"]["id"], "{input}");
        }
        assert_eq!(offers_of(&buhin, &part).as_array().unwrap().len(), 1);
    }
    assert_store_consistent(home.home());
}

#[test]
fn different_listings_are_different_offers() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let listings = [
        json!({}),
        json!({"url": "https://example.com/1"}),
        json!({"url": "https://example.com/2"}),
        json!({"sku": "C1"}),
        json!({"sku": "C2"}),
        json!({"sku": "C1", "supplier": "Mouser"}),
    ];
    let ids: Vec<String> = listings
        .iter()
        .map(|more| add(&buhin, &part, more.clone()))
        .collect();
    assert_eq!(
        offers_of(&buhin, &part).as_array().unwrap().len(),
        ids.len()
    );
    // Another part has offers of its own.
    add(&buhin, &add_part(&buhin, "b", 0), json!({"sku": "C1"}));
    assert_store_consistent(home.home());
}

#[test]
fn the_output_is_the_offer_as_the_part_shows_it() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let output = set(
        &buhin,
        &part,
        json!({
            "sku": "C1", "url": "https://example.com/1", "pack_qty": 3, "moq": 6,
            "prices": [
                {"min_qty": 300, "unit_price": "2"}, {"min_qty": 3, "pack_price": "7.00"},
            ],
            "notes": "reel", "checked_at": "2026-12-24T12:00:00+02:00",
        }),
    );
    assert_eq!(
        output,
        json!({
            "part_id": part, "created": true,
            "offer": {
                "id": output["offer"]["id"], "supplier": "LCSC", "sku": "C1",
                "url": "https://example.com/1", "currency": "USD", "pack_qty": 3, "moq": 6,
                "prices": [
                    {"min_qty": 3, "pack_price": "7", "unit_price": "2.333333"},
                    {"min_qty": 300, "pack_price": "6", "unit_price": "2"},
                ],
                "notes": "reel", "checked_at": "2026-12-24T10:00:00.000Z", "retired": false,
            },
        })
    );
    assert_eq!(offers_of(&buhin, &part), json!([output["offer"]]));
    assert_store_consistent(home.home());
}

#[test]
fn what_is_not_sent_is_reset() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let id = add(
        &buhin,
        &part,
        json!({
            "sku": "C1", "url": "https://example.com/1", "pack_qty": 10, "moq": 20,
            "prices": [{"min_qty": 1, "pack_price": 1}, {"min_qty": 100, "pack_price": 0.5}],
            "notes": "n", "checked_at": "2026-12-24T10:00:00Z",
        }),
    );
    let output = set(
        &buhin,
        &part,
        json!({"sku": "C1", "prices": [{"min_qty": 5, "pack_price": "2"}]}),
    );
    let prices = json!([{"min_qty": 5, "pack_price": "2", "unit_price": "2"}]);
    let expected = json!({
        "id": id, "supplier": "LCSC", "sku": "C1", "currency": "USD", "pack_qty": 1, "moq": 1,
        "prices": prices, "retired": false,
    });
    assert_eq!(output["offer"], expected);
    set(&buhin, &part, json!({"sku": "C1"}));
    assert_eq!(number(&home, PRICES), 0);
    assert_store_consistent(home.home());
}

#[test]
fn an_offer_is_changed_by_its_id() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let id = add(&buhin, &part, json!({"sku": "C1"}));
    // Its creation breaks price ties, so a change must keep it.
    sql(
        &home,
        &format!("UPDATE offers SET created_at = '{PAST}', updated_at = '{PAST}'"),
    );
    let input = json!({
        "part_id": part, "offer_id": id, "currency": "EUR", "url": "https://example.com/2",
    });
    let output = call(&buhin, "offer_set", input).unwrap();
    assert_eq!(output["created"], false);
    assert_eq!(
        output["offer"],
        json!({
            "id": id, "supplier": "LCSC", "url": "https://example.com/2", "currency": "EUR",
            "pack_qty": 1, "moq": 1, "retired": false,
        })
    );
    let query = format!(
        "SELECT created_at = '{PAST}' AND updated_at > '{PAST}' AND sku_key IS NULL FROM offers"
    );
    assert_eq!(number(&home, &query), 1);

    let output = set(
        &buhin,
        &part,
        json!({"offer_id": id, "supplier": "Mouser", "sku": "M1"}),
    );
    assert_eq!(output["offer"]["id"], json!(id));
    assert_eq!(output["offer"]["supplier"], "Mouser");
    // Its identity is the new one.
    assert_eq!(
        set(&buhin, &part, json!({"supplier": "mouser", "sku": "m1"}))["offer"]["id"],
        json!(id)
    );
    assert_eq!(number(&home, OFFERS), 1);
    assert_store_consistent(home.home());
}

#[test]
fn pack_and_unit_prices_store_the_same_amount() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    for price in [
        json!({"min_qty": 100, "pack_price": "0.21"}),
        json!({"min_qty": 100, "unit_price": "0.0021"}),
        json!({"min_qty": 100, "unit_price": 0.0021, "pack_price": null}),
    ] {
        let output = set(&buhin, &part, json!({"pack_qty": 100, "prices": [price]}));
        assert_eq!(
            output["offer"]["prices"],
            json!([{"min_qty": 100, "pack_price": "0.21", "unit_price": "0.0021"}])
        );
    }
    // The largest amount.
    let price = json!({"min_qty": 1, "unit_price": "500000000"});
    let output = set(&buhin, &part, json!({"pack_qty": 2, "prices": [price]}));
    assert_eq!(output["offer"]["prices"][0]["pack_price"], "1000000000");
    assert_store_consistent(home.home());
}

#[test]
fn offer_set_rejects_what_breaks_a_rule() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let price = |more: Value| {
        let mut price = json!({"min_qty": 1});
        let fields = price.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        price
    };
    let break_at = |min_qty: i64| json!({"min_qty": min_qty, "pack_price": "1"});
    for (field, more) in [
        ("part_id", json!({"part_id": "1"})),
        ("offer_id", json!({"offer_id": "1"})),
        ("supplier", json!({"supplier": null})),
        ("supplier", json!({"supplier": " "})),
        ("supplier", json!({"supplier": "a".repeat(201)})),
        ("supplier", json!({"supplier": "a\nb"})),
        ("sku", json!({"sku": "a".repeat(201)})),
        ("sku", json!({"sku": "a\tb"})),
        ("url", json!({"url": ""})),
        ("url", json!({"url": "ftp://example.com"})),
        ("url", json!({"url": "https://user@example.com/1"})),
        ("currency", json!({"currency": null})),
        ("currency", json!({"currency": "usd"})),
        ("currency", json!({"currency": "EURO"})),
        ("pack_qty", json!({"pack_qty": 0})),
        ("pack_qty", json!({"pack_qty": 1_000_000_001})),
        // The pack is at fault, not the price computed with it.
        (
            "pack_qty",
            json!({"pack_qty": -1, "prices": [price(json!({"unit_price": "1"}))]}),
        ),
        ("moq", json!({"moq": 0})),
        ("moq", json!({"moq": 1_000_000_001})),
        ("notes", json!({"notes": "a".repeat(10_001)})),
        ("checked_at", json!({"checked_at": "yesterday"})),
        ("prices", json!({"prices": vec![break_at(1); 51]})),
        ("prices[0]", json!({"prices": [price(json!({}))]})),
        (
            "prices[1]",
            json!({"prices": [
                break_at(2), price(json!({"pack_price": "1", "unit_price": "1"})),
            ]}),
        ),
        (
            "prices[0].min_qty",
            json!({"prices": [{"pack_price": "1"}]}),
        ),
        ("prices[0].min_qty", json!({"prices": [break_at(0)]})),
        (
            "prices[0].min_qty",
            json!({"prices": [break_at(1_000_000_001)]}),
        ),
        (
            "prices[2].min_qty",
            json!({"prices": [break_at(5), break_at(1), break_at(5)]}),
        ),
        (
            "prices[0].pack_price",
            json!({"prices": [price(json!({"pack_price": "-1"}))]}),
        ),
        (
            "prices[0].pack_price",
            json!({"prices": [price(json!({"pack_price": "1000000000.000001"}))]}),
        ),
        (
            "prices[0].unit_price",
            json!({"prices": [price(json!({"unit_price": "0.0000001"}))]}),
        ),
        // Too much for one pack, and more than 64 bits hold.
        (
            "prices[0].unit_price",
            json!({"pack_qty": 2, "prices": [price(json!({"unit_price": "500000000.000001"}))]}),
        ),
        (
            "prices[0].unit_price",
            json!({
                "pack_qty": 1_000_000_000, "prices": [price(json!({"unit_price": "1000000000"}))],
            }),
        ),
    ] {
        rejects(&buhin, "offer_set", offer(&part, more), field);
    }
    assert_eq!(number(&home, OFFERS), 0);
    assert_eq!(number(&home, SUPPLIERS), 0);

    let fifty: Vec<Value> = (1..=50).map(break_at).collect();
    set(&buhin, &part, json!({"prices": fifty}));
    assert_eq!(number(&home, PRICES), 50);
    assert_store_consistent(home.home());
}

#[test]
fn a_bad_price_is_told_what_to_send() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    for price in [
        json!({"min_qty": 1}),
        json!({"min_qty": 1, "pack_price": "1", "unit_price": "1"}),
    ] {
        let input = offer(&part, json!({"prices": [price]}));
        let error = fails(&buhin, "offer_set", input, "invalid_input");
        assert!(error.message().contains("exactly one of"), "{error}");
        assert!(error.hint().unwrap().contains("Send `pack_price`"));
    }
    let price = json!({"min_qty": 1, "unit_price": "1000000000"});
    let input = offer(&part, json!({"pack_qty": 2, "prices": [price]}));
    let error = fails(&buhin, "offer_set", input, "invalid_input");
    assert!(error.message().contains("at most 1000000000"), "{error}");
    assert_store_consistent(home.home());
}

#[test]
fn a_part_has_at_most_100_offers_with_the_retired_ones() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let first = add(&buhin, &part, json!({"sku": "0"}));
    buy(&buhin, &part, &first);
    assert_eq!(remove(&buhin, &first)["outcome"], "retired");
    for sku in 1..100 {
        add(&buhin, &part, json!({"sku": sku.to_string()}));
    }
    let one_more = offer(&part, json!({"supplier": "Mouser"}));
    rejects(&buhin, "offer_set", one_more, "part_id");
    assert_eq!(number(&home, SUPPLIERS), 1);
    assert_eq!(set(&buhin, &part, json!({"sku": "99"}))["created"], false);
    assert_eq!(set(&buhin, &part, json!({"sku": "0"}))["created"], false);
    assert_eq!(number(&home, OFFERS), 100);
    assert_store_consistent(home.home());
}

#[test]
fn unknown_records_and_offers_of_other_parts_are_errors() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let other = add(&buhin, &add_part(&buhin, "b", 0), json!({}));
    for (op, kind, input) in [
        ("offer_set", "part", offer(UNKNOWN, json!({}))),
        // Before the values are looked at.
        ("offer_set", "part", offer(UNKNOWN, json!({"moq": 0}))),
        (
            "offer_set",
            "offer",
            offer(&part, json!({"offer_id": UNKNOWN})),
        ),
        ("offer_remove", "offer", json!({"offer_id": UNKNOWN})),
    ] {
        let error = fails(&buhin, op, input, "not_found");
        assert_eq!(error.details()["kind"], kind);
    }
    let input = offer(&part, json!({"offer_id": other}));
    rejects(&buhin, "offer_set", input, "offer_id");
    rejects(&buhin, "offer_remove", json!({"offer_id": "1"}), "offer_id");
    assert_eq!(offers_of(&buhin, &part), Value::Null);
    assert_store_consistent(home.home());
}

#[test]
fn an_offer_cannot_take_the_identity_of_another() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let active = add(&buhin, &part, json!({"sku": "C1"}));
    let retired = add(&buhin, &part, json!({"url": "https://example.com/1"}));
    buy(&buhin, &part, &retired);
    remove(&buhin, &retired);
    let changed = add(&buhin, &part, json!({"supplier": "Mouser", "sku": "M1"}));
    let before = offers_of(&buhin, &part);
    for (taken, more) in [
        (&active, json!({"sku": "c1"})),
        (&retired, json!({"url": "https://www.example.com/1/"})),
    ] {
        let mut input = offer(&part, more);
        input["offer_id"] = json!(changed);
        let error = fails(&buhin, "offer_set", input, "conflict");
        assert_eq!(error.details()["reason"], "unique_key");
        let existing = before.as_array().unwrap().iter();
        let existing = existing.clone().find(|offer| offer["id"] == **taken);
        assert_eq!(Some(&error.details()["existing"]), existing);
        assert!(error.hint().is_some());
    }
    assert_eq!(offers_of(&buhin, &part), before);
    assert_store_consistent(home.home());
}

#[test]
fn the_keys_that_find_duplicates_are_normalized() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let keys = format!("{OFFERS} WHERE sku_key = 'C1A' AND url_key = 'example.com/Item/7?id=3'");
    let listing = json!({
        "sku": " c1 a", "url": "https://www.example.com/Item/7/?utm_source=mail&id=3#reviews",
    });
    let id = add(&buhin, &part, listing.clone());
    assert_eq!(number(&home, &keys), 1);
    // A change writes them too.
    set(&buhin, &part, json!({"offer_id": id}));
    assert_eq!(number(&home, &keys), 0);
    let mut change = listing;
    change["offer_id"] = json!(id);
    set(&buhin, &part, change);
    assert_eq!(number(&home, &keys), 1);
    assert_store_consistent(home.home());
}

#[test]
fn the_offers_of_an_archived_part_do_not_change() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let active = add(&buhin, &part, json!({"sku": "C1"}));
    let retired = add(&buhin, &part, json!({"sku": "C2"}));
    buy(&buhin, &part, &retired);
    remove(&buhin, &retired);
    sql(&home, "UPDATE parts SET archived_at = created_at");
    let before = offers_of(&buhin, &part);
    for (op, input) in [
        ("offer_set", offer(&part, json!({"supplier": "Mouser"}))),
        (
            "offer_set",
            offer(&part, json!({"sku": "C1", "notes": "n"})),
        ),
        ("offer_set", offer(&part, json!({"offer_id": retired}))),
        ("offer_remove", json!({"offer_id": active})),
        ("offer_remove", json!({"offer_id": retired})),
    ] {
        let error = fails(&buhin, op, input, "conflict");
        assert_eq!(error.details()["reason"], "archived");
    }
    assert_eq!(offers_of(&buhin, &part), before);
    assert_eq!(number(&home, SUPPLIERS), 1);
    assert_store_consistent(home.home());
}

#[test]
fn the_part_itself_does_not_change() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    sql(&home, &format!("UPDATE parts SET updated_at = '{PAST}'"));
    let id = add(&buhin, &part, json!({}));
    remove(&buhin, &id);
    let part = part_of(&buhin, &part);
    assert_eq!(
        (&part["revision"], &part["updated_at"]),
        (&json!(1), &json!(PAST))
    );
    assert_store_consistent(home.home());
}

#[test]
fn suppliers_and_skus_are_searchable() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let hits = "SELECT count(*) FROM parts_fts WHERE parts_fts MATCH '\"LCSC\" AND \"C1234\"'";
    let id = add(&buhin, &part, json!({"sku": "C1234"}));
    assert_eq!(number(&home, hits), 1);
    remove(&buhin, &id);
    assert_eq!(number(&home, hits), 0);
    assert_store_consistent(home.home());
}

#[test]
fn an_offer_nothing_refers_to_is_deleted() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let id = add(
        &buhin,
        &part,
        json!({"prices": [{"min_qty": 1, "pack_price": "1"}]}),
    );
    assert_eq!(
        remove(&buhin, &id),
        json!({"offer_id": id, "part_id": part, "outcome": "removed"})
    );
    assert_eq!(offers_of(&buhin, &part), Value::Null);
    assert_eq!(number(&home, PRICES), 0);
    fails(&buhin, "offer_remove", json!({"offer_id": id}), "not_found");
    assert_store_consistent(home.home());
}

#[test]
fn an_offer_is_removed_from_the_given_part_only() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let other = add_part(&buhin, "b", 0);
    let id = add(&buhin, &part, json!({"sku": "C1"}));
    for wrong in [&other, UNKNOWN] {
        let input = json!({"offer_id": id, "part_id": wrong});
        let error = fails(&buhin, "offer_remove", input, "not_found");
        assert_eq!(error.details()["kind"], "offer");
        assert_eq!(error.details()["id"], json!(id));
    }
    assert_eq!(number(&home, OFFERS), 1);
    let input = json!({"offer_id": id, "part_id": part});
    let remove = || buhin.call("offer_remove", input.clone(), &keyed("k"));
    let mut first = remove().unwrap();
    assert_eq!(first["outcome"], "removed");
    assert_eq!(number(&home, OFFERS), 0);
    first["replayed"] = json!(true);
    assert_eq!(remove().unwrap(), first);
    assert_store_consistent(home.home());
}

#[test]
fn an_offer_something_refers_to_is_retired() {
    let home = TestHome::new();
    let buhin = home.open();
    let project = add_project(&buhin, "lamp")["id"].take();
    let project = project.as_str().unwrap();
    for by_movement in [true, false] {
        let part = add_part(&buhin, &format!("part {by_movement}"), 0);
        let prices = json!([{"min_qty": 1, "pack_price": "1"}]);
        let id = add(&buhin, &part, json!({"sku": "C1", "prices": prices}));
        if by_movement {
            buy(&buhin, &part, &id);
        } else {
            sql(
                &home,
                &format!(
                    "INSERT INTO bom_lines (project_id, part_id, quantity, offer_id, created_at,
                       updated_at)
                     VALUES ('{project}', '{part}', 1, '{id}', '{PAST}', '{PAST}')"
                ),
            );
        }
        let retired = json!({"offer_id": id, "part_id": part, "outcome": "retired"});
        assert_eq!(remove(&buhin, &id), retired);
        let offers = offers_of(&buhin, &part);
        assert_eq!(offers[0]["retired"], true);
        assert_eq!(offers[0]["prices"][0]["pack_price"], "1");

        // Removing it again leaves it as it is.
        sql(
            &home,
            &format!("UPDATE offers SET retired_at = '{PAST}', updated_at = '{PAST}'"),
        );
        assert_eq!(remove(&buhin, &id), retired);
        let touched = format!("{OFFERS} WHERE retired_at <> '{PAST}' OR updated_at <> '{PAST}'");
        assert_eq!(number(&home, &touched), 0);

        // Setting it makes it active again, by its identity and by its id.
        for more in [json!({"sku": "C1"}), json!({"offer_id": id})] {
            sql(&home, &format!("UPDATE offers SET retired_at = '{PAST}'"));
            let output = set(&buhin, &part, more);
            assert_eq!(output["created"], false);
            assert_eq!(output["offer"]["id"], json!(id));
            assert_eq!(output["offer"]["retired"], false);
        }
    }
    assert_store_consistent(home.home());
}

/// The SKUs of the offers on the part, in their order.
fn skus(buhin: &Buhin, part: &str) -> Vec<String> {
    let offers = offers_of(buhin, part);
    let skus = offers.as_array().unwrap().iter().map(|offer| &offer["sku"]);
    skus.map(|sku| sku.as_str().unwrap().to_owned()).collect()
}

#[test]
fn retired_offers_come_last() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let ids = ["C5", "C4", "C3", "C2", "C1"].map(|sku| add(&buhin, &part, json!({"sku": sku})));
    // The time of creation decides, not the id or the time of retiring.
    let older = format!("UPDATE offers SET created_at = '{PAST}' WHERE sku IN ('C1', 'C3')");
    sql(&home, &older);
    for id in [&ids[0], &ids[2]] {
        buy(&buhin, &part, id);
        assert_eq!(remove(&buhin, id)["outcome"], "retired");
    }
    assert_eq!(skus(&buhin, &part), ["C1", "C4", "C2", "C3", "C5"]);
    assert_store_consistent(home.home());
}

#[test]
fn an_offer_that_is_active_again_is_back_at_its_place() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let ids = ["C3", "C2", "C1"].map(|sku| add(&buhin, &part, json!({"sku": sku})));
    buy(&buhin, &part, &ids[1]);
    assert_eq!(remove(&buhin, &ids[1])["outcome"], "retired");
    assert_eq!(skus(&buhin, &part), ["C3", "C1", "C2"]);
    set(&buhin, &part, json!({"sku": "C2"}));
    assert_eq!(skus(&buhin, &part), ["C3", "C2", "C1"]);
    assert_store_consistent(home.home());
}

#[test]
fn the_best_price_per_currency_follows_the_offers() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({
        "name": "a", "category": "ic", "manufacturer": "Acme", "mpn": "X1",
    });
    let output = call(&buhin, "part_create", input.clone()).unwrap();
    let part = output["part"]["id"].as_str().unwrap();
    // The error about the unique key has the summary of the part.
    let best_prices = || {
        let error = fails(&buhin, "part_create", input.clone(), "conflict");
        error.details()["existing"]["best_prices"].clone()
    };
    set(&buhin, part, json!({"supplier": "Unpriced"}));
    assert_eq!(best_prices(), Value::Null);
    for (supplier, currency, prices) in [
        ("LCSC", "USD", json!([{"min_qty": 1, "pack_price": "3"}])),
        // The lower price of a larger order does not count.
        (
            "Mouser",
            "USD",
            json!([{"min_qty": 1, "pack_price": "9"}, {"min_qty": 100, "pack_price": "1"}]),
        ),
        ("Farnell", "EUR", json!([{"min_qty": 1, "unit_price": "2"}])),
    ] {
        let more = json!({
            "supplier": supplier, "currency": currency, "pack_qty": 10, "prices": prices,
        });
        set(&buhin, part, more);
    }
    let euro = json!({"unit_price": "2", "currency": "EUR", "supplier": "Farnell"});
    assert_eq!(
        best_prices(),
        json!([euro, {"unit_price": "0.3", "currency": "USD", "supplier": "LCSC"}])
    );
    let offers = offers_of(&buhin, part);
    let lcsc = offers.as_array().unwrap().iter();
    let lcsc = lcsc.clone().find(|offer| offer["supplier"] == "LCSC");
    let lcsc = lcsc.unwrap()["id"].as_str().unwrap();
    buy(&buhin, part, lcsc);
    assert_eq!(remove(&buhin, lcsc)["outcome"], "retired");
    assert_eq!(
        best_prices(),
        json!([euro, {"unit_price": "0.9", "currency": "USD", "supplier": "Mouser"}])
    );
    assert_store_consistent(home.home());
}

#[test]
fn offers_given_with_a_part_keep_their_order() {
    let home = TestHome::new();
    let buhin = home.open();
    let suppliers: Vec<_> = (0..20).map(|i| format!("Shop {}", i * 7 % 20)).collect();
    let offers: Vec<_> = suppliers
        .iter()
        .map(|supplier| json!({"supplier": supplier, "currency": "USD"}))
        .collect();
    let input = json!({"name": "a", "category": "other", "offers": offers});
    let first = buhin
        .call("part_create", input.clone(), &keyed("k"))
        .unwrap();
    let again = buhin.call("part_create", input, &keyed("k")).unwrap();
    assert_eq!(again["replayed"], true);
    let stored = part_of(&buhin, first["part"]["id"].as_str().unwrap());
    for part in [&first["part"], &again["part"], &stored] {
        let listed: Vec<_> = part["offers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|offer| offer["supplier"].as_str().unwrap())
            .collect();
        assert_eq!(listed, suppliers);
    }
    assert_store_consistent(home.home());
}

#[test]
fn a_key_repeats_the_first_answer() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let replays = |op: &str, input: &Value, other: Value| {
        let mut first = buhin.call(op, input.clone(), &keyed("k")).unwrap();
        first["replayed"] = json!(true);
        assert_eq!(buhin.call(op, input.clone(), &keyed("k")).unwrap(), first);
        let error = buhin.call(op, other, &keyed("k")).unwrap_err();
        assert_eq!(error.code().as_str(), "idempotency_conflict");
        first
    };
    let input = offer(&part, json!({"sku": "C1"}));
    let other = offer(&part, json!({"sku": "C2"}));
    let output = replays("offer_set", &input, other);
    assert_eq!(output["created"], true);
    assert_eq!(number(&home, OFFERS), 1);
    // The replay answers although the offer is gone.
    let input = json!({"offer_id": output["offer"]["id"]});
    let output = replays("offer_remove", &input, json!({"offer_id": UNKNOWN}));
    assert_eq!(output["outcome"], "removed");
    assert_store_consistent(home.home());
}

#[test]
fn suppliers_are_created_by_their_first_use() {
    let home = TestHome::new();
    let buhin = home.open();
    let list = || call(&buhin, "supplier_list", json!({})).unwrap();
    assert_eq!(list(), json!({"items": [], "total": 0}));
    let (a, b) = (add_part(&buhin, "a", 0), add_part(&buhin, "b", 0));
    let first = add(&buhin, &a, json!({"supplier": "Mouser  Inc"}));
    let second = add(&buhin, &b, json!({"supplier": " mouser inc "}));
    let expected = |offers: i64| {
        let output = list();
        let id = &output["items"][0]["id"];
        let item = json!({"id": id, "name": "Mouser  Inc", "offers": offers});
        assert_eq!(output, json!({"items": [item], "total": 1}));
    };
    expected(2);
    buy(&buhin, &a, &first);
    remove(&buhin, &first);
    expected(1);
    remove(&buhin, &second);
    expected(0);
    assert_store_consistent(home.home());
}

#[test]
fn suppliers_are_listed_by_name_in_pages() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    for supplier in ["Beta", "alpha_1", "100% parts", "Älpha", "ALPHA 2"] {
        add(&buhin, &part, json!({"supplier": supplier}));
    }
    for (input, total, names) in [
        (
            json!({}),
            5,
            &["100% parts", "ALPHA 2", "alpha_1", "Beta", "Älpha"][..],
        ),
        (json!({"limit": 2}), 5, &["100% parts", "ALPHA 2"]),
        (json!({"limit": 2, "offset": 3}), 5, &["Beta", "Älpha"]),
        (json!({"offset": 5}), 5, &[]),
        (
            json!({"query": "ALPHA", "limit": 1, "offset": 1}),
            2,
            &["alpha_1"],
        ),
        (json!({"query": " äLPHA"}), 1, &["Älpha"]),
        (json!({"query": "%"}), 1, &["100% parts"]),
        (json!({"query": "_"}), 1, &["alpha_1"]),
        (json!({"query": "", "limit": 1}), 5, &["100% parts"]),
        (json!({"query": "  ", "limit": 500}), 5, {
            &["100% parts", "ALPHA 2", "alpha_1", "Beta", "Älpha"]
        }),
        (json!({"query": "gamma"}), 0, &[]),
    ] {
        let output = call(&buhin, "supplier_list", input.clone()).unwrap();
        let items = output["items"].as_array().unwrap().iter();
        let found: Vec<&str> = items.map(|item| item["name"].as_str().unwrap()).collect();
        assert_eq!(found, names, "{input}");
        assert_eq!(output["total"], total, "{input}");
    }
    for (field, input) in [
        ("limit", json!({"limit": -1})),
        ("limit", json!({"limit": 0})),
        ("limit", json!({"limit": 501})),
        ("offset", json!({"offset": -1})),
        ("query", json!({"query": "a".repeat(201)})),
    ] {
        rejects(&buhin, "supplier_list", input, field);
    }
    assert_store_consistent(home.home());
}

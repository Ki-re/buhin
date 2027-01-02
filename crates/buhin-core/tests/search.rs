#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use buhin_core::Buhin;
use buhin_core::home;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::{Map, Value, json};

use common::{add_part, call, fails, keyed, new_request, number, rejects, sql};

/// Creates a part of category `other` with the fields of `more` over it, and returns its id.
#[track_caller]
fn add(buhin: &Buhin, name: &str, more: Value) -> String {
    let mut input = json!({"name": name, "category": "other", "allow_duplicate": true});
    let fields = input.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    let output = call(buhin, "part_create", input).unwrap();
    output["part"]["id"].as_str().unwrap().to_owned()
}

/// An offer in USD with the fields of `more` over it.
fn offer(supplier: &str, more: Value) -> Value {
    let mut offer = json!({"supplier": supplier, "currency": "USD"});
    let fields = offer.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    offer
}

#[track_caller]
fn search(buhin: &Buhin, input: Value) -> Value {
    call(buhin, "part_search", input).unwrap()
}

/// The names of the parts on the page, in order.
#[track_caller]
fn names(buhin: &Buhin, input: Value) -> Vec<String> {
    let output = search(buhin, input);
    let items = output["items"].as_array().unwrap().iter();
    items
        .map(|item| item["name"].as_str().unwrap().to_owned())
        .collect()
}

/// Checks the names that each input finds.
#[track_caller]
fn finds(buhin: &Buhin, cases: &[(Value, &[&str])]) {
    for (input, expected) in cases {
        assert_eq!(names(buhin, input.clone()), *expected, "{input}");
    }
}

fn total(buhin: &Buhin, input: Value) -> i64 {
    search(buhin, input)["total"].as_i64().unwrap()
}

/// Buys from the only offer of the part and removes it, which retires it.
fn retire_offer(buhin: &Buhin, part: &str) {
    let stored = call(buhin, "part_get", json!({"part_id": part})).unwrap();
    let offer = &stored["part"]["offers"][0]["id"];
    let input = json!({
        "part_id": part, "quantity": 1, "reason": "purchase", "offer_id": offer,
    });
    call(buhin, "stock_add", input).unwrap();
    let removed = call(buhin, "offer_remove", json!({"offer_id": offer})).unwrap();
    assert_eq!(removed["outcome"], "retired");
}

#[test]
fn any_term_matches_and_more_terms_come_first() {
    let home = TestHome::new();
    let buhin = home.open();
    add(&buhin, "ceramic plate", json!({}));
    add(&buhin, "capacitor", json!({"notes": "ceramic, 5V"}));
    add(&buhin, "ceramic", json!({"tags": ["capacitor"]}));
    add(&buhin, "resistor", json!({}));
    finds(
        &buhin,
        &[
            (json!({"query": "resistor diode"}), &["resistor"]),
            (json!({"query": "diode"}), &[]),
        ],
    );
    let found = names(&buhin, json!({"query": "5V ceramic capacitor"}));
    assert_eq!(found, ["capacitor", "ceramic", "ceramic plate"]);
    assert_store_consistent(home.home());
}

#[test]
fn terms_match_inside_words_and_short_ones_too() {
    let home = TestHome::new();
    let buhin = home.open();
    add(&buhin, "regulator", json!({"mpn": "AMS1117-3.3"}));
    add(&buhin, "converter 5V", json!({}));
    add(&buhin, "screw M3x10", json!({"category": "mechanical"}));
    add(&buhin, "pull-up", json!({"params": {"resistance": "1k"}}));
    add(&buhin, "Widerstände", json!({"notes": "部品 箱"}));
    finds(
        &buhin,
        &[
            (json!({"query": "gulat"}), &["regulator"]),
            (json!({"query": "s1117"}), &["regulator"]),
            (json!({"query": "5v"}), &["converter 5V"]),
            (json!({"query": "M3"}), &["screw M3x10"]),
            (
                json!({"query": "1 k"}),
                &["pull-up", "regulator", "screw M3x10"],
            ),
            (json!({"query": "kΩ"}), &["pull-up"]),
            (json!({"query": "mechan"}), &["screw M3x10"]),
            (json!({"query": "STÄNDE"}), &["Widerstände"]),
            (json!({"query": "部品"}), &["Widerstände"]),
        ],
    );
    assert_store_consistent(home.home());
}

#[test]
fn short_terms_are_told_apart_as_they_are_matched() {
    let home = TestHome::new();
    let buhin = home.open();
    add(&buhin, "ω", json!({}));
    finds(
        &buhin,
        &[
            (json!({"query": "Ω ω"}), &["ω"]),
            (json!({"query": "ω Ω"}), &["ω"]),
            (json!({"query": "Ω"}), &[]),
        ],
    );

    let mut terms: Vec<String> = (1..=19).map(|number| format!("a{number}")).collect();
    terms.push("ab AB".to_owned());
    search(&buhin, json!({"query": terms.join(" ")}));
    terms.push("ac".to_owned());
    let input = json!({"query": terms.join(" ")});
    rejects(&buhin, "part_search", input, "query");
    assert_store_consistent(home.home());
}

#[test]
fn a_nul_hides_nothing_after_it() {
    let home = TestHome::new();
    let buhin = home.open();
    add(&buhin, "a", json!({"notes": "x\0y", "mpn": "QZ9"}));
    add(&buhin, "b", json!({"description": "x\0y", "mpn": "QK9"}));
    finds(
        &buhin,
        &[
            (json!({"query": "qz"}), &["a"]),
            (json!({"query": "qk"}), &["b"]),
        ],
    );
    assert_store_consistent(home.home());
}

#[test]
fn operators_and_wildcards_are_plain_text() {
    let home = TestHome::new();
    let buhin = home.open();
    add(&buhin, "100% a_b", json!({}));
    add(&buhin, "c\\d \"quoted\"", json!({}));
    add(&buhin, "it's (new) x*y", json!({}));
    add(&buhin, "SAND ORB KNOT NEARBY", json!({}));
    add(&buhin, "zzz", json!({}));
    finds(
        &buhin,
        &[
            (json!({"query": "%"}), &["100% a_b"]),
            (json!({"query": "_"}), &["100% a_b"]),
            (json!({"query": "00%"}), &["100% a_b"]),
            (json!({"query": "\\"}), &["c\\d \"quoted\""]),
            (json!({"query": "\""}), &["c\\d \"quoted\""]),
            (json!({"query": "\"quoted\""}), &["c\\d \"quoted\""]),
            (json!({"query": "\"\"\""}), &[]),
            (json!({"query": "'"}), &["it's (new) x*y"]),
            (json!({"query": "(new)"}), &["it's (new) x*y"]),
            (json!({"query": "x*y"}), &["it's (new) x*y"]),
            (json!({"query": "zz*"}), &[]),
            (json!({"query": "-zzz"}), &[]),
            (json!({"query": "body:zzz"}), &[]),
            (json!({"query": "AND"}), &["SAND ORB KNOT NEARBY"]),
            (json!({"query": "OR"}), &["SAND ORB KNOT NEARBY"]),
            (
                json!({"query": "NOT zzz"}),
                &["zzz", "SAND ORB KNOT NEARBY"],
            ),
            (json!({"query": "NEAR"}), &["SAND ORB KNOT NEARBY"]),
            (json!({"query": "NEAR("}), &[]),
            (json!({"query": "- * ( ) ^ : +"}), &["it's (new) x*y"]),
        ],
    );
    assert_store_consistent(home.home());
}

#[test]
fn without_text_the_order_is_by_name_then_age() {
    let home = TestHome::new();
    let buhin = home.open();
    for (name, notes) in [
        ("beta", "1"),
        ("Alpha", "2"),
        ("alpha", "3"),
        ("Gamma", "4"),
    ] {
        add(&buhin, name, json!({"notes": notes}));
    }
    for input in [
        json!({}),
        json!({"query": null}),
        json!({"query": ""}),
        json!({"query": " \t\n "}),
        json!({"query": "\u{0}"}),
    ] {
        finds(&buhin, &[(input, &["Alpha", "alpha", "beta", "Gamma"])]);
    }
    assert_store_consistent(home.home());
}

#[test]
fn each_filter_selects_parts() {
    let home = TestHome::new();
    let buhin = home.open();
    let url = "https://www.example.com/item/7/?utm_source=mail&id=3#reviews";
    add(
        &buhin,
        "a",
        json!({
            "category": "ic", "tags": ["SMD", "Blue  LED"], "initial_stock": 3, "mpn": "NE 555",
            "offers": [
                offer("Mouser  Inc", json!({"sku": "M-1"})),
                offer("LCSC", json!({"sku": "C1", "url": url})),
            ],
        }),
    );
    add(
        &buhin,
        "b",
        json!({
            "tags": ["smd", "ÄRMEL"], "mpn": "NE555P",
            "offers": [offer("LCSC", json!({"sku": "M-1"}))],
        }),
    );
    add(&buhin, "c", json!({}));
    finds(
        &buhin,
        &[
            (json!({"category": "ic"}), &["a"]),
            (json!({"category": "led"}), &[]),
            (json!({"tags": ["Smd"]}), &["a", "b"]),
            (json!({"tags": ["smd", "blue led"]}), &["a"]),
            (json!({"tags": ["ärmel"]}), &["b"]),
            (json!({"tags": ["sm"]}), &[]),
            (json!({"tags": []}), &["a", "b", "c"]),
            (json!({"in_stock": true}), &["a"]),
            (json!({"in_stock": false}), &["b", "c"]),
            (json!({"supplier": " mouser inc"}), &["a"]),
            (json!({"supplier": "LCSC"}), &["a", "b"]),
            (json!({"supplier": "LCS"}), &[]),
            (json!({"sku": " c 1"}), &["a"]),
            (json!({"sku": "m-1"}), &["a", "b"]),
            (json!({"mpn": "ne555"}), &["a"]),
            (json!({"mpn": "555"}), &[]),
            (json!({"url": "http://EXAMPLE.com/item/7?id=3"}), &["a"]),
            (json!({"url": "https://example.com/item/7?id=4"}), &[]),
            // All must hold.
            (json!({"tags": ["smd"], "in_stock": false}), &["b"]),
            (json!({"query": "ne555", "in_stock": false}), &["b"]),
            (
                json!({"query": "smd", "category": "ic", "sku": "C1"}),
                &["a"],
            ),
            (json!({"category": "ic", "in_stock": false}), &[]),
            // The three of an offer hold for one offer.
            (json!({"supplier": "LCSC", "sku": "M-1"}), &["b"]),
            (json!({"supplier": "Mouser Inc", "url": url}), &[]),
            (json!({"supplier": "LCSC", "sku": "C1", "url": url}), &["a"]),
        ],
    );
    assert_store_consistent(home.home());
}

#[test]
fn a_retired_offer_does_not_count_for_the_filters() {
    let home = TestHome::new();
    let buhin = home.open();
    let listing = offer(
        "LCSC",
        json!({"sku": "C1234", "url": "https://example.com/1"}),
    );
    let part = add(&buhin, "a", json!({"offers": [listing]}));
    let filters = [
        json!({"supplier": "LCSC"}),
        json!({"sku": "C1234"}),
        json!({"url": "https://example.com/1"}),
    ];
    for input in &filters {
        finds(&buhin, &[(input.clone(), &["a"])]);
    }
    retire_offer(&buhin, &part);
    for input in filters {
        finds(&buhin, &[(input, &[])]);
    }
    // The part still shows the offer, so its text is found.
    finds(&buhin, &[(json!({"query": "C1234"}), &["a"])]);
    assert_store_consistent(home.home());
}

#[test]
fn parameters_are_compared_across_notations() {
    let home = TestHome::new();
    let buhin = home.open();
    for (name, params) in [
        ("r1", json!({"resistance": "1k"})),
        ("r2", json!({"ohms": "4k7", "color": "Dark  Blue"})),
        ("r3", json!({"resistance": "1M", "color": "GRÜN"})),
        ("c", json!({"capacitance": "100nF", "dielectric": "X7R"})),
        (
            "u",
            json!({"supply_voltage_min": "3V", "supply_voltage_max": "5V5"}),
        ),
        ("typ", json!({"supply_voltage_typ": "4V"})),
        ("t", json!({"flavour": "7"})),
        ("n", json!({"flavour": 7})),
    ] {
        add(&buhin, name, json!({"params": params}));
    }
    let range = |key: &str, filter: Value| json!({"params": {key: filter}});
    finds(
        &buhin,
        &[
            (
                range("resistance", json!({"min": "1k"})),
                &["r1", "r2", "r3"],
            ),
            (range("resistance", json!({"min": "1k1"})), &["r2", "r3"]),
            (range("resistance", json!({"max": "4.7 kΩ"})), &["r1", "r2"]),
            (range("R", json!({"min": 1000, "max": 4700})), &["r1", "r2"]),
            (range("ohm", json!({"eq": "4700"})), &["r2"]),
            (range("resistance", json!({"eq": 4699})), &[]),
            (range("capacitance", json!({"eq": "0.1uF"})), &["c"]),
            (range("cap", json!({"eq": 1e-7})), &["c"]),
            (range("vcc_min", json!({"max": "3V3"})), &["u"]),
            (range("vcc_max", json!({"min": 5})), &["u"]),
            (range("vcc_typ", json!({"eq": 4})), &["typ"]),
            // Each stored key stands for itself.
            (range("vcc", json!({"min": 0})), &[]),
            (range("color", json!({"eq": "dark blue"})), &["r2"]),
            (range("colour", json!({"eq": "grün"})), &["r3"]),
            (range("color", json!({"eq": "blue"})), &[]),
            (range("dielectric", json!({"eq": "x7r"})), &["c"]),
            (range("flavour", json!({"eq": "7"})), &["n", "t"]),
            (range("flavour", json!({"eq": 7})), &["n"]),
            (range("flavour", json!({"min": 6.5, "max": 7})), &["n"]),
            (range("taste", json!({"eq": "sweet"})), &[]),
            (
                json!({"params": {"r": {"min": "1k"}, "color": {"eq": "GRÜN"}}}),
                &["r3"],
            ),
            // Two names of one parameter are two conditions on it.
            (
                json!({"params": {"r": {"min": "2k"}, "ohms": {"max": "5k"}}}),
                &["r2"],
            ),
            (
                json!({"query": "GRÜN blue", "params": {"r": {"max": "10k"}}}),
                &["r2"],
            ),
        ],
    );
    assert_store_consistent(home.home());
}

#[test]
fn what_cannot_be_searched_for_is_rejected() {
    let home = TestHome::new();
    let buhin = home.open();
    let terms: Vec<String> = (0..21).map(|n| format!("t{n}")).collect();
    let too_many: Map<String, Value> = (0..101)
        .map(|n| (format!("k{n}"), json!({"eq": 1})))
        .collect();
    let param = |key: &str, filter: Value| json!({"params": {key: filter}});
    for (field, input, has_hint) in [
        ("category", json!({"category": "widget"}), true),
        ("query", json!({"query": "a".repeat(501)}), true),
        ("query", json!({"query": terms.join(" ")}), true),
        ("query", json!({"query": terms.join("\0")}), true),
        ("tags", json!({"tags": vec!["a"; 51]}), true),
        ("tags[1]", json!({"tags": ["a", "a".repeat(51)]}), true),
        ("params", json!({"params": too_many}), true),
        ("params.r", param("r", json!({"eq": "many"})), true),
        ("params.r", param("r", json!({"min": "1-2k"})), true),
        (
            "params.r",
            param("r", json!({"min": "2k", "max": "1k"})),
            true,
        ),
        ("params.r", param("r", json!({})), true),
        ("params.r", param("r", json!({"eq": 1, "min": 1})), true),
        ("params.color", param("color", json!({"min": "red"})), true),
        ("params.No", param("No", json!({"eq": 1})), false),
        ("params.*.*", param("r", json!({"over": 1})), false),
        ("supplier", json!({"supplier": " "}), true),
        ("supplier", json!({"supplier": "a".repeat(201)}), true),
        ("sku", json!({"sku": "n/a"}), true),
        ("sku", json!({"sku": "a\nb"}), true),
        ("mpn", json!({"mpn": "N/A"}), true),
        ("mpn", json!({"mpn": " "}), true),
        ("mpn", json!({"mpn": "a".repeat(201)}), true),
        ("url", json!({"url": "example.com/1"}), true),
        ("limit", json!({"limit": 0}), true),
        ("limit", json!({"limit": 501}), true),
        ("offset", json!({"offset": -1}), false),
        ("*", json!({"text": "a"}), false),
    ] {
        let error = fails(&buhin, "part_search", input.clone(), "invalid_input");
        assert_eq!(error.details()["field"], field, "{input}: {error}");
        if has_hint {
            assert!(error.hint().is_some(), "{input}: {error}");
        }
    }
    // The hints name no field that a search does not have.
    let params: Value = (0..101)
        .map(|i| (format!("k{i}"), json!({"eq": 1})))
        .collect();
    for (input, hint) in [
        (json!({"mpn": "a".repeat(201)}), "Send a shorter text."),
        (
            json!({"tags": ["a".repeat(51)]}),
            "Send a word or two per tag.",
        ),
        (json!({"params": params}), "Send fewer parameters."),
    ] {
        let error = fails(&buhin, "part_search", input, "invalid_input");
        assert_eq!(error.hint(), Some(hint));
    }
    let error = fails(
        &buhin,
        "part_search",
        json!({"category": "x"}),
        "invalid_input",
    );
    assert!(error.hint().unwrap().contains("resistor"));
    assert_store_consistent(home.home());
}

#[test]
fn a_search_with_everything_at_its_limit_is_answered() {
    let home = TestHome::new();
    let buhin = home.open();
    let params: Map<String, Value> = (0..100).map(|n| (format!("k{n}"), json!(n))).collect();
    let filters: Map<String, Value> = (0..100)
        .map(|n| (format!("k{n}"), json!({"min": n, "max": n})))
        .collect();
    let tags: Vec<String> = (0..50).map(|n| format!("t{n}")).collect();
    let listing = offer("LCSC", json!({"sku": "C1", "url": "https://example.com/1"}));
    add(
        &buhin,
        "a",
        json!({"params": params, "tags": tags, "mpn": "X1", "offers": [listing]}),
    );
    add(&buhin, "b", json!({"tags": tags}));
    let input = json!({
        "query": tags[..20].join(" "), "category": "other", "tags": tags, "in_stock": false,
        "params": filters, "supplier": "LCSC", "sku": "C1", "mpn": "X1",
        "url": "https://example.com/1", "include_archived": true, "limit": 500,
    });
    finds(&buhin, &[(input, &["a"])]);
    assert_store_consistent(home.home());
}

#[test]
fn pages_add_up_to_the_whole_order() {
    let home = TestHome::new();
    let buhin = home.open();
    for index in 0..25 {
        // Equal texts, so that only the age is left to order them.
        add(&buhin, "relay", json!({"extra": {"n": index}}));
    }
    add(&buhin, "socket", json!({}));
    for query in [Value::Null, json!("relay socket")] {
        let page = |limit: u32, offset: u32| {
            let output = search(
                &buhin,
                json!({"query": query, "limit": limit, "offset": offset}),
            );
            assert_eq!(output["total"], 26);
            output["items"].as_array().unwrap().clone()
        };
        let all = page(500, 0);
        assert_eq!(all.len(), 26);
        let ids: BTreeSet<&str> = all
            .iter()
            .map(|part| part["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids.len(), 26);
        let pages: Vec<Value> = (0..4).flat_map(|n| page(7, 7 * n)).collect();
        assert_eq!(pages, all);
        let default = search(&buhin, json!({"query": query}));
        assert_eq!(default["items"], json!(all[..20]));
        assert_eq!(page(7, 26), [Value::Null; 0]);
        assert_eq!(page(7, u32::MAX), [Value::Null; 0]);
    }
    assert_eq!(
        search(&buhin, json!({"query": "diode"})),
        json!({"items": [], "total": 0})
    );
    assert_store_consistent(home.home());
}

#[test]
fn archived_parts_are_hidden_unless_asked_for() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "old relay", 1);
    add_part(&buhin, "relay", 1);
    let archive = |archived: bool| {
        let input = json!({"part_id": part, "archived": archived});
        call(&buhin, "part_archive", input).unwrap();
    };
    archive(true);
    for query in [json!("relay"), json!("")] {
        assert_eq!(names(&buhin, json!({"query": query})), ["relay"]);
        assert_eq!(total(&buhin, json!({"query": query})), 1);
        let with = json!({"query": query, "include_archived": true});
        assert_eq!(total(&buhin, with), 2);
    }
    let output = search(&buhin, json!({"query": "old", "include_archived": true}));
    assert_eq!(output["items"][0]["archived"], true);
    archive(false);
    finds(&buhin, &[(json!({"query": "old"}), &["old relay"])]);
    assert_store_consistent(home.home());
}

#[test]
fn the_text_follows_every_change() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add(&buhin, "relay", json!({"params": {"color": "crimson"}}));
    let changed = |op: &str, input: Value, found: &str, gone: Option<&str>| {
        let output = call(&buhin, op, input).unwrap();
        assert_eq!(total(&buhin, json!({"query": found})), 1, "{found}");
        if let Some(gone) = gone {
            assert_eq!(total(&buhin, json!({"query": gone})), 0, "{gone}");
        }
        output
    };
    changed(
        "part_update",
        json!({"part_id": part, "patch": {"name": "buzzer"}}),
        "buzzer",
        Some("relay"),
    );
    changed(
        "part_update",
        json!({"part_id": part, "patch": {"params": {"color": "violet"}}}),
        "violet",
        Some("crimson"),
    );
    let mut input = offer("LCSC", json!({"part_id": part, "sku": "C1234"}));
    let output = changed("offer_set", input.clone(), "C1234", None);
    let id = &output["offer"]["id"];
    input["offer_id"] = id.clone();
    input["sku"] = json!("C9876");
    changed("offer_set", input, "C9876", Some("C1234"));
    let remove = json!({"offer_id": id});
    changed("offer_remove", remove, "buzzer", Some("C9876"));
    assert_eq!(total(&buhin, json!({"query": "LCSC"})), 0);
    assert_store_consistent(home.home());
}

#[test]
fn a_row_is_enough_to_decide() {
    let home = TestHome::new();
    let buhin = home.open();
    let priced = |supplier: &str, currency: &str, price: &str| {
        json!({
            "supplier": supplier, "currency": currency, "pack_qty": 10,
            "prices": [{"min_qty": 10, "pack_price": price}],
        })
    };
    let part = add(
        &buhin,
        "10k 0805",
        json!({
            "category": "resistor", "manufacturer": "Acme", "mpn": "R1", "package": "0805",
            "location": "Drawer A3", "tags": ["smd"], "initial_stock": 250,
            "params": {"r": "10k", "tol": "1%"}, "dimensions": {"length_mm": 2.0},
            "offers": [
                priced("LCSC", "USD", "3"), priced("Mouser", "USD", "2"),
                priced("Farnell", "EUR", "4"),
            ],
        }),
    );
    let attachment = "0193f1c0-0000-7000-8000-000000000001";
    // The hash is the one of the empty content.
    let hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let blob = home::blobs(home.home()).join(&hash[..2]);
    std::fs::create_dir_all(&blob).unwrap();
    std::fs::write(blob.join(hash), b"").unwrap();
    sql(
        &home,
        &format!(
            "INSERT INTO attachments (id, part_id, kind, filename, media_type, size, sha256,
               created_at)
             VALUES ('{attachment}', '{part}', 'model3d', 'r.step', 'model/step', 0, '{hash}',
               '2026-01-01T00:00:00.000Z')"
        ),
    );
    assert_eq!(
        search(&buhin, json!({"query": "10k"})),
        json!({
            "items": [{
                "id": part, "name": "10k 0805", "category": "resistor", "manufacturer": "Acme",
                "mpn": "R1", "package": "0805", "stock_unit": "pcs", "on_hand": 250,
                "location": "Drawer A3", "archived": false, "tags": ["smd"],
                "params": {"resistance": "10 kΩ", "tolerance": "1 %"},
                "dimensions": {"length_mm": 2.0},
                "best_prices": [
                    {"unit_price": "0.4", "currency": "EUR", "supplier": "Farnell"},
                    {"unit_price": "0.2", "currency": "USD", "supplier": "Mouser"},
                ],
                "attachments": [{"id": attachment, "kind": "model3d", "filename": "r.step"}],
            }],
            "total": 1,
        })
    );
    assert_store_consistent(home.home());
}

#[test]
fn a_part_is_created_with_its_offers() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({
        "name": "a", "category": "ic", "initial_stock": 2,
        "offers": [
            {
                "supplier": "LCSC", "sku": "C1", "url": "https://example.com/1",
                "currency": "USD", "pack_qty": 10, "moq": 20,
                "prices": [{"min_qty": 20, "unit_price": "0.5"}], "notes": "reel",
                "checked_at": "2026-12-24T10:00:00Z",
            },
            // The same listing of another supplier, and another one of the same.
            {"supplier": "Mouser", "sku": "C1", "currency": "EUR"},
            {"supplier": "lcsc", "currency": "USD"},
        ],
    });
    let output = call(&buhin, "part_create", input).unwrap();
    let part = &output["part"];
    let offers = part["offers"].as_array().unwrap();
    assert_eq!(offers.len(), 3);
    let first = offers
        .iter()
        .find(|offer| offer["sku"] == "C1" && offer["supplier"] == "LCSC");
    let first = first.unwrap();
    assert_eq!(
        *first,
        json!({
            "id": first["id"], "supplier": "LCSC", "sku": "C1", "url": "https://example.com/1",
            "currency": "USD", "pack_qty": 10, "moq": 20,
            "prices": [{"min_qty": 20, "pack_price": "5", "unit_price": "0.5"}],
            "notes": "reel", "checked_at": "2026-12-24T10:00:00.000Z", "retired": false,
        })
    );
    let read = call(&buhin, "part_get", json!({"part_id": part["id"]})).unwrap();
    assert_eq!(read["part"], *part);
    assert_eq!(number(&home, "SELECT count(*) FROM suppliers"), 2);
    for input in [
        json!({"supplier": "Mouser", "sku": "C1"}),
        json!({"url": "https://example.com/1"}),
        json!({"query": "mouser"}),
    ] {
        finds(&buhin, &[(input, &["a"])]);
    }
    assert_store_consistent(home.home());
}

#[test]
fn bad_inline_offers_are_named_and_nothing_is_written() {
    let home = TestHome::new();
    let buhin = home.open();
    let good = offer("Mouser", json!({"sku": "M1"}));
    let price = |more: Value| json!({"prices": [more]});
    for (field, more) in [
        ("offers[1].supplier", json!({"supplier": " "})),
        ("offers.1.supplier", json!({"supplier": null})),
        ("offers[1].sku", json!({"sku": "a\nb"})),
        ("offers[1].url", json!({"url": "ftp://example.com"})),
        ("offers.1.currency", json!({"currency": "usd"})),
        ("offers[1].pack_qty", json!({"pack_qty": 0})),
        ("offers[1].moq", json!({"moq": 0})),
        ("offers[1].notes", json!({"notes": "a".repeat(10_001)})),
        ("offers[1].prices", {
            json!({"prices": vec![json!({"min_qty": 1, "pack_price": "1"}); 51]})
        }),
        ("offers[1].prices[0]", price(json!({"min_qty": 1}))),
        (
            "offers[1].prices[0].min_qty",
            price(json!({"min_qty": 0, "pack_price": "1"})),
        ),
        ("offers[1].prices[0].unit_price", {
            json!({"pack_qty": 2, "prices": [{"min_qty": 1, "unit_price": "1000000000"}]})
        }),
        ("offers.1.*", json!({"part_id": "1"})),
        ("offers.1.*", json!({"offer_id": "1"})),
    ] {
        let input = json!({
            "name": "a", "category": "other", "offers": [good, offer("LCSC", more)],
        });
        rejects(&buhin, "part_create", input, field);
    }
    let listings = |count: usize| -> Vec<Value> {
        (0..count)
            .map(|n| offer("LCSC", json!({"sku": n.to_string()})))
            .collect()
    };
    let input = json!({"name": "a", "category": "other", "offers": listings(101)});
    rejects(&buhin, "part_create", input, "offers");
    for table in ["parts", "offers", "suppliers"] {
        assert_eq!(number(&home, &format!("SELECT count(*) FROM {table}")), 0);
    }
    add(&buhin, "a", json!({"offers": listings(100)}));
    assert_eq!(number(&home, "SELECT count(*) FROM offers"), 100);
    assert_store_consistent(home.home());
}

#[test]
fn two_inline_offers_are_not_the_same_listing() {
    let home = TestHome::new();
    let buhin = home.open();
    let url = "https://example.com/1";
    for (first, second) in [
        (json!({"sku": "C1"}), json!({"sku": " c1", "url": url})),
        (
            json!({"url": url, "sku": "n/a"}),
            json!({"url": "http://www.example.com/1/"}),
        ),
        (json!({}), json!({"supplier": " lcsc "})),
    ] {
        let listings = [
            offer("Mouser", json!({})),
            offer("LCSC", first),
            offer("LCSC", second),
        ];
        let input = json!({
            "name": "a", "category": "other", "offers": listings, "allow_duplicate": true,
        });
        let error = fails(&buhin, "part_create", input, "invalid_input");
        assert_eq!(error.details()["field"], "offers[2]");
        assert!(error.hint().unwrap().contains("Merge"));
    }
    assert_eq!(number(&home, "SELECT count(*) FROM parts"), 0);
    assert_store_consistent(home.home());
}

#[test]
fn a_known_listing_is_a_possible_duplicate() {
    let home = TestHome::new();
    let buhin = home.open();
    let known = offer("LCSC", json!({"sku": "C1", "url": "https://example.com/1"}));
    let existing = add(&buhin, "known", json!({"offers": [known]}));
    for (index, (supplier, listing)) in [
        ("lcsc", json!({"sku": "c 1"})),
        (
            "Mouser",
            json!({"url": "http://www.example.com/1/?utm_source=x"}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut input = json!({
            "name": format!("new {index}"), "category": "other",
            "offers": [offer("Farnell", json!({"sku": "F"})), offer(supplier, listing)],
        });
        // The first round leaves a part with Farnell's listing.
        input["offers"][0]["sku"] = json!(format!("F{index}"));
        let parts = number(&home, "SELECT count(*) FROM parts");
        let error = fails(&buhin, "part_create", input.clone(), "possible_duplicate");
        let candidates = error.details()["candidates"].as_array().unwrap();
        assert_eq!(candidates[0]["id"], json!(existing));
        assert_eq!(number(&home, "SELECT count(*) FROM parts"), parts);
        assert_eq!(
            number(&home, "SELECT count(*) FROM suppliers"),
            1 + i64::try_from(index).unwrap()
        );

        input["allow_duplicate"] = json!(true);
        call(&buhin, "part_create", input).unwrap();
        assert_eq!(number(&home, "SELECT count(*) FROM parts"), parts + 1);
    }
    // The SKU of another supplier is another listing.
    let input = json!({
        "name": "other", "category": "other", "offers": [offer("Reichelt", json!({"sku": "C1"}))],
    });
    call(&buhin, "part_create", input).unwrap();
    assert_store_consistent(home.home());
}

#[test]
fn a_retired_listing_is_a_possible_duplicate() {
    let home = TestHome::new();
    let buhin = home.open();
    let known = offer("LCSC", json!({"sku": "C1", "url": "https://example.com/1"}));
    let existing = add(&buhin, "known", json!({"offers": [known]}));
    retire_offer(&buhin, &existing);
    for listing in [
        offer("LCSC", json!({"sku": "C1"})),
        offer("Mouser", json!({"url": "https://example.com/1"})),
    ] {
        let input = json!({"name": "new", "category": "other", "offers": [listing]});
        let error = fails(&buhin, "part_create", input, "possible_duplicate");
        let candidates = error.details()["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["id"], json!(existing));
    }
    assert_store_consistent(home.home());
}

#[test]
fn a_replay_adds_no_second_set_of_offers() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({
        "name": "a", "category": "other",
        "offers": [offer("LCSC", json!({"sku": "C1"})), offer("Mouser", json!({}))],
    });
    let create = || {
        buhin
            .call("part_create", input.clone(), &keyed("k"))
            .unwrap()
    };
    let mut first = create();
    first["replayed"] = json!(true);
    assert_eq!(create(), first);
    assert_eq!(number(&home, "SELECT count(*) FROM offers"), 2);
    assert_eq!(number(&home, "SELECT count(*) FROM parts"), 1);
    assert_store_consistent(home.home());
}

#[test]
fn many_parts_are_searched_quickly() {
    const PARTS: usize = 2_000;
    let home = TestHome::new();
    let buhin = home.open();
    for index in 0..PARTS {
        let input = json!({
            "name": format!("part {index}"), "category": "resistor", "initial_stock": index % 2,
            "tags": ["smd"], "params": {"resistance": index}, "allow_duplicate": true,
            "offers": [offer("LCSC", json!({"sku": format!("C{index}")}))],
        });
        buhin.call("part_create", input, &new_request()).unwrap();
    }
    let input = json!({
        "query": "resistor lcsc 5", "category": "resistor", "tags": ["smd"], "in_stock": true,
        "params": {"resistance": {"min": 1000}}, "supplier": "LCSC",
    });
    let start = Instant::now();
    let output = search(&buhin, input);
    let taken = start.elapsed();
    println!("a search in {PARTS} parts took {taken:?}");
    assert_eq!(output["total"], 500);
    assert_eq!(output["items"].as_array().unwrap().len(), 20);
    assert!(taken < Duration::from_secs(1), "{taken:?}");
    assert_store_consistent(home.home());
}

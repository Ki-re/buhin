#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use std::time::{Duration, Instant};

use buhin_core::Buhin;
use buhin_core::op::CallMeta;
use buhin_core::ops::bom::BomGetOutput;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use proptest::prelude::*;
use serde_json::{Value, json};

use common::{add_part, add_project, call, fails, keyed, number, on_hand, rejects, sql};

const UNKNOWN: &str = "0193f1c0-0000-7000-8000-000000000001";
const MOVEMENTS: &str = "SELECT count(*) FROM stock_movements";
/// A time before every test, to see whether a column is written.
const PAST: &str = "2020-01-01T00:00:00.000Z";

/// Sets lines of the project `lamp`.
#[track_caller]
fn set(buhin: &Buhin, lines: Value) -> Value {
    let input = json!({"project": "lamp", "lines": lines});
    call(buhin, "bom_set_lines", input).unwrap()
}

#[track_caller]
fn get(buhin: &Buhin, more: Value) -> Value {
    call(buhin, "bom_get", of_lamp(more)).unwrap()
}

#[track_caller]
fn allocate(buhin: &Buhin, more: Value) -> Value {
    call(buhin, "bom_allocate", of_lamp(more)).unwrap()
}

/// An input for the project `lamp` with the fields of `more`.
fn of_lamp(more: Value) -> Value {
    let mut input = json!({"project": "lamp"});
    let fields = input.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    input
}

/// The lines of the project `lamp`, `null` when there are none.
fn lines(buhin: &Buhin) -> Value {
    get(buhin, json!({}))["bom"]["lines"].take()
}

/// Adds an offer in packs of one with one price, and returns its id.
fn add_offer(buhin: &Buhin, part: &str, supplier: &str, currency: &str, price: &str) -> String {
    let input = json!({
        "part_id": part, "supplier": supplier, "currency": currency,
        "prices": [{"min_qty": 1, "pack_price": price}],
    });
    let output = call(buhin, "offer_set", input).unwrap();
    output["offer"]["id"].as_str().unwrap().to_owned()
}

/// Retires an offer that a line or a movement refers to.
fn retire(buhin: &Buhin, offer: &str) {
    let output = call(buhin, "offer_remove", json!({"offer_id": offer})).unwrap();
    assert_eq!(output["outcome"], "retired");
}

/// Records a movement of the project `lamp`.
fn stock(buhin: &Buhin, op: &str, reason: &str, part: &str, quantity: i64) {
    let input = json!({"part_id": part, "quantity": quantity, "reason": reason});
    call(buhin, op, of_lamp(input)).unwrap();
}

fn archive_part(buhin: &Buhin, part: &str) {
    call(buhin, "part_archive", json!({"part_id": part})).unwrap();
}

fn archive_lamp(buhin: &Buhin) {
    let input = of_lamp(json!({"patch": {"status": "archived"}}));
    call(buhin, "project_update", input).unwrap();
}

/// The call is refused because something is archived.
#[track_caller]
fn is_archived(buhin: &Buhin, op: &str, more: Value) {
    let error = fails(buhin, op, of_lamp(more), "conflict");
    assert_eq!(error.details()["reason"], "archived");
}

/// The call is refused because there is no such project.
#[track_caller]
fn needs_a_project(buhin: &Buhin, op: &str, mut input: Value) {
    input["project"] = json!("nope");
    let error = fails(buhin, op, input, "not_found");
    assert_eq!(error.details()["kind"], "project");
}

/// Creates a part that is counted in millimetres, and returns its id.
fn add_part_in_mm(buhin: &Buhin, name: &str, stock: i64) -> String {
    let input = json!({
        "name": name, "category": "other", "stock_unit": "mm", "initial_stock": stock,
    });
    let output = call(buhin, "part_create", input).unwrap();
    output["part"]["id"].as_str().unwrap().to_owned()
}

/// A store with the project `lamp`, whose name is not its slug.
fn lamp() -> (TestHome, Buhin) {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({"name": "Desk lamp", "slug": "lamp"});
    call(&buhin, "project_create", input).unwrap();
    (home, buhin)
}

#[test]
fn lines_are_added_and_changed() {
    let (home, buhin) = lamp();
    let id = call(&buhin, "project_get", json!({"project": "lamp"})).unwrap()["project"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let [a, b, c] = ["a", "b", "c"].map(|name| add_part(&buhin, name, 0));
    let output = set(
        &buhin,
        json!([{"part_id": a, "quantity": 1}, {"part_id": b, "quantity": 2, "refs": "R1, R2"}]),
    );
    assert_eq!(
        output,
        json!({"project_id": id, "slug": "lamp", "added": 2, "changed": 0, "total": 2})
    );
    let input = json!({
        "project": id,
        "lines": [{"part_id": b, "quantity": 3, "notes": "red"}, {"part_id": c, "quantity": 4}],
    });
    let output = call(&buhin, "bom_set_lines", input).unwrap();
    assert_eq!(
        output,
        json!({"project_id": id, "slug": "lamp", "added": 1, "changed": 1, "total": 3})
    );
    let lines = lines(&buhin);
    let quantities: Vec<_> = lines
        .as_array()
        .unwrap()
        .iter()
        .map(|line| (line["part_id"].as_str().unwrap(), &line["quantity"]))
        .collect();
    assert_eq!(
        quantities,
        [
            (a.as_str(), &json!(1)),
            (b.as_str(), &json!(3)),
            (c.as_str(), &json!(4))
        ]
    );
    // The line is replaced as a whole.
    assert_eq!(lines[1].get("refs"), None);
    assert_eq!(lines[1]["notes"], "red");
    assert_store_consistent(home.home());
}

#[test]
fn a_line_without_an_offer_loses_its_pin() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 0);
    let offer = add_offer(&buhin, &part, "LCSC", "USD", "1");
    set(
        &buhin,
        json!([{"part_id": part, "quantity": 1, "offer_id": offer}]),
    );
    assert_eq!(lines(&buhin)[0]["pinned_offer_id"], *offer);
    let output = set(&buhin, json!([{"part_id": part, "quantity": 1}]));
    assert_eq!(output["changed"], 1);
    assert_eq!(lines(&buhin)[0].get("pinned_offer_id"), None);
    assert_store_consistent(home.home());
}

#[test]
fn an_equal_line_is_not_written() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 0);
    let same = json!([{"part_id": part, "quantity": 1, "refs": "R1"}]);
    set(&buhin, same.clone());
    let past = "SELECT count(*) FROM bom_lines WHERE updated_at LIKE '2020%'";
    sql(
        &home,
        &format!("UPDATE bom_lines SET created_at = '{PAST}', updated_at = '{PAST}'"),
    );
    let output = set(&buhin, same);
    assert_eq!(
        (&output["added"], &output["changed"]),
        (&json!(0), &json!(0))
    );
    assert_eq!(output["total"], 1);
    assert_eq!(number(&home, past), 1);

    set(&buhin, json!([{"part_id": part, "quantity": 2}]));
    assert_eq!(number(&home, past), 0);
    let created = "SELECT count(*) FROM bom_lines WHERE created_at LIKE '2020%'";
    assert_eq!(number(&home, created), 1);
    assert_store_consistent(home.home());
}

#[test]
fn one_bad_line_leaves_the_bom_unchanged() {
    let (home, buhin) = lamp();
    let [a, b] = ["a", "b"].map(|name| add_part(&buhin, name, 0));
    set(&buhin, json!([{"part_id": a, "quantity": 1}]));
    let before = lines(&buhin);
    let input = of_lamp(json!({"lines": [
        {"part_id": a, "quantity": 5}, {"part_id": b, "quantity": 5},
        {"part_id": UNKNOWN, "quantity": 5},
    ]}));
    let error = fails(&buhin, "bom_set_lines", input, "not_found");
    assert_eq!(error.details()["kind"], "part");
    assert_eq!(error.details()["id"], UNKNOWN);
    assert_eq!(lines(&buhin), before);
    assert_store_consistent(home.home());
}

#[test]
fn bad_lines_are_invalid_input() {
    let (home, buhin) = lamp();
    let [a, b] = ["a", "b"].map(|name| add_part(&buhin, name, 0));
    let long = "x".repeat(10_001);
    for (field, line) in [
        ("lines[1].quantity", json!({"part_id": b, "quantity": 0})),
        (
            "lines[1].quantity",
            json!({"part_id": b, "quantity": 1_000_000_001}),
        ),
        ("lines.1.quantity", json!({"part_id": b})),
        (
            "lines[1].refs",
            json!({"part_id": b, "quantity": 1, "refs": long}),
        ),
        (
            "lines[1].notes",
            json!({"part_id": b, "quantity": 1, "notes": long}),
        ),
        ("lines[1].part_id", json!({"part_id": a, "quantity": 1})),
        ("lines.1.part_id", json!({"part_id": "b", "quantity": 1})),
        (
            "lines.1.*",
            json!({"part_id": b, "quantity": 1, "offer": UNKNOWN}),
        ),
    ] {
        let lines = json!([{"part_id": a, "quantity": 1}, line]);
        rejects(
            &buhin,
            "bom_set_lines",
            of_lamp(json!({"lines": lines})),
            field,
        );
    }
    let longest = "x".repeat(10_000);
    set(
        &buhin,
        json!([{"part_id": a, "quantity": 1_000_000_000, "refs": longest, "notes": longest}]),
    );
    assert_store_consistent(home.home());
}

#[test]
fn a_call_has_1_to_500_lines() {
    let (home, buhin) = lamp();
    // Unknown parts, so that a list of a good length gets as far as the store.
    let ids: Vec<String> = (0..501)
        .map(|number| format!("0193f1c0-0000-7000-8000-{number:012}"))
        .collect();
    let input = |count: usize| {
        let lines: Vec<_> = ids[..count]
            .iter()
            .map(|id| json!({"part_id": id, "quantity": 1}))
            .collect();
        of_lamp(json!({"lines": lines}))
    };
    let removal = |count: usize| of_lamp(json!({"part_ids": ids[..count]}));
    for count in [0, 501] {
        rejects(&buhin, "bom_set_lines", input(count), "lines");
        rejects(&buhin, "bom_remove_lines", removal(count), "part_ids");
    }
    fails(&buhin, "bom_set_lines", input(500), "not_found");
    let output = call(&buhin, "bom_remove_lines", removal(500)).unwrap();
    assert_eq!(output["removed"], 0);
    assert_store_consistent(home.home());
}

#[test]
fn a_line_is_pinned_to_an_offer_of_its_part() {
    let (home, buhin) = lamp();
    let [a, b] = ["a", "b"].map(|name| add_part(&buhin, name, 0));
    let first = add_offer(&buhin, &a, "LCSC", "USD", "1");
    let second = add_offer(&buhin, &a, "Mouser", "USD", "2");
    let of_b = add_offer(&buhin, &b, "LCSC", "USD", "1");
    let pinned = |offer: &str| json!({"part_id": a, "quantity": 1, "offer_id": offer});
    let refused = |offer: &str| {
        let lines = json!([{"part_id": b, "quantity": 1}, pinned(offer)]);
        let input = of_lamp(json!({"lines": lines}));
        rejects(&buhin, "bom_set_lines", input, "lines[1].offer_id");
    };
    refused(&of_b);
    refused(UNKNOWN);

    set(&buhin, json!([pinned(&first)]));
    retire(&buhin, &first);
    // The line keeps its pin when it is saved again.
    let again = json!([{"part_id": a, "quantity": 7, "offer_id": first}]);
    assert_eq!(set(&buhin, again)["changed"], 1);
    let line = lines(&buhin)[0].take();
    assert_eq!(line["quantity"], 7);
    assert_eq!(line["pinned_offer_id"], *first);
    assert_eq!(line["offer_id"], *second);

    // Pinned to another offer, and then not in the BOM.
    set(&buhin, json!([pinned(&second)]));
    refused(&first);
    let input = of_lamp(json!({"part_ids": [a]}));
    call(&buhin, "bom_remove_lines", input).unwrap();
    refused(&first);
    assert_store_consistent(home.home());
}

#[test]
fn archived_records_refuse_lines() {
    let (home, buhin) = lamp();
    let [a, b] = ["a", "b"].map(|name| add_part(&buhin, name, 0));
    set(&buhin, json!([{"part_id": a, "quantity": 1}]));
    archive_part(&buhin, &a);
    let line = |part: &str| json!({"lines": [{"part_id": part, "quantity": 2}]});
    is_archived(&buhin, "bom_set_lines", line(&a));
    // The way out when an archived part is in the way.
    let removal = json!({"part_ids": [a]});
    let output = call(&buhin, "bom_remove_lines", of_lamp(removal.clone())).unwrap();
    assert_eq!(output["removed"], 1);

    archive_lamp(&buhin);
    is_archived(&buhin, "bom_set_lines", line(&b));
    is_archived(&buhin, "bom_remove_lines", removal.clone());
    needs_a_project(&buhin, "bom_set_lines", line(&b));
    needs_a_project(&buhin, "bom_remove_lines", removal);
    assert_store_consistent(home.home());
}

#[test]
fn lines_are_removed() {
    let (home, buhin) = lamp();
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|name| add_part(&buhin, name, 5));
    let input = [&a, &b, &d].map(|part| json!({"part_id": part, "quantity": 1}));
    set(&buhin, json!(input));
    allocate(&buhin, json!({}));
    let movements = number(&home, MOVEMENTS);
    let input = of_lamp(json!({"part_ids": [a, c, a, UNKNOWN]}));
    let output = call(&buhin, "bom_remove_lines", input).unwrap();
    assert_eq!(
        (&output["removed"], &output["total"]),
        (&json!(1), &json!(2))
    );
    assert_eq!(output["slug"], "lamp");
    let left = lines(&buhin);
    assert_eq!(
        (&left[0]["part_id"], &left[1]["part_id"]),
        (&json!(b), &json!(d))
    );
    // The project keeps what it took.
    assert_eq!(number(&home, MOVEMENTS), movements);
    let project = call(&buhin, "project_get", json!({"project": "lamp"})).unwrap();
    assert_eq!(output["project_id"], project["project"]["id"]);
    assert_eq!(project["allocations"].as_array().unwrap().len(), 3);

    let input = of_lamp(json!({"part_ids": ["a"]}));
    rejects(&buhin, "bom_remove_lines", input, "part_ids.0");
    assert_store_consistent(home.home());
}

#[test]
fn a_change_stays_in_its_project() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 0);
    add_project(&buhin, "robot");
    let input = json!({
        "project": "robot", "lines": [{"part_id": part, "quantity": 7, "refs": "R7"}],
    });
    call(&buhin, "bom_set_lines", input).unwrap();
    let robot = || call(&buhin, "bom_get", json!({"project": "robot"})).unwrap();
    let before = robot();
    assert_eq!(before["bom"]["lines"][0]["quantity"], 7);

    let output = set(&buhin, json!([{"part_id": part, "quantity": 1}]));
    assert_eq!((&output["added"], &output["total"]), (&json!(1), &json!(1)));
    let output = set(&buhin, json!([{"part_id": part, "quantity": 2}]));
    assert_eq!(output["changed"], 1);
    assert_eq!(lines(&buhin)[0]["quantity"], 2);
    assert_eq!(robot(), before);

    let input = of_lamp(json!({"part_ids": [part]}));
    let output = call(&buhin, "bom_remove_lines", input).unwrap();
    assert_eq!(
        (&output["removed"], &output["total"]),
        (&json!(1), &json!(0))
    );
    assert_eq!(robot(), before);
    assert_store_consistent(home.home());
}

#[test]
fn a_replay_does_not_undo_a_later_change() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 0);
    let one = of_lamp(json!({"lines": [{"part_id": part, "quantity": 1}]}));
    let first = buhin
        .call("bom_set_lines", one.clone(), &keyed("k"))
        .unwrap();
    set(&buhin, json!([{"part_id": part, "quantity": 2}]));
    let mut again = buhin.call("bom_set_lines", one, &keyed("k")).unwrap();
    assert_eq!(again["replayed"].take(), true);
    assert_eq!(again["added"], first["added"]);
    assert_eq!(lines(&buhin)[0]["quantity"], 2);

    let removal = of_lamp(json!({"part_ids": [part]}));
    buhin
        .call("bom_remove_lines", removal.clone(), &keyed("k"))
        .unwrap();
    set(&buhin, json!([{"part_id": part, "quantity": 3}]));
    let again = buhin
        .call("bom_remove_lines", removal, &keyed("k"))
        .unwrap();
    assert_eq!(
        (&again["replayed"], &again["removed"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(lines(&buhin)[0]["quantity"], 3);
    assert_store_consistent(home.home());
}

#[test]
fn the_bom_is_not_an_edit_of_the_project() {
    let (home, buhin) = lamp();
    sql(&home, &format!("UPDATE projects SET updated_at = '{PAST}'"));
    let part = add_part(&buhin, "a", 1);
    set(&buhin, json!([{"part_id": part, "quantity": 1}]));
    allocate(&buhin, json!({}));
    let input = of_lamp(json!({"part_ids": [part]}));
    call(&buhin, "bom_remove_lines", input).unwrap();
    let project = call(&buhin, "project_get", json!({"project": "lamp"})).unwrap();
    assert_eq!(project["project"]["revision"], 1);
    assert_eq!(project["project"]["updated_at"], PAST);
    assert_store_consistent(home.home());
}

#[test]
fn the_costed_bom_has_what_the_store_knows() {
    let (home, buhin) = lamp();
    let input = json!({
        "name": "10k resistor", "category": "resistor", "manufacturer": "Acme", "mpn": "R10K",
        "package": "0805", "initial_stock": 6,
    });
    let output = call(&buhin, "part_create", input).unwrap();
    let resistor = output["part"]["id"].as_str().unwrap();
    let wire = add_part_in_mm(&buhin, "Wire", 1);
    let [nut, led] = [("Nut", 100), ("LED", 0)].map(|(name, stock)| add_part(&buhin, name, stock));
    let input = json!({
        "part_id": resistor, "supplier": "LCSC", "sku": "C1", "url": "https://example.com/1",
        "currency": "USD", "pack_qty": 10, "moq": 12,
        "prices": [{"min_qty": 10, "pack_price": "1.20"}],
    });
    let output = call(&buhin, "offer_set", input).unwrap();
    let resistor_offer = output["offer"]["id"].as_str().unwrap();
    let led_offer = add_offer(&buhin, &led, "Mouser", "EUR", "0.30");
    let led_other = add_offer(&buhin, &led, "LCSC", "USD", "0.10");
    let nut_offer = add_offer(&buhin, &nut, "LCSC", "USD", "0.05");
    set(
        &buhin,
        json!([
            {"part_id": wire, "quantity": 2},
            {"part_id": nut, "quantity": 1},
            {"part_id": led, "quantity": 1, "offer_id": led_offer},
            {"part_id": resistor, "quantity": 4, "refs": "R1-R4", "notes": "1 %"},
        ]),
    );
    stock(&buhin, "stock_remove", "use", resistor, 5);
    stock(&buhin, "stock_add", "return", resistor, 2);
    // What another project uses is not allocated to this one.
    add_project(&buhin, "robot");
    let input = json!({"part_id": nut, "quantity": 1, "reason": "use", "project": "robot"});
    call(&buhin, "stock_remove", input).unwrap();

    let output = get(&buhin, json!({"builds": 3}));
    let id = &call(&buhin, "project_get", json!({"project": "lamp"})).unwrap()["project"]["id"];
    assert_eq!(
        output["project"],
        json!({"id": id, "slug": "lamp", "name": "Desk lamp", "status": "active"})
    );
    assert_eq!(
        output["bom"],
        json!({
            "currency": "USD",
            "lines": [
                {
                    "part_id": resistor, "name": "10k resistor", "manufacturer": "Acme",
                    "mpn": "R10K", "package": "0805", "stock_unit": "pcs", "quantity": 4,
                    "refs": "R1-R4", "notes": "1 %", "required": 12, "allocated": 3,
                    "on_hand": 3, "shortage": 6, "offer_id": resistor_offer, "supplier": "LCSC",
                    "sku": "C1", "url": "https://example.com/1", "currency": "USD",
                    "unit_price": "0.12", "line_cost": "1.44", "buy_qty": 20, "buy_cost": "2.4",
                },
                {
                    "part_id": led, "name": "LED", "stock_unit": "pcs", "quantity": 1,
                    "required": 3, "allocated": 0, "on_hand": 0, "shortage": 3,
                    "offer_id": led_offer, "pinned_offer_id": led_offer, "supplier": "Mouser",
                    "currency": "EUR", "unit_price": "0.3", "line_cost": "0.9", "buy_qty": 3,
                    "buy_cost": "0.9",
                    "alternatives": [{
                        "offer_id": led_other, "supplier": "LCSC", "currency": "USD",
                        "unit_price": "0.1", "line_cost": "0.3", "buy_qty": 3, "buy_cost": "0.3",
                    }],
                },
                {
                    "part_id": nut, "name": "Nut", "stock_unit": "pcs", "quantity": 1,
                    "required": 3, "allocated": 0, "on_hand": 99, "shortage": 0,
                    "offer_id": nut_offer, "supplier": "LCSC", "currency": "USD",
                    "unit_price": "0.05", "line_cost": "0.15", "buy_qty": 0, "buy_cost": "0",
                },
                {
                    "part_id": wire, "name": "Wire", "stock_unit": "mm", "quantity": 2,
                    "required": 6, "allocated": 0, "on_hand": 1, "shortage": 5, "buy_qty": 5,
                    "unpriced": true,
                },
            ],
            "material_cost": {"EUR": "0.9", "USD": "1.59"},
            "buy_cost": {"EUR": "0.9", "USD": "2.4"},
            "unpriced_lines": 1, "short_lines": 3,
        })
    );
    // One build when nothing is said.
    let output = get(&buhin, json!({}));
    assert_eq!(output, get(&buhin, json!({"builds": 1})));
    assert_eq!(output["bom"]["lines"][0]["required"], 4);
    assert_store_consistent(home.home());
}

#[test]
fn lines_are_in_the_order_of_names_then_ids() {
    let (home, buhin) = lamp();
    let twin = || {
        let input = json!({"name": "c", "category": "other", "allow_duplicate": true});
        let output = call(&buhin, "part_create", input).unwrap();
        output["part"]["id"].as_str().unwrap().to_owned()
    };
    let mut twins = [twin(), twin(), twin()];
    let [d, b, a] = ["D", "b", "A"].map(|name| add_part(&buhin, name, 0));
    let input: Vec<_> = [&d, &twins[2], &b, &twins[0], &a, &twins[1]]
        .map(|part| json!({"part_id": part, "quantity": 1}))
        .into();
    set(&buhin, json!(input));
    twins.sort_unstable();
    let [first, second, third] = &twins;
    for _ in 0..2 {
        let lines = lines(&buhin);
        let ids: Vec<_> = lines
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line["part_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, [&a, &b, first, second, third, &d]);
    }
    assert_store_consistent(home.home());
}

#[test]
fn the_request_then_the_project_choose_the_currency() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 0);
    let usd = add_offer(&buhin, &part, "LCSC", "USD", "1");
    let eur = add_offer(&buhin, &part, "Mouser", "EUR", "2");
    set(
        &buhin,
        json!([{"part_id": part, "quantity": 1, "offer_id": eur}]),
    );
    retire(&buhin, &eur);
    let bom = get(&buhin, json!({}))["bom"].take();
    assert_eq!(bom["lines"][0]["offer_id"], *usd);
    assert_eq!(bom["lines"][0]["pinned_offer_id"], *eur);
    let warnings = bom["warnings"].as_array().unwrap();
    assert!(warnings[0].as_str().unwrap().contains(&eur), "{warnings:?}");

    let eur = add_offer(&buhin, &part, "TME", "EUR", "3");
    set(&buhin, json!([{"part_id": part, "quantity": 1}]));
    // One offer in each: the first of the alphabet, unless someone chooses.
    assert_eq!(lines(&buhin)[0]["offer_id"], *eur);
    let input = of_lamp(json!({"patch": {"currency": "USD"}}));
    call(&buhin, "project_update", input).unwrap();
    assert_eq!(lines(&buhin)[0]["offer_id"], *usd);
    let bom = get(&buhin, json!({"currency": "EUR"}))["bom"].take();
    assert_eq!(bom["lines"][0]["offer_id"], *eur);
    assert_store_consistent(home.home());
}

#[test]
fn of_two_offers_that_cost_the_same_the_earlier_one_is_selected() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 0);
    let [_, earlier] = ["LCSC", "Mouser"].map(|name| add_offer(&buhin, &part, name, "USD", "1"));
    // Its id is the later one.
    let change = format!("UPDATE offers SET created_at = '{PAST}' WHERE id = '{earlier}'");
    sql(&home, &change);
    // The index has the suppliers in the order of the offers, so an edit has to renew it.
    let edit = json!({"part_id": part, "patch": {"notes": "n"}});
    call(&buhin, "part_update", edit).unwrap();
    set(&buhin, json!([{"part_id": part, "quantity": 1}]));
    assert_eq!(lines(&buhin)[0]["offer_id"], *earlier);
    assert_store_consistent(home.home());
}

#[test]
fn a_large_bom_is_read_quickly() {
    const LINES: usize = 500;
    let (home, buhin) = lamp();
    let mut bom = Vec::new();
    for index in 0..LINES {
        let offers = ["LCSC", "Mouser", "Example"].map(|supplier| {
            json!({
                "supplier": supplier, "currency": "USD",
                "prices": [{"min_qty": 1, "pack_price": "1.5"}],
            })
        });
        let input = json!({"name": format!("part {index}"), "category": "other", "offers": offers});
        let output = call(&buhin, "part_create", input).unwrap();
        bom.push(json!({"part_id": output["part"]["id"], "quantity": 2}));
    }
    set(&buhin, json!(bom));
    let start = Instant::now();
    let output = get(&buhin, json!({}));
    let taken = start.elapsed();
    println!("a BOM of {LINES} lines took {taken:?}");
    assert_eq!(output["bom"]["lines"].as_array().unwrap().len(), LINES);
    assert_eq!(output["bom"]["material_cost"], json!({"USD": "1500"}));
    assert!(taken < Duration::from_secs(5), "{taken:?}");
    assert_store_consistent(home.home());
}

#[test]
fn empty_and_archived_boms_can_be_read() {
    let (home, buhin) = lamp();
    let empty = json!({"unpriced_lines": 0, "short_lines": 0});
    assert_eq!(get(&buhin, json!({}))["bom"], empty);
    let part = add_part(&buhin, "a", 0);
    set(&buhin, json!([{"part_id": part, "quantity": 1}]));
    archive_part(&buhin, &part);
    archive_lamp(&buhin);
    let output = get(&buhin, json!({}));
    assert_eq!(output["project"]["status"], "archived");
    assert_eq!(output["bom"]["lines"].as_array().unwrap().len(), 1);
    export(&buhin, "csv", json!({}));
    assert_store_consistent(home.home());
}

#[test]
fn bad_requests_for_a_bom_are_refused() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 0);
    set(&buhin, json!([{"part_id": part, "quantity": 1}]));
    for (field, more) in [
        ("builds", json!({"builds": 0})),
        ("builds", json!({"builds": 1_000_000_001})),
        ("currency", json!({"currency": "dollars"})),
    ] {
        rejects(&buhin, "bom_get", of_lamp(more.clone()), field);
        let mut input = of_lamp(more);
        input["format"] = json!("csv");
        rejects(&buhin, "bom_export", input, field);
    }
    let input = of_lamp(json!({"format": "pdf"}));
    rejects(&buhin, "bom_export", input, "format");
    needs_a_project(&buhin, "bom_get", json!({}));
    needs_a_project(&buhin, "bom_export", json!({"format": "json"}));
    assert_store_consistent(home.home());
}

/// Exports the BOM of `lamp` and returns its text, after checking the rest.
#[track_caller]
fn export(buhin: &Buhin, format: &str, more: Value) -> String {
    let mut input = of_lamp(more);
    input["format"] = json!(format);
    let mut output = call(buhin, "bom_export", input).unwrap();
    let content = output["content"].take();
    let (filename, media_type) = match format {
        "csv" => ("lamp-bom.csv", "text/csv"),
        "markdown" => ("lamp-bom.md", "text/markdown"),
        _ => ("lamp-bom.json", "application/json"),
    };
    assert_eq!(
        output,
        json!({
            "format": format, "filename": filename, "media_type": media_type, "content": null,
        })
    );
    content.as_str().unwrap().to_owned()
}

#[test]
fn the_bom_is_exported_as_text() {
    let (home, buhin) = lamp();
    let formula = add_part(&buhin, "=1+1", 1);
    let piped = add_part(&buhin, "a|b", 0);
    add_offer(&buhin, &piped, "LCSC", "USD", "0.5");
    add_offer(&buhin, &piped, "Mouser", "EUR", "0.5");
    set(
        &buhin,
        json!([
            {"part_id": formula, "quantity": 1},
            {"part_id": piped, "quantity": 2, "refs": "D1, D2"},
        ]),
    );
    let more = json!({"builds": 3, "currency": "USD"});
    assert_eq!(
        export(&buhin, "csv", more.clone()),
        "refs,name,manufacturer,mpn,package,quantity,required,allocated,on_hand,shortage,\
         supplier,sku,url,currency,unit_price,line_cost,buy_qty,buy_cost,notes\r\n\
         ,'=1+1,,,,1,3,0,1,2,,,,,,,2,,\r\n\
         \"D1, D2\",a|b,,,,2,6,0,0,6,LCSC,,,USD,0.5,3,6,3,\r\n"
    );
    let markdown = export(&buhin, "markdown", more.clone());
    assert!(
        markdown.starts_with("# BOM: Desk lamp (lamp)\n\n"),
        "{markdown}"
    );
    let row = "| D1, D2 | a\\|b |  | 2 | 6 | LCSC |  | 0.5 USD | 3 USD | 6 | 3 USD |\n";
    assert!(markdown.contains(row), "{markdown}");
    let json: Value = serde_json::from_str(&export(&buhin, "json", more.clone())).unwrap();
    assert_eq!(json, get(&buhin, more)["bom"]);
    assert_store_consistent(home.home());
}

#[test]
fn a_line_without_a_price_names_its_supplier() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 1);
    let input = json!({
        "part_id": part, "supplier": "LCSC", "sku": "C1", "url": "https://example.com/1",
        "currency": "USD",
    });
    let output = call(&buhin, "offer_set", input).unwrap();
    let first = output["offer"]["id"].as_str().unwrap();
    let input = json!({"part_id": part, "supplier": "Mouser", "currency": "EUR"});
    let output = call(&buhin, "offer_set", input).unwrap();
    let second = output["offer"]["id"].as_str().unwrap();
    set(
        &buhin,
        json!([{"part_id": part, "quantity": 3, "refs": "R1"}]),
    );

    let bom = get(&buhin, json!({}))["bom"].take();
    let line = json!({
        "part_id": part, "name": "a", "stock_unit": "pcs", "quantity": 3, "refs": "R1",
        "required": 3, "allocated": 0, "on_hand": 1, "shortage": 2, "offer_id": first,
        "supplier": "LCSC", "sku": "C1", "url": "https://example.com/1", "buy_qty": 2,
        "unpriced": true,
        "alternatives": [
            {"offer_id": second, "supplier": "Mouser", "currency": "EUR", "buy_qty": 2},
        ],
    });
    assert_eq!(
        bom,
        json!({"lines": [line], "unpriced_lines": 1, "short_lines": 1})
    );
    let csv = export(&buhin, "csv", json!({}));
    assert_eq!(
        csv.lines().nth(1),
        Some("R1,a,,,,3,3,0,1,2,LCSC,C1,https://example.com/1,,,,2,,")
    );
    let markdown = export(&buhin, "markdown", json!({}));
    let row = "| R1 | a |  | 3 | 2 | LCSC | C1 |  |  | 2 |  |\n";
    assert!(markdown.contains(row), "{markdown}");
    let json: Value = serde_json::from_str(&export(&buhin, "json", json!({}))).unwrap();
    assert_eq!(json, bom);

    // The pinned offer is named instead of the first one.
    set(
        &buhin,
        json!([{"part_id": part, "quantity": 3, "offer_id": second}]),
    );
    let line = lines(&buhin)[0].take();
    assert_eq!(
        (&line["offer_id"], &line["supplier"]),
        (&json!(second), &json!("Mouser"))
    );
    assert_eq!(line["alternatives"][0]["offer_id"], first);
    assert_store_consistent(home.home());
}

#[test]
fn the_amounts_of_an_alternative_are_optional_in_the_schema() {
    let operation = buhin_core::ops::registry().get("bom_get").unwrap();
    let line = "/properties/bom/properties/lines/items/properties/alternatives/items";
    let quote = operation.output_schema.pointer(line).unwrap();
    assert_eq!(
        quote["required"],
        json!(["offer_id", "supplier", "currency", "buy_qty"])
    );
    for amount in ["unit_price", "line_cost", "buy_cost"] {
        assert!(quote["properties"].get(amount).is_some(), "{amount}");
    }
}

#[test]
fn a_bom_with_costs_out_of_range_is_read_and_exported() {
    let (home, buhin) = lamp();
    let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(|name| add_part(&buhin, name, 0));
    // One more than fits; the other offer of `b` is in range.
    let dear = add_offer(&buhin, &a, "LCSC", "USD", "500000001");
    let left_out = add_offer(&buhin, &b, "LCSC", "USD", "500000001");
    let other = add_offer(&buhin, &b, "Mouser", "EUR", "1.5");
    // Each fits, but not their sum.
    add_offer(&buhin, &c, "LCSC", "USD", "400000000");
    add_offer(&buhin, &d, "LCSC", "USD", "400000000");
    let input = [&a, &b, &c, &d, &e].map(|part| json!({"part_id": part, "quantity": 2}));
    set(&buhin, json!(input));

    let bom = get(&buhin, json!({}))["bom"].take();
    let lines = &bom["lines"];
    assert_eq!(lines[0]["unpriced"], true);
    assert_eq!(lines[0]["offer_id"], *dear);
    assert_eq!(lines[0].get("alternatives"), None);
    assert_eq!(lines[1]["offer_id"], *other);
    assert_eq!(
        lines[1]["alternatives"],
        json!([{"offer_id": left_out, "supplier": "LCSC", "currency": "USD", "buy_qty": 2}])
    );
    for index in [0, 1] {
        let warnings = lines[index]["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].as_str().unwrap().contains("offer of LCSC"));
    }
    assert_eq!(lines[2]["line_cost"], "800000000");
    for total in ["material_cost", "buy_cost"] {
        assert_eq!(bom[total], json!({"EUR": "3"}));
    }
    assert_eq!(bom["unpriced_lines"], 2);
    let warnings = bom["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 4, "{warnings:?}");
    assert!(warnings[0].as_str().unwrap().starts_with("a: "));
    assert!(warnings[1].as_str().unwrap().starts_with("b: "));

    let csv = export(&buhin, "csv", json!({}));
    let row = "\r\n,a,,,,2,2,0,0,2,LCSC,,,,,,2,,\r\n";
    assert!(csv.contains(row), "{csv}");
    let markdown = export(&buhin, "markdown", json!({}));
    assert!(markdown.contains("- Material cost: 3 EUR\n- Buy cost: 3 EUR\n"));
    let json: Value = serde_json::from_str(&export(&buhin, "json", json!({}))).unwrap();
    assert_eq!(json, bom);

    // The largest number of builds still has a required quantity that fits.
    set(&buhin, json!([{"part_id": e, "quantity": 1_000_000_000}]));
    let output = get(&buhin, json!({"builds": 1_000_000_000}));
    assert_eq!(
        output["bom"]["lines"][4]["required"],
        1_000_000_000_000_000_000_i64
    );
    assert_store_consistent(home.home());
}

#[test]
fn a_cost_out_of_range_does_not_change_an_allocation() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 5);
    let offer = add_offer(&buhin, &part, "LCSC", "USD", "1000000000");
    set(
        &buhin,
        json!([{"part_id": part, "quantity": 2, "offer_id": offer}]),
    );
    let line = lines(&buhin)[0].take();
    assert_eq!(
        (&line["unpriced"], &line["offer_id"]),
        (&json!(true), &json!(offer))
    );
    assert_eq!(line["pinned_offer_id"], *offer);
    let output = allocate(&buhin, json!({}));
    assert_eq!(output["fully_allocated"], true);
    assert_eq!(output["movements"][0]["quantity"], -2);
    assert_eq!(output["movements"][0]["offer_id"], *offer);
    assert_eq!(on_hand(&buhin, &part), 3);
    assert_store_consistent(home.home());
}

/// From 1 to `most`, often small and often the most.
fn up_to(most: i64) -> impl Strategy<Value = i64> {
    prop_oneof![1..=10_i64, 1..=most, Just(most)]
}

/// The fields of an offer, without its supplier.
fn any_offer() -> impl Strategy<Value = Value> {
    let limit = || up_to(1_000_000_000);
    (
        prop::sample::select(vec!["EUR", "USD"]),
        limit(),
        limit(),
        prop::collection::btree_map(limit(), limit(), 0..3),
    )
        .prop_map(|(currency, pack_qty, moq, prices)| {
            let prices: Vec<_> = prices
                .iter()
                .map(|(min_qty, price)| json!({"min_qty": min_qty, "pack_price": price}))
                .collect();
            json!({"currency": currency, "pack_qty": pack_qty, "moq": moq, "prices": prices})
        })
}

proptest! {
    // Each case has a store of its own.
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(32) })]

    #[test]
    fn every_bom_that_can_be_saved_can_be_read(
        parts in prop::collection::vec(
            (
                up_to(1_000_000_000),
                0..20_i64,
                prop::option::of(0..4_usize),
                prop::collection::vec(any_offer(), 0..4),
            ),
            1..6,
        ),
    ) {
        let (home, buhin) = lamp();
        let mut lines = Vec::new();
        for (index, (quantity, stock, pin, offers)) in parts.into_iter().enumerate() {
            let part = add_part(&buhin, &format!("part {index}"), stock);
            let mut ids = Vec::new();
            for (number, mut offer) in offers.into_iter().enumerate() {
                offer["part_id"] = json!(part);
                offer["supplier"] = json!(format!("Shop {number}"));
                let output = call(&buhin, "offer_set", offer).unwrap();
                ids.push(output["offer"]["id"].clone());
            }
            let pin = pin.and_then(|pin| ids.get(pin));
            lines.push(json!({"part_id": part, "quantity": quantity, "offer_id": pin}));
        }
        let count = lines.len();
        set(&buhin, json!(lines));
        // Reading it back checks that every amount is one that is accepted.
        let output: BomGetOutput = serde_json::from_value(get(&buhin, json!({}))).unwrap();
        prop_assert_eq!(output.bom.lines.len(), count);
        assert_store_consistent(home.home());
    }
}

#[test]
fn a_bom_is_allocated_once() {
    let (home, buhin) = lamp();
    let [a, b] = [("a", 10), ("b", 6)].map(|(name, stock)| add_part(&buhin, name, stock));
    set(
        &buhin,
        json!([{"part_id": b, "quantity": 3}, {"part_id": a, "quantity": 4}]),
    );
    let mut output = allocate(&buhin, json!({}));
    let project = &call(&buhin, "project_get", json!({"project": "lamp"})).unwrap()["project"];
    for (index, part, quantity, balance) in [(0, &a, -4, 6), (1, &b, -3, 3)] {
        let movement = output["movements"][index].take();
        let log = call(&buhin, "stock_log", json!({"part_id": part})).unwrap();
        assert_eq!(movement["id"], log["items"][0]["id"], "{log}");
        assert_eq!(movement["part_id"], **part);
        assert_eq!(movement["quantity"], quantity);
        assert_eq!(movement["reason"], "use");
        assert_eq!(movement["project_id"], project["id"]);
        assert_eq!(movement["balance_after"], balance);
        assert_eq!(movement.get("offer_id"), None);
        assert_eq!(on_hand(&buhin, part), balance);
    }
    assert_eq!(
        output,
        json!({"movements": [null, null], "fully_allocated": true})
    );

    let nothing = json!({"fully_allocated": true});
    assert_eq!(allocate(&buhin, json!({})), nothing);
    // `builds` is the total.
    let output = allocate(&buhin, json!({"builds": 2}));
    assert_eq!(output["movements"][0]["quantity"], -4);
    assert_eq!(output["movements"][1]["quantity"], -3);
    assert_eq!(allocate(&buhin, json!({"builds": 2})), nothing);
    // More than needed is no reason to give something back.
    assert_eq!(allocate(&buhin, json!({"builds": 1})), nothing);
    assert_eq!((on_hand(&buhin, &a), on_hand(&buhin, &b)), (2, 0));
    assert_store_consistent(home.home());
}

#[test]
fn the_movements_of_one_allocation_have_rising_ids() {
    let (home, buhin) = lamp();
    // Given in another order than that of the lines, which is by name.
    let input: Vec<_> = (0..20)
        .map(|i| add_part(&buhin, &format!("part {:02}", i * 7 % 20), 1))
        .map(|part| json!({"part_id": part, "quantity": 1}))
        .collect();
    set(&buhin, json!(input));
    let lines = lines(&buhin);
    let mut movements = allocate(&buhin, json!({}))["movements"].take();
    let movements = movements.as_array_mut().unwrap();
    movements.sort_by_key(|movement| movement["id"].as_str().unwrap().to_owned());
    let parts = |items: &[Value]| -> Vec<Value> {
        items.iter().map(|item| item["part_id"].clone()).collect()
    };
    assert_eq!(parts(movements), parts(lines.as_array().unwrap()));
    assert_store_consistent(home.home());
}

#[test]
fn a_short_bom_moves_nothing_or_what_is_there() {
    let (home, buhin) = lamp();
    let [enough, none] =
        [("enough", 10), ("none", 0)].map(|(name, stock)| add_part(&buhin, name, stock));
    let some = add_part_in_mm(&buhin, "some", 2);
    let lines = [&enough, &none, &some].map(|part| json!({"part_id": part, "quantity": 5}));
    set(&buhin, json!(lines));
    let movements = number(&home, MOVEMENTS);
    let shortages = json!([
        {
            "part_id": none, "name": "none", "stock_unit": "pcs", "requested": 5, "on_hand": 0,
            "shortage": 5,
        },
        {
            "part_id": some, "name": "some", "stock_unit": "mm", "requested": 5, "on_hand": 2,
            "shortage": 3,
        },
    ]);
    let error = fails(
        &buhin,
        "bom_allocate",
        of_lamp(json!({})),
        "insufficient_stock",
    );
    assert_eq!(error.details()["shortages"], shortages);
    // The first advice is not to record stock that may not exist.
    let hint = error.hint().unwrap();
    assert!(hint.starts_with("Send `partial: true`"), "{hint}");
    assert!(
        hint.ends_with("with `stock_add` and the reason `purchase`."),
        "{hint}"
    );
    assert_eq!(number(&home, MOVEMENTS), movements);

    let output = allocate(&buhin, json!({"partial": true}));
    assert_eq!(output["shortages"], shortages);
    assert_eq!(output["fully_allocated"], false);
    let taken: Vec<_> = output["movements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|movement| &movement["quantity"])
        .collect();
    assert_eq!(taken, [-5, -2]);
    assert_eq!((on_hand(&buhin, &enough), on_hand(&buhin, &some)), (5, 0));

    for (part, quantity) in [(&none, 5), (&some, 4)] {
        stock(&buhin, "stock_add", "purchase", part, quantity);
    }
    let output = allocate(&buhin, json!({"partial": true}));
    assert_eq!(output["fully_allocated"], true);
    assert_eq!(output.get("shortages"), None);
    assert_eq!((on_hand(&buhin, &none), on_hand(&buhin, &some)), (0, 1));
    assert_store_consistent(home.home());
}

#[test]
fn returned_stock_is_taken_again() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 10);
    set(&buhin, json!([{"part_id": part, "quantity": 5}]));
    allocate(&buhin, json!({}));
    stock(&buhin, "stock_add", "return", &part, 2);
    assert_eq!(on_hand(&buhin, &part), 7);
    let output = allocate(&buhin, json!({}));
    assert_eq!(output["movements"][0]["quantity"], -2);
    assert_eq!(on_hand(&buhin, &part), 5);
    assert_store_consistent(home.home());
}

#[test]
fn the_movement_names_the_pinned_offer() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 10);
    let offer = add_offer(&buhin, &part, "LCSC", "USD", "1");
    set(
        &buhin,
        json!([{"part_id": part, "quantity": 1, "offer_id": offer}]),
    );
    let output = allocate(&buhin, json!({}));
    assert_eq!(output["movements"][0]["offer_id"], *offer);
    // What the parts cost when they were bought is not known.
    assert_eq!(output["movements"][0].get("unit_cost"), None);
    retire(&buhin, &offer);
    let output = allocate(&buhin, json!({"builds": 2}));
    assert_eq!(output["movements"][0]["quantity"], -1);
    assert_eq!(output["movements"][0].get("offer_id"), None);
    assert_store_consistent(home.home());
}

#[test]
fn an_allocation_needs_a_key_and_is_replayed() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 10);
    set(&buhin, json!([{"part_id": part, "quantity": 3}]));
    let error = buhin
        .call("bom_allocate", of_lamp(json!({})), &CallMeta::default())
        .unwrap_err();
    assert_eq!(error.code().as_str(), "idempotency_key_required");

    let first = buhin
        .call("bom_allocate", of_lamp(json!({})), &keyed("k"))
        .unwrap();
    // It would take the difference if it ran again.
    set(&buhin, json!([{"part_id": part, "quantity": 4}]));
    let defaults = of_lamp(json!({"builds": 1, "partial": false}));
    let mut again = buhin.call("bom_allocate", defaults, &keyed("k")).unwrap();
    assert_eq!(
        again.as_object_mut().unwrap().remove("replayed"),
        Some(json!(true))
    );
    assert_eq!(again, first);
    assert_eq!(on_hand(&buhin, &part), 7);
    let error = buhin
        .call("bom_allocate", of_lamp(json!({"builds": 2})), &keyed("k"))
        .unwrap_err();
    assert_eq!(error.code().as_str(), "idempotency_conflict");
    assert_store_consistent(home.home());
}

#[test]
fn archived_records_are_not_allocated() {
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", 3);
    set(&buhin, json!([{"part_id": part, "quantity": 3}]));
    allocate(&buhin, json!({}));
    archive_part(&buhin, &part);
    // Nothing is needed of it.
    assert_eq!(allocate(&buhin, json!({}))["fully_allocated"], true);
    // Refused even when there is nothing to take.
    is_archived(&buhin, "bom_allocate", json!({"builds": 2}));
    is_archived(
        &buhin,
        "bom_allocate",
        json!({"builds": 2, "partial": true}),
    );
    archive_lamp(&buhin);
    is_archived(&buhin, "bom_allocate", json!({}));
    needs_a_project(&buhin, "bom_allocate", json!({}));
    assert_store_consistent(home.home());
}

#[test]
fn an_empty_bom_is_allocated() {
    let (home, buhin) = lamp();
    let output = allocate(&buhin, json!({}));
    assert_eq!(output, json!({"fully_allocated": true}));
    assert_store_consistent(home.home());
}

#[test]
fn the_number_of_builds_has_a_limit() {
    const MOST: i64 = 1_000_000_000;
    let (home, buhin) = lamp();
    let part = add_part(&buhin, "a", MOST);
    stock(&buhin, "stock_add", "purchase", &part, MOST);
    set(&buhin, json!([{"part_id": part, "quantity": 2}]));
    // The last one is within the range, but one movement cannot be that large.
    for builds in [0, MOST + 1, MOST / 2 + 1] {
        let input = of_lamp(json!({"builds": builds}));
        rejects(&buhin, "bom_allocate", input, "builds");
    }
    let input = of_lamp(json!({"builds": MOST / 2 + 1}));
    let error = fails(&buhin, "bom_allocate", input, "invalid_input");
    assert!(error.hint().unwrap().contains("fewer builds"));
    allocate(&buhin, json!({"builds": MOST / 2}));
    assert_eq!(on_hand(&buhin, &part), MOST);
    // The largest BOM of all is short, not an overflow.
    set(&buhin, json!([{"part_id": part, "quantity": MOST}]));
    let input = of_lamp(json!({"builds": MOST}));
    let error = fails(&buhin, "bom_allocate", input, "insufficient_stock");
    assert_eq!(
        error.details()["shortages"][0]["requested"],
        MOST * MOST - MOST
    );
    assert_store_consistent(home.home());
}

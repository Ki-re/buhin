#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use buhin_core::Buhin;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::{Value, json};

use common::{add_part, add_project, call, fails, number, on_hand, rejects, sql};

const UNKNOWN: &str = "0193f1c0-0000-7000-8000-000000000001";
const OFFER: &str = "0193f1c0-0000-7000-8000-00000000000a";

/// Gives the part an offer with the id `OFFER`.
fn add_offer(home: &TestHome, part: &str) {
    let at = "2026-12-24T10:00:00.000Z";
    sql(
        home,
        &format!(
            "BEGIN;
             INSERT INTO suppliers VALUES ('{UNKNOWN}', 'LCSC', 'lcsc', '{at}', '{at}');
             INSERT INTO offers (id, part_id, supplier_id, sku, sku_key, ident_key, currency,
               created_at, updated_at)
               VALUES ('{OFFER}', '{part}', '{UNKNOWN}', 'C1', 'C1', 's:C1', 'USD', '{at}', '{at}');
             UPDATE parts_fts SET body = body || char(10) || 'LCSC' || char(10) || 'C1'
               WHERE rowid = (SELECT seq FROM parts WHERE id = '{part}');
             COMMIT;"
        ),
    );
}

/// `input` with the fields of `more`.
fn with(input: &Value, more: Value) -> Value {
    let mut input = input.clone();
    let fields = input.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    input
}

/// Checks the errors both operations have in common. `input` is valid.
fn rejects_what_no_movement_accepts(home: &TestHome, buhin: &Buhin, op: &str, input: &Value) {
    for (field, more) in [
        ("quantity", json!({"quantity": 0})),
        ("quantity", json!({"quantity": -1})),
        ("quantity", json!({"quantity": 1_000_000_001})),
        ("quantity", json!({"quantity": 1.5})),
        ("note", json!({"note": "a".repeat(10_001)})),
        ("reason", json!({"reason": "import"})),
        ("part_id", json!({"part_id": "1"})),
    ] {
        rejects(buhin, op, with(input, more), field);
    }
    for (kind, more) in [
        ("part", json!({"part_id": UNKNOWN})),
        ("project", json!({"project": "unknown"})),
    ] {
        let error = fails(buhin, op, with(input, more), "not_found");
        assert_eq!(error.details()["kind"], kind);
    }

    add_project(buhin, "closed");
    sql(
        home,
        "UPDATE projects SET status = 'archived' WHERE slug = 'closed'",
    );
    let error = fails(
        buhin,
        op,
        with(input, json!({"project": "closed"})),
        "conflict",
    );
    assert_eq!(error.details()["reason"], "archived");
    sql(home, "UPDATE parts SET archived_at = created_at");
    let error = fails(buhin, op, input.clone(), "conflict");
    assert_eq!(error.details()["reason"], "archived");
    sql(home, "UPDATE parts SET archived_at = NULL");
}

#[test]
fn every_reason_is_recorded() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let project = add_project(&buhin, "lamp");
    let project_id = project["id"].as_str().unwrap();
    let mut stock = 0;
    for (seq, (op, quantity, reason, project)) in [
        ("stock_add", 10, "purchase", None),
        ("stock_add", 5, "adjust", None),
        ("stock_remove", 4, "use", Some("lamp")),
        ("stock_add", 1, "return", Some(project_id)),
        ("stock_remove", 1, "broken", None),
        ("stock_remove", 2, "lost", None),
        ("stock_remove", 9, "adjust", None),
    ]
    .into_iter()
    .enumerate()
    {
        let mut input = json!({
            "part_id": part, "quantity": quantity, "reason": reason, "note": "n",
        });
        if let Some(project) = project {
            input["project"] = json!(project);
        }
        let output = call(&buhin, op, input).unwrap();
        let signed = if op == "stock_add" {
            quantity
        } else {
            -quantity
        };
        stock += signed;
        let movement = &output["movement"];
        let mut expected = json!({
            "seq": seq + 1, "id": movement["id"], "part_id": part, "quantity": signed,
            "reason": reason, "balance_after": stock, "note": "n", "actor": "tester",
            "created_at": movement["created_at"],
        });
        if project.is_some() {
            expected["project_id"] = json!(project_id);
        }
        assert_eq!(*movement, expected);
        assert_eq!(output["on_hand"], stock);
        assert_eq!(on_hand(&buhin, &part), stock);
    }
    assert_eq!(stock, 0);
    assert_store_consistent(home.home());
}

#[test]
fn a_purchase_records_its_offer_and_cost() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    add_offer(&home, &part);
    let output = call(
        &buhin,
        "stock_add",
        json!({
            "part_id": part, "quantity": 100, "reason": "purchase", "offer_id": OFFER,
            "unit_cost": 0.0021, "currency": "USD",
        }),
    )
    .unwrap();
    assert_eq!(output["movement"]["offer_id"], OFFER);
    assert_eq!(output["movement"]["unit_cost"], "0.0021");
    assert_eq!(output["movement"]["currency"], "USD");
    let query = "SELECT unit_cost_micros FROM stock_movements WHERE offer_id IS NOT NULL";
    assert_eq!(number(&home, query), 2_100);
    assert_store_consistent(home.home());
}

#[test]
fn stock_add_rejects_what_the_ledger_cannot_hold() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 5);
    let other = add_part(&buhin, "b", 0);
    add_offer(&home, &other);
    let valid = json!({"part_id": part, "quantity": 1, "reason": "purchase"});
    for (field, more) in [
        ("project", json!({"reason": "return"})),
        ("currency", json!({"unit_cost": "1"})),
        ("unit_cost", json!({"currency": "USD"})),
        ("unit_cost", json!({"currency": "USD", "unit_cost": "-1"})),
        ("offer_id", json!({"offer_id": OFFER})),
    ] {
        rejects(&buhin, "stock_add", with(&valid, more), field);
    }
    let input = with(&valid, json!({"offer_id": UNKNOWN}));
    let error = fails(&buhin, "stock_add", input, "not_found");
    assert_eq!(error.details()["kind"], "offer");
    rejects_what_no_movement_accepts(&home, &buhin, "stock_add", &valid);
    assert_eq!(on_hand(&buhin, &part), 5);
    assert_eq!(number(&home, "SELECT count(*) FROM stock_movements"), 1);
    assert_store_consistent(home.home());
}

#[test]
fn a_project_returns_at_most_what_it_used() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 10);
    add_project(&buhin, "lamp");
    add_project(&buhin, "robot");
    let input = |quantity, reason, project| json!({"part_id": part, "quantity": quantity, "reason": reason, "project": project});
    call(&buhin, "stock_remove", input(3, "use", "lamp")).unwrap();
    for (quantity, project) in [(4, "lamp"), (1, "robot")] {
        let input = input(quantity, "return", project);
        let error = fails(&buhin, "stock_add", input, "conflict");
        assert_eq!(error.details()["reason"], "return_exceeds_use");
    }
    call(&buhin, "stock_add", input(3, "return", "lamp")).unwrap();
    fails(&buhin, "stock_add", input(1, "return", "lamp"), "conflict");
    assert_eq!(on_hand(&buhin, &part), 10);
    assert_store_consistent(home.home());
}

#[test]
fn stock_remove_rejects_what_the_ledger_cannot_hold() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 5);
    let valid = json!({"part_id": part, "quantity": 1, "reason": "lost"});
    rejects(
        &buhin,
        "stock_remove",
        with(&valid, json!({"reason": "use"})),
        "project",
    );
    rejects_what_no_movement_accepts(&home, &buhin, "stock_remove", &valid);
    let input = with(&valid, json!({"quantity": 6}));
    let error = fails(&buhin, "stock_remove", input, "insufficient_stock");
    assert_eq!(
        error.details()["shortages"],
        json!([{"part_id": part, "requested": 6, "on_hand": 5, "shortage": 1}])
    );
    assert_eq!(on_hand(&buhin, &part), 5);
    assert_eq!(number(&home, "SELECT count(*) FROM stock_movements"), 1);
    assert_store_consistent(home.home());
}

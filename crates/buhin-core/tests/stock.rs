#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use buhin_core::Buhin;
use buhin_core::op::CallMeta;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::{Value, json};

use common::{add_part, add_project, call, fails, keyed, number, on_hand, rejects, sql};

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

#[test]
fn a_count_records_the_difference() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let mut stock = 0;
    let mut movements = 0;
    for count in [0, 12, 5, 5, 0, 0, 1_000_000_000] {
        let input = json!({"part_id": part, "quantity": count, "note": "shelf"});
        let output = call(&buhin, "stock_set", input).unwrap();
        let mut expected = json!({"on_hand": count, "changed": count != stock});
        if count != stock {
            movements += 1;
            let movement = &output["movement"];
            expected["movement"] = json!({
                "seq": movements, "id": movement["id"], "part_id": part, "quantity": count - stock,
                "reason": "adjust", "balance_after": count, "note": "shelf", "actor": "tester",
                "created_at": movement["created_at"],
            });
        }
        assert_eq!(output, expected);
        stock = count;
        assert_eq!(on_hand(&buhin, &part), stock);
        let rows = number(&home, "SELECT count(*) FROM stock_movements");
        assert_eq!(rows, movements);
    }
    assert_store_consistent(home.home());
}

#[test]
fn a_count_is_replayed() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 5);
    let set = |quantity: i64, key: &str| {
        let input = json!({"part_id": part, "quantity": quantity});
        buhin.call("stock_set", input, &keyed(key))
    };
    // The first count changes something, the second does not.
    for key in ["k1", "k2"] {
        let mut first = set(7, key).unwrap();
        assert_eq!(first.get("replayed"), None);
        assert_eq!(first["changed"], key == "k1");
        let input = json!({"part_id": part, "quantity": 1, "reason": "lost"});
        call(&buhin, "stock_remove", input).unwrap();
        first["replayed"] = json!(true);
        assert_eq!(set(7, key).unwrap(), first);
        assert_eq!(on_hand(&buhin, &part), 6);
        let error = set(8, key).unwrap_err();
        assert_eq!(error.code().as_str(), "idempotency_conflict");
        assert_eq!(on_hand(&buhin, &part), 6);
        set(7, &format!("{key} again")).unwrap();
    }
    let input = json!({"part_id": part, "quantity": 1});
    let error = buhin
        .call("stock_set", input, &CallMeta::default())
        .unwrap_err();
    assert_eq!(error.code().as_str(), "idempotency_key_required");
    assert_store_consistent(home.home());
}

#[test]
fn stock_set_rejects_what_it_cannot_record() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 5);
    // A count that equals the stock is checked like any other.
    for quantity in [5, 6] {
        let valid = json!({"part_id": part, "quantity": quantity});
        for (field, more) in [
            ("quantity", json!({"quantity": -1})),
            ("quantity", json!({"quantity": 1_000_000_001})),
            ("quantity", json!({"quantity": 1.5})),
            ("note", json!({"note": "a".repeat(10_001)})),
            ("part_id", json!({"part_id": "1"})),
            ("reason", json!({"reason": "adjust"})),
        ] {
            rejects(&buhin, "stock_set", with(&valid, more), field);
        }
        let input = with(&valid, json!({"part_id": UNKNOWN}));
        let error = fails(&buhin, "stock_set", input, "not_found");
        assert_eq!(error.details()["kind"], "part");
        sql(&home, "UPDATE parts SET archived_at = created_at");
        let error = fails(&buhin, "stock_set", valid, "conflict");
        assert_eq!(error.details()["reason"], "archived");
        sql(&home, "UPDATE parts SET archived_at = NULL");
    }
    assert_eq!(on_hand(&buhin, &part), 5);
    assert_eq!(number(&home, "SELECT count(*) FROM stock_movements"), 1);
    assert_store_consistent(home.home());
}

#[test]
fn a_count_too_far_from_the_stock_is_told_what_to_do() {
    const MOST: i64 = 1_000_000_000;
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", MOST);
    let change = |quantity: i64| json!({"part_id": part, "quantity": quantity, "reason": "adjust"});
    call(&buhin, "stock_add", change(1)).unwrap();
    let count = json!({"part_id": part, "quantity": 0});
    let error = fails(&buhin, "stock_set", count.clone(), "invalid_input");
    assert_eq!(error.details()["field"], "quantity");
    assert!(error.message().contains("1000000001"), "{error}");
    assert!(error.hint().unwrap().contains("`stock_remove`"));
    assert_eq!(on_hand(&buhin, &part), MOST + 1);
    assert_eq!(number(&home, "SELECT count(*) FROM stock_movements"), 2);

    // The hint works.
    call(&buhin, "stock_remove", change(1)).unwrap();
    let output = call(&buhin, "stock_set", count).unwrap();
    assert_eq!(output["movement"]["quantity"], -MOST);
    assert_eq!(on_hand(&buhin, &part), 0);
    assert_store_consistent(home.home());
}

/// A page of the ledger, which has to be readable.
#[track_caller]
fn log(buhin: &Buhin, input: Value) -> Value {
    call(buhin, "stock_log", input).unwrap()
}

/// The `seq` of each item of a list.
fn seqs(page: &Value) -> Vec<i64> {
    let items = page["items"].as_array().unwrap();
    items
        .iter()
        .map(|item| item["seq"].as_i64().unwrap())
        .collect()
}

#[test]
fn the_log_has_every_movement_newest_first() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({
        "name": "Hook-up wire", "category": "other", "stock_unit": "m", "initial_stock": 20,
    });
    let part = call(&buhin, "part_create", input).unwrap()["part"]["id"].take();
    let part = part.as_str().unwrap();
    add_offer(&home, part);
    add_project(&buhin, "lamp");
    let mut expected = Vec::new();
    for (op, more, slug) in [
        (
            "stock_add",
            json!({
                "quantity": 100, "reason": "purchase", "offer_id": OFFER, "unit_cost": "0.0021",
                "currency": "USD", "note": "n",
            }),
            None,
        ),
        (
            "stock_remove",
            json!({"quantity": 4, "reason": "use", "project": "lamp"}),
            Some("lamp"),
        ),
        (
            "stock_remove",
            json!({"quantity": 1, "reason": "lost"}),
            None,
        ),
    ] {
        let input = with(&json!({"part_id": part}), more);
        let mut entry = call(&buhin, op, input).unwrap()["movement"].take();
        entry["part_name"] = json!("Hook-up wire");
        entry["stock_unit"] = json!("m");
        if let Some(slug) = slug {
            entry["project_slug"] = json!(slug);
        }
        expected.insert(0, entry);
    }

    let mut page = log(&buhin, json!({}));
    assert_eq!(page["total"], 4);
    let first = page["items"].as_array_mut().unwrap().pop().unwrap();
    assert_eq!(page["items"], json!(expected));
    assert_eq!(
        first,
        json!({
            "seq": 1, "id": first["id"], "part_id": part, "quantity": 20, "reason": "adjust",
            "balance_after": 20, "note": "initial stock", "actor": "tester",
            "created_at": first["created_at"], "part_name": "Hook-up wire", "stock_unit": "m",
        })
    );
    assert_store_consistent(home.home());
}

#[test]
fn the_log_is_filtered() {
    let home = TestHome::new();
    let buhin = home.open();
    let (a, b) = (add_part(&buhin, "a", 10), add_part(&buhin, "b", 10));
    let lamp = add_project(&buhin, "lamp")["id"].take();
    add_project(&buhin, "robot");
    // The movements 3 to 7; the initial stocks are 1 and 2.
    for (op, part, reason, project) in [
        ("stock_remove", &a, "use", Some("lamp")),
        ("stock_remove", &b, "use", Some("lamp")),
        ("stock_remove", &a, "use", Some("robot")),
        ("stock_add", &a, "return", Some("lamp")),
        ("stock_remove", &a, "lost", None),
    ] {
        let input = json!({"part_id": part, "quantity": 1, "reason": reason, "project": project});
        call(&buhin, op, input).unwrap();
    }
    let check = || {
        for (filter, expected) in [
            (json!({}), vec![7, 6, 5, 4, 3, 2, 1]),
            (json!({"part_id": a}), vec![7, 6, 5, 3, 1]),
            (json!({"project": "lamp"}), vec![6, 4, 3]),
            (json!({"project": lamp}), vec![6, 4, 3]),
            (json!({"reason": "use"}), vec![5, 4, 3]),
            (
                json!({"part_id": a, "project": "lamp", "reason": "use"}),
                vec![3],
            ),
            (json!({"project": "robot", "reason": "return"}), vec![]),
        ] {
            let page = log(&buhin, filter.clone());
            assert_eq!(seqs(&page), expected, "{filter}");
            assert_eq!(page["total"], expected.len(), "{filter}");
        }
    };
    check();
    // The history of what is archived stays readable.
    sql(
        &home,
        "UPDATE parts SET archived_at = created_at; UPDATE projects SET status = 'archived'",
    );
    check();
    assert_store_consistent(home.home());
}

#[test]
fn the_log_comes_in_pages() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 1);
    for _ in 0..50 {
        let input = json!({"part_id": part, "quantity": 1, "reason": "adjust"});
        call(&buhin, "stock_add", input).unwrap();
    }
    let newest_first: Vec<i64> = (1..=51).rev().collect();
    let mut seen = Vec::new();
    for offset in [0, 20, 40, 60] {
        let page = log(&buhin, json!({"limit": 20, "offset": offset}));
        assert_eq!(page["total"], 51);
        seen.extend(seqs(&page));
    }
    assert_eq!(seen, newest_first);
    assert_eq!(seqs(&log(&buhin, json!({}))), newest_first[..50]);
    assert_eq!(seqs(&log(&buhin, json!({"limit": 500}))), newest_first);
    assert_store_consistent(home.home());
}

#[test]
fn the_log_rejects_bad_filters() {
    let home = TestHome::new();
    let buhin = home.open();
    for (field, input) in [
        ("limit", json!({"limit": 0})),
        ("limit", json!({"limit": 501})),
        ("offset", json!({"offset": -1})),
        ("reason", json!({"reason": "stolen"})),
        ("part_id", json!({"part_id": "1"})),
    ] {
        rejects(&buhin, "stock_log", input, field);
    }
    for (kind, input) in [
        ("part", json!({"part_id": UNKNOWN})),
        ("project", json!({"project": "unknown"})),
    ] {
        let error = fails(&buhin, "stock_log", input, "not_found");
        assert_eq!(error.details()["kind"], kind);
    }
    assert_store_consistent(home.home());
}

#[test]
fn an_archived_part_keeps_its_log() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 3);
    call(&buhin, "part_archive", json!({"part_id": part})).unwrap();
    assert_eq!(seqs(&log(&buhin, json!({"part_id": part}))), [1]);
    assert_store_consistent(home.home());
}

#[test]
fn an_archived_project_takes_and_returns_nothing() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 10);
    add_project(&buhin, "lamp");
    let input =
        |reason| json!({"part_id": part, "quantity": 1, "reason": reason, "project": "lamp"});
    call(&buhin, "stock_remove", input("use")).unwrap();
    let archive = json!({"project": "lamp", "patch": {"status": "archived"}});
    call(&buhin, "project_update", archive).unwrap();
    for (op, reason) in [("stock_remove", "use"), ("stock_add", "return")] {
        let error = fails(&buhin, op, input(reason), "conflict");
        assert_eq!(error.details()["reason"], "archived");
    }
    assert_eq!(on_hand(&buhin, &part), 9);
    assert_store_consistent(home.home());
}

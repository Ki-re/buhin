//! Editing and archiving parts.
#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use buhin_core::testkit::{TestHome, assert_store_consistent};
use buhin_core::{Buhin, Error};
use serde_json::{Value, json};

use common::{add_part, call, deepest_extra, fails, keyed, number, sql};

const UNKNOWN: &str = "0193f1c0-0000-7000-8000-000000000001";

/// Creates a part, similar or not, and returns it.
#[track_caller]
fn create(buhin: &Buhin, mut input: Value) -> Value {
    input["allow_duplicate"] = json!(true);
    call(buhin, "part_create", input).unwrap()["part"].take()
}

fn get(buhin: &Buhin, id: &Value) -> Value {
    call(buhin, "part_get", json!({"part_id": id})).unwrap()["part"].take()
}

/// Patches a part and returns the whole output.
#[track_caller]
fn update(buhin: &Buhin, id: &Value, patch: Value) -> Value {
    let input = json!({"part_id": id, "patch": patch});
    call(buhin, "part_update", input.clone()).unwrap_or_else(|error| panic!("{input}: {error}"))
}

/// A patch that has to fail and change nothing.
#[track_caller]
fn update_fails(buhin: &Buhin, id: &Value, patch: Value, code: &str) -> Error {
    let before = get(buhin, id);
    let error = fails(
        buhin,
        "part_update",
        json!({"part_id": id, "patch": patch}),
        code,
    );
    assert_eq!(get(buhin, id), before);
    error
}

/// A patch that has to fail with `invalid_input` for this field and change nothing.
#[track_caller]
fn update_rejects(buhin: &Buhin, id: &Value, patch: Value, field: &str) -> Error {
    let error = update_fails(buhin, id, patch, "invalid_input");
    assert_eq!(error.details()["field"], field, "{error}");
    error
}

fn archive(buhin: &Buhin, id: &Value, archived: bool) -> Value {
    let input = json!({"part_id": id, "archived": archived});
    call(buhin, "part_archive", input).unwrap()["part"].take()
}

/// Moves the time of the last edit to the past, so that the next edit shows.
fn age(home: &TestHome) {
    sql(
        home,
        "UPDATE parts SET created_at = '2026-01-01T00:00:00.000Z',
           updated_at = '2026-01-01T00:00:00.000Z'",
    );
}

/// How many parts the index finds for a text of three or more characters.
fn indexed(home: &TestHome, text: &str) -> i64 {
    number(
        home,
        &format!("SELECT count(*) FROM parts_fts WHERE parts_fts MATCH '\"{text}\"'"),
    )
}

#[test]
fn texts_are_set_kept_and_cleared() {
    let home = TestHome::new();
    let buhin = home.open();
    let id = create(&buhin, json!({"name": "a", "category": "other"}))["id"].take();
    let mut expected = get(&buhin, &id);
    for field in [
        "description",
        "manufacturer",
        "mpn",
        "package",
        "location",
        "notes",
    ] {
        update(&buhin, &id, json!({field: "text"}));
        let kept = update(&buhin, &id, json!({"name": field}));
        assert_eq!(kept["part"][field], "text");
        let cleared = update(&buhin, &id, json!({field: null}));
        assert_eq!(cleared["part"].get(field), None, "{field}");
        update(&buhin, &id, json!({field: "text"}));
        let emptied = update(&buhin, &id, json!({field: ""}));
        assert_eq!(emptied["part"].get(field), None, "{field}");
        assert_eq!(
            emptied["part"]["revision"],
            cleared["part"]["revision"].as_i64().unwrap() + 2
        );
    }
    update(&buhin, &id, json!({"name": "b", "category": "ic"}));
    let part = get(&buhin, &id);
    for (field, value) in [
        ("name", json!("b")),
        ("category", json!("ic")),
        ("revision", part["revision"].clone()),
        ("updated_at", part["updated_at"].clone()),
    ] {
        expected[field] = value;
    }
    assert_eq!(part, expected);
    assert_store_consistent(home.home());
}

#[test]
fn tags_are_replaced_whole() {
    let home = TestHome::new();
    let buhin = home.open();
    let id = create(
        &buhin,
        json!({"name": "a", "category": "other", "tags": ["x", "y"]}),
    )["id"]
        .take();
    let output = update(&buhin, &id, json!({"tags": ["z"]}));
    assert_eq!(output["part"]["tags"], json!(["z"]));
    for empty in [json!(null), json!([])] {
        update(&buhin, &id, json!({"tags": ["z"]}));
        let output = update(&buhin, &id, json!({"tags": empty}));
        assert_eq!(output["part"].get("tags"), None);
    }
    assert_store_consistent(home.home());
}

#[test]
fn dimensions_are_merged() {
    let home = TestHome::new();
    let buhin = home.open();
    let hole = json!({"x_mm": 1.0, "y_mm": 2.0, "diameter_mm": 3.0});
    let other_hole = json!({"x_mm": 4.0, "y_mm": 5.0, "diameter_mm": 6.0});
    let id = create(&buhin, json!({"name": "a", "category": "other"}))["id"].take();
    let all = json!({
        "length_mm": 1.0, "width_mm": 2.0, "height_mm": 3.0, "diameter_mm": 4.0,
        "pin_pitch_mm": 5.0, "pin_count": 6, "row_spacing_mm": 7.0, "weight_g": 8.0,
        "mounting_holes": [hole, hole], "notes": "n",
    });
    let output = update(&buhin, &id, json!({"dimensions": all}));
    assert_eq!(output["part"]["dimensions"], all);
    let output = update(
        &buhin,
        &id,
        json!({"dimensions": {"width_mm": 2.5, "mounting_holes": [other_hole]}}),
    );
    let mut expected = all.clone();
    expected["width_mm"] = json!(2.5);
    expected["mounting_holes"] = json!([other_hole]);
    assert_eq!(output["part"]["dimensions"], expected);

    for field in all.as_object().unwrap().keys() {
        let output = update(&buhin, &id, json!({"dimensions": {field: null}}));
        expected.as_object_mut().unwrap().remove(field);
        let left = output["part"].get("dimensions").cloned();
        assert_eq!(left.unwrap_or(json!({})), expected);
    }
    update(&buhin, &id, json!({"dimensions": all}));
    let output = update(&buhin, &id, json!({"dimensions": null}));
    assert_eq!(output["part"].get("dimensions"), None);
    assert_store_consistent(home.home());
}

#[test]
fn params_are_merged() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({
        "name": "a", "category": "resistor",
        "params": {"resistance": "10k", "tolerance": "1%", "flavour": "sweet"},
    });
    let id = create(&buhin, input)["id"].take();
    let texts = |output: &Value| -> Value {
        let params = output["part"]["params"].as_object();
        params
            .into_iter()
            .flatten()
            .map(|(key, value)| (key.clone(), value["text"].clone()))
            .collect()
    };
    for (patch, expected) in [
        // One is changed, one is added, the others stay.
        (
            json!({"ohms": "4k7", "power": "1/4W"}),
            json!({
                "resistance": "4.7 kΩ", "tolerance": "1 %", "power_rating": "250 mW",
                "flavour": "sweet",
            }),
        ),
        // Removed by key, by alias, without a dictionary entry, and without being there.
        (
            json!({"power_rating": null, "TOL": null, "flavour": null, "color": null, "zz": null}),
            json!({"resistance": "4.7 kΩ"}),
        ),
        // Renamed: whatever the order of the names, the value that is set stays.
        (
            json!({"resistance": null, "ohms": "10k"}),
            json!({"resistance": "10 kΩ"}),
        ),
        (
            json!({"ohms": null, "resistance": "22k"}),
            json!({"resistance": "22 kΩ"}),
        ),
    ] {
        let output = update(&buhin, &id, json!({"params": patch}));
        assert_eq!(texts(&output), expected);
        assert_eq!(output.get("warnings"), None);
        assert_eq!(output["part"], get(&buhin, &id));
    }

    // The warning is about what this call sets, also when nothing changes.
    for _ in 0..2 {
        let output = update(&buhin, &id, json!({"params": {"flavour": "sour"}}));
        assert_eq!(output["warnings"].as_array().unwrap().len(), 1);
        assert!(
            output["warnings"][0]
                .as_str()
                .unwrap()
                .contains("`flavour`")
        );
        assert_eq!(output["part"]["revision"], 6);
    }
    let output = update(&buhin, &id, json!({"name": "b"}));
    assert_eq!(output.get("warnings"), None);

    // A plain number has no unit, not an empty one.
    let output = update(&buhin, &id, json!({"params": {"gain": 100}}));
    let gain = json!({"text": "100", "num": 100.0});
    assert_eq!(output["part"]["params"]["gain"], gain);
    assert_eq!(get(&buhin, &id)["params"]["gain"], gain);

    let output = update(&buhin, &id, json!({"params": null}));
    assert_eq!(output["part"].get("params"), None);
    assert_eq!(number(&home, "SELECT count(*) FROM part_params"), 0);
    assert_store_consistent(home.home());
}

#[test]
fn extra_is_merged_at_the_top_level() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({
        "name": "a", "category": "other",
        "extra": {"keep": null, "drop": 1, "nested": {"x": 1, "y": 2}},
    });
    let id = create(&buhin, input)["id"].take();
    let output = update(
        &buhin,
        &id,
        json!({"extra": {"drop": null, "absent": null, "new": [1], "nested": {"y": null}}}),
    );
    assert_eq!(
        output["part"]["extra"],
        json!({"keep": null, "new": [1], "nested": {"y": null}})
    );
    let output = update(&buhin, &id, json!({"extra": null}));
    assert_eq!(output["part"].get("extra"), None);
    assert_store_consistent(home.home());
}

#[test]
fn a_change_counts_the_revision_up() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = create(
        &buhin,
        json!({"name": "a", "category": "wire", "stock_unit": "mm", "initial_stock": 7}),
    );
    age(&home);
    let edited = update(&buhin, &part["id"], json!({"name": "b"}))["part"].take();
    assert_eq!(edited["revision"], 2);
    assert_eq!(edited["created_at"], "2026-01-01T00:00:00.000Z");
    assert!(edited["updated_at"].as_str() >= part["updated_at"].as_str());
    assert_eq!(edited["on_hand"], 7);
    assert_eq!(edited["stock_unit"], "mm");
    assert_store_consistent(home.home());
}

#[test]
fn a_patch_without_a_change_keeps_the_revision() {
    let home = TestHome::new();
    let buhin = home.open();
    let full = json!({
        "name": "a", "category": "transistor", "description": "d", "manufacturer": "Acme",
        "mpn": "X1", "location": "A3", "tags": ["t"], "notes": "n",
        "dimensions": {"length_mm": 1.5, "pin_count": 3},
        "params": {"gain": 100, "vceo": "40V", "color": "black", "layers": 2},
        "extra": {"a": {"b": 1.5}},
    });
    let id = create(&buhin, full.clone())["id"].take();
    age(&home);
    let part = get(&buhin, &id);
    for patch in [
        json!({}),
        full,
        json!({"params": {"gain": 100, "layers": 2}}),
        json!({"params": {"collector_emitter_voltage": "40000mV"}}),
        // Neither known before nor after.
        json!({"package": " "}),
        json!({"package": null, "dimensions": {"width_mm": null}}),
        json!({"params": {"resistance": null}, "extra": {"z": null}}),
        json!({"params": {}, "extra": {}, "dimensions": {}}),
    ] {
        assert_eq!(update(&buhin, &id, patch.clone())["part"], part, "{patch}");
    }
    assert_eq!(get(&buhin, &id), part);
    assert_store_consistent(home.home());
}

#[test]
fn limits_are_enforced() {
    let home = TestHome::new();
    let buhin = home.open();
    let long = "a".repeat(201);
    let text = "a".repeat(10_001);
    let hole = json!({"x_mm": 0, "y_mm": 0, "diameter_mm": 1});
    let id = json!(add_part(&buhin, "a", 0));
    for (patch, field) in [
        (json!({"name": null}), "patch.name"),
        (json!({"name": " "}), "patch.name"),
        (json!({"name": long}), "patch.name"),
        (json!({"category": null}), "patch.category"),
        (json!({"manufacturer": long}), "patch.manufacturer"),
        // Blank, but not on one line: part_create refuses it too.
        (json!({"mpn": "\n"}), "patch.mpn"),
        (json!({"package": long}), "patch.package"),
        (json!({"location": 5}), "patch.location"),
        (json!({"location": long}), "patch.location"),
        (json!({"description": text}), "patch.description"),
        (json!({"notes": text}), "patch.notes"),
        (json!({"tags": vec!["a"; 51]}), "patch.tags"),
        (json!({"tags": ["a".repeat(51)]}), "patch.tags[0]"),
        (
            json!({"extra": {"a": "a".repeat(64 * 1024)}}),
            "patch.extra",
        ),
        (
            json!({"dimensions": {"notes": text}}),
            "patch.dimensions.notes",
        ),
        (
            json!({"dimensions": {"pin_count": -1}}),
            "patch.dimensions.pin_count",
        ),
        (
            json!({"dimensions": {"lenght_mm": 1}}),
            "patch.dimensions.lenght_mm",
        ),
        (
            json!({"dimensions": {"mounting_holes": vec![hole; 201]}}),
            "patch.dimensions.mounting_holes",
        ),
        (
            json!({"dimensions": {"mounting_holes": [{"x_mm": -1, "y_mm": 0, "diameter_mm": 1}]}}),
            "patch.dimensions.mounting_holes[0].x_mm",
        ),
        (json!({"params": {"r": "many"}}), "patch.params.r"),
        (json!({"params": {"r": []}}), "patch.params.r"),
        (json!({"params": {"color": long}}), "patch.params.color"),
        (json!({"params": {"Bad Key": 1}}), "patch.params.Bad Key"),
        (json!({"params": {"Bad Key": null}}), "patch.params.Bad Key"),
        (
            json!({"params": {"r": "1k", "resistance": "1k"}}),
            "patch.params.resistance",
        ),
        (json!({"colour": "red"}), "patch.colour"),
        // Fixed when the part is created.
        (json!({"stock_unit": "mm"}), "patch.stock_unit"),
    ] {
        update_rejects(&buhin, &id, patch, field);
    }
    for field in [
        "length_mm",
        "width_mm",
        "height_mm",
        "diameter_mm",
        "pin_pitch_mm",
        "row_spacing_mm",
        "weight_g",
    ] {
        update_rejects(
            &buhin,
            &id,
            json!({"dimensions": {field: -1}}),
            &format!("patch.dimensions.{field}"),
        );
    }
    let error = update_rejects(&buhin, &id, json!({"category": "widget"}), "patch.category");
    let allowed = error.details()["allowed"].as_array().unwrap();
    assert!(allowed.contains(&json!("resistor")));
    assert_store_consistent(home.home());
}

#[test]
fn limits_hold_for_the_merged_part() {
    let home = TestHome::new();
    let buhin = home.open();
    let id = json!(add_part(&buhin, "a", 0));
    let params: Value = (0..100).map(|i| (format!("k{i}"), json!(i))).collect();
    let half = "a".repeat(40 * 1024);
    update(&buhin, &id, json!({"params": params, "extra": {"a": half}}));
    let patch = json!({"params": {"one_more": 1}});
    let error = update_fails(&buhin, &id, patch, "invalid_input");
    assert_eq!(error.details()["field"], "patch.params");
    assert_eq!(
        error.hint(),
        Some(
            "The count includes the parameters the part already has. Remove those it does not \
             need: send their keys with `null`."
        )
    );
    update_rejects(&buhin, &id, json!({"extra": {"b": half}}), "patch.extra");
    // What is removed makes room.
    update(
        &buhin,
        &id,
        json!({"params": {"one_more": 1, "k0": null}, "extra": {"b": half, "a": null}}),
    );
    assert_eq!(number(&home, "SELECT count(*) FROM part_params"), 100);
    assert_store_consistent(home.home());
}

#[test]
fn extra_is_kept_up_to_the_deepest_level() {
    let home = TestHome::new();
    let buhin = home.open();
    let (deepest, too_deep) = deepest_extra();
    let id = json!(add_part(&buhin, "a", 0));
    let input = json!({"part_id": id, "patch": {"extra": deepest}});
    let first = buhin
        .call("part_update", input.clone(), &keyed("k"))
        .unwrap();
    let replay = buhin.call("part_update", input, &keyed("k")).unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["part"], first["part"]);
    assert_eq!(get(&buhin, &id)["extra"], deepest);
    update_rejects(&buhin, &id, json!({"extra": too_deep}), "patch.extra");
    assert_store_consistent(home.home());
}

#[test]
fn an_unknown_part_is_not_found() {
    let home = TestHome::new();
    let buhin = home.open();
    for op in ["part_update", "part_archive"] {
        let input = |id: &str| match op {
            "part_update" => json!({"part_id": id, "patch": {"name": "b"}}),
            _ => json!({"part_id": id}),
        };
        let error = fails(&buhin, op, input(UNKNOWN), "not_found");
        assert_eq!(error.details()["kind"], "part");
        assert_eq!(error.details()["id"], UNKNOWN);
        let error = fails(&buhin, op, input("10k"), "invalid_input");
        assert_eq!(error.details()["field"], "part_id");
    }
    assert_store_consistent(home.home());
}

#[test]
fn a_stale_revision_changes_nothing() {
    let home = TestHome::new();
    let buhin = home.open();
    let id = json!(add_part(&buhin, "a", 0));
    let input = |revision: i64, patch: Value| json!({"part_id": id, "expected_revision": revision, "patch": patch});
    call(&buhin, "part_update", input(1, json!({"name": "b"}))).unwrap();
    // The revision is looked at before the values.
    for patch in [json!({"name": "c"}), json!({}), json!({"name": ""})] {
        let error = fails(&buhin, "part_update", input(1, patch), "revision_conflict");
        assert_eq!(error.details()["expected"], 1);
        assert_eq!(error.details()["actual"], 2);
        assert!(error.hint().is_some());
    }
    // One that is not there yet is no better.
    let ahead = input(3, json!({"name": "c"}));
    let error = fails(&buhin, "part_update", ahead, "revision_conflict");
    assert_eq!(error.details()["expected"], 3);
    assert_eq!(error.details()["actual"], 2);
    assert_eq!(get(&buhin, &id)["name"], "b");
    call(&buhin, "part_update", input(2, json!({"name": "c"}))).unwrap();
    assert_eq!(get(&buhin, &id)["name"], "c");
    assert_store_consistent(home.home());
}

#[test]
fn manufacturer_and_mpn_stay_unique() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = |name: &str, manufacturer: &str, mpn: &str| {
        let input =
            json!({"name": name, "category": "ic", "manufacturer": manufacturer, "mpn": mpn});
        create(&buhin, input)["id"].take()
    };
    let first = part("first", "Acme", "X1");
    let by_mpn = part("by mpn", "Acme", "X2");
    let by_manufacturer = part("by manufacturer", "Other", "X1");
    for (id, patch) in [
        (&by_mpn, json!({"mpn": "x 1"})),
        (&by_manufacturer, json!({"manufacturer": " ACME"})),
    ] {
        let error = update_fails(&buhin, id, patch, "conflict");
        assert_eq!(error.details()["reason"], "unique_key");
        assert_eq!(
            error.details()["existing"],
            json!({
                "id": first, "name": "first", "category": "ic", "manufacturer": "Acme",
                "mpn": "X1", "stock_unit": "pcs", "on_hand": 0, "archived": false,
            })
        );
        assert!(error.hint().is_some());
    }
    // A part does not collide with itself.
    update(&buhin, &first, json!({"mpn": "x1", "notes": "n"}));
    // Without its MPN the pair is free.
    update(&buhin, &first, json!({"mpn": null}));
    update(&buhin, &by_mpn, json!({"mpn": "X1"}));
    assert_store_consistent(home.home());
}

#[test]
fn a_similar_part_does_not_stop_an_edit() {
    let home = TestHome::new();
    let buhin = home.open();
    create(
        &buhin,
        json!({"name": "a", "category": "ic", "manufacturer": "Acme", "mpn": "X1"}),
    );
    let id = json!(add_part(&buhin, "b", 0));
    let patch = json!({"name": "a", "manufacturer": "Other", "mpn": "X1"});
    assert_eq!(update(&buhin, &id, patch)["part"]["revision"], 2);
    assert_store_consistent(home.home());
}

#[test]
fn a_new_name_is_the_one_that_counts_as_similar() {
    let home = TestHome::new();
    let buhin = home.open();
    let id = json!(add_part(&buhin, "before", 0));
    let category = get(&buhin, &id)["category"].take();
    update(&buhin, &id, json!({"name": "After"}));
    let input = |name: &str| json!({"name": name, "category": category});
    let error = fails(&buhin, "part_create", input("after"), "possible_duplicate");
    let candidates = error.details()["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["id"], id);
    call(&buhin, "part_create", input("before")).unwrap();
    assert_store_consistent(home.home());
}

#[test]
fn a_new_manufacturer_is_the_one_that_stays_unique() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = |name: &str, manufacturer: &str, mpn: &str| json!({"name": name, "category": "ic", "manufacturer": manufacturer, "mpn": mpn});
    let id = create(&buhin, input("a", "Old", "X1"))["id"].take();
    update(&buhin, &id, json!({"manufacturer": "New"}));
    let mut taken = input("b", "new", "x1");
    taken["allow_duplicate"] = json!(true);
    let error = fails(&buhin, "part_create", taken, "conflict");
    assert_eq!(error.details()["reason"], "unique_key");
    assert_eq!(error.details()["existing"]["id"], id);
    create(&buhin, input("c", "old", "x1"));
    assert_store_consistent(home.home());
}

#[test]
fn the_search_index_follows_an_edit() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({"name": "before", "category": "led", "params": {"color": "purple"}});
    let id = create(&buhin, input)["id"].take();
    assert_eq!((indexed(&home, "before"), indexed(&home, "purple")), (1, 1));
    update(&buhin, &id, json!({"name": "after"}));
    assert_eq!((indexed(&home, "before"), indexed(&home, "after")), (0, 1));
    update(&buhin, &id, json!({"params": {"color": "yellow"}}));
    assert_eq!((indexed(&home, "purple"), indexed(&home, "yellow")), (0, 1));
    assert_store_consistent(home.home());
}

#[test]
fn an_edit_is_repeated_only_with_a_new_key() {
    let home = TestHome::new();
    let buhin = home.open();
    let id = json!(add_part(&buhin, "a", 0));
    let run = |patch: Value| {
        let input = json!({"part_id": id, "patch": patch});
        buhin.call("part_update", input, &keyed("k"))
    };
    let mut first = run(json!({"name": "b"})).unwrap();
    update(&buhin, &id, json!({"name": "c"}));
    first["replayed"] = json!(true);
    assert_eq!(run(json!({"name": "b"})).unwrap(), first);
    assert_eq!(get(&buhin, &id)["name"], "c");
    // An absent field is not a cleared one.
    for other in [json!({"name": "d"}), json!({"name": "b", "mpn": null})] {
        let error = run(other).unwrap_err();
        assert_eq!(error.code().as_str(), "idempotency_conflict");
    }
    assert_eq!(get(&buhin, &id)["revision"], 3);
    assert_store_consistent(home.home());
}

#[test]
fn a_part_is_archived_and_restored() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = create(
        &buhin,
        json!({"name": "a", "category": "other", "initial_stock": 3}),
    );
    let id = &part["id"];
    age(&home);
    let mut expected = get(&buhin, id);
    let archived = call(&buhin, "part_archive", json!({"part_id": id})).unwrap()["part"].take();
    assert!(archived["updated_at"].as_str() >= part["updated_at"].as_str());
    expected["archived"] = json!(true);
    expected["revision"] = json!(2);
    expected["updated_at"] = archived["updated_at"].clone();
    assert_eq!(archived, expected);
    assert_eq!(get(&buhin, id), archived);

    for op in ["stock_add", "stock_remove"] {
        let input = json!({"part_id": id, "quantity": 1, "reason": "adjust"});
        let error = fails(&buhin, op, input, "conflict");
        assert_eq!(error.details()["reason"], "archived");
    }

    age(&home);
    let restored = archive(&buhin, id, false);
    assert!(restored["updated_at"].as_str() >= part["updated_at"].as_str());
    expected["archived"] = json!(false);
    expected["revision"] = json!(3);
    expected["updated_at"] = restored["updated_at"].clone();
    assert_eq!(restored, expected);
    update(&buhin, id, json!({"name": "b"}));
    let input = json!({"part_id": id, "quantity": 1, "reason": "adjust"});
    call(&buhin, "stock_add", input).unwrap();
    assert_store_consistent(home.home());
}

#[test]
fn an_archived_part_is_not_edited() {
    let home = TestHome::new();
    let buhin = home.open();
    let id = json!(add_part(&buhin, "a", 0));
    let edit = json!({"part_id": id, "patch": {"name": "b"}});
    let mut first = buhin
        .call("part_update", edit.clone(), &keyed("k"))
        .unwrap();
    let archived = archive(&buhin, &id, true);

    // The part is refused before its revision, the values or whether they differ are looked at.
    for (patch, revision) in [
        (json!({"name": "c"}), json!(3)),
        (json!({"name": "b"}), json!(3)),
        (json!({}), json!(3)),
        (json!({"name": "c"}), json!(1)),
        (json!({"name": ""}), json!(3)),
    ] {
        for input in [
            json!({"part_id": id, "patch": patch}),
            json!({"part_id": id, "patch": patch, "expected_revision": revision}),
        ] {
            let error = fails(&buhin, "part_update", input, "conflict");
            assert_eq!(error.details()["reason"], "archived");
            assert!(error.hint().is_some());
            assert_eq!(get(&buhin, &id), archived);
        }
    }

    // An edit made before is still answered from memory.
    first["replayed"] = json!(true);
    assert_eq!(buhin.call("part_update", edit, &keyed("k")).unwrap(), first);
    assert_eq!(get(&buhin, &id), archived);

    archive(&buhin, &id, false);
    let part = update(&buhin, &id, json!({"name": "c"}))["part"].take();
    assert_eq!((&part["name"], &part["revision"]), (&json!("c"), &json!(5)));
    assert_store_consistent(home.home());
}

#[test]
fn a_part_that_has_the_state_already_does_not_change() {
    let home = TestHome::new();
    let buhin = home.open();
    let id = json!(add_part(&buhin, "a", 0));
    for archived in [false, true] {
        archive(&buhin, &id, archived);
        age(&home);
        let part = get(&buhin, &id);
        assert_eq!(archive(&buhin, &id, archived), part);
        assert_eq!(get(&buhin, &id), part);
    }
    assert_store_consistent(home.home());
}

#[test]
fn archiving_is_repeated_only_with_a_new_key() {
    let home = TestHome::new();
    let buhin = home.open();
    let id = json!(add_part(&buhin, "a", 0));
    let run = |archived: bool| {
        let input = json!({"part_id": id, "archived": archived});
        buhin.call("part_archive", input, &keyed("k"))
    };
    let mut first = run(true).unwrap();
    archive(&buhin, &id, false);
    first["replayed"] = json!(true);
    assert_eq!(run(true).unwrap(), first);
    assert_eq!(get(&buhin, &id)["archived"], false);
    let error = run(false).unwrap_err();
    assert_eq!(error.code().as_str(), "idempotency_conflict");
    assert_store_consistent(home.home());
}

#[test]
fn the_schemas_say_what_a_parameter_can_be() {
    let schema = |op: &str| &Buhin::registry().get(op).unwrap().input_schema["properties"];
    let created = &schema("part_create")["params"];
    assert_eq!(created["type"], "object");
    assert_eq!(
        created["additionalProperties"],
        json!({"type": ["string", "number", "boolean"]})
    );
    let patched = &schema("part_update")["patch"]["properties"]["params"];
    assert_eq!(patched["type"], json!(["object", "null"]));
    assert_eq!(
        patched["additionalProperties"],
        json!({"type": ["string", "number", "boolean", "null"]})
    );
}

#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::{Value, json};

use common::{add_part, call, deepest_extra, fails, keyed, number, rejects};

const COUNT: &str = "SELECT count(*) FROM parts";

#[test]
fn a_part_needs_only_a_name_and_a_category() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({"name": "10k", "category": "resistor"});
    let part = call(&buhin, "part_create", input).unwrap()["part"].take();
    assert_eq!(
        part,
        json!({
            "id": part["id"], "name": "10k", "category": "resistor", "stock_unit": "pcs",
            "on_hand": 0, "revision": 1, "archived": false,
            "created_at": part["created_at"], "updated_at": part["created_at"],
        })
    );
    assert_eq!(number(&home, "SELECT count(*) FROM stock_movements"), 0);
    assert_store_consistent(home.home());
}

#[test]
fn a_part_keeps_everything_given() {
    let home = TestHome::new();
    let buhin = home.open();
    let given = json!({
        "name": "Heat-shrink", "category": "wire", "description": "d", "manufacturer": "Acme",
        "mpn": "hs 1", "package": "Roll", "stock_unit": "mm", "location": "Drawer A3",
        "tags": ["red", "3:1"],
        "dimensions": {
            "diameter_mm": 3.2, "mounting_holes": [{"x_mm": 1.0, "y_mm": 2.0, "diameter_mm": 3.0}],
            "notes": "flat",
        },
        "extra": {"b": [1, null], "a": {"c": 1.5}}, "notes": "n",
    });
    let mut input = given.clone();
    input["initial_stock"] = json!(1500);
    let part = call(&buhin, "part_create", input).unwrap()["part"].take();
    let mut expected = given;
    for field in ["id", "created_at"] {
        expected[field] = part[field].clone();
    }
    expected["updated_at"] = part["created_at"].clone();
    expected["on_hand"] = json!(1500);
    expected["revision"] = json!(1);
    expected["archived"] = json!(false);
    assert_eq!(part, expected);

    let read = call(&buhin, "part_get", json!({"part_id": part["id"]})).unwrap();
    assert_eq!(read, json!({"part": part}));
    let adjusted = "SELECT count(*) FROM stock_movements WHERE reason = 'adjust' AND delta = 1500";
    assert_eq!(number(&home, adjusted), 1);
    assert_eq!(number(&home, "SELECT count(*) FROM stock_movements"), 1);
    let indexed = "SELECT count(*) FROM parts_fts WHERE parts_fts MATCH '\"drawer a3\"'";
    assert_eq!(number(&home, indexed), 1);
    assert_store_consistent(home.home());
}

#[test]
fn blank_texts_are_unknown() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({
        "name": "a", "category": "other", "manufacturer": "", "mpn": " ", "package": "",
        "location": "",
    });
    let output = call(&buhin, "part_create", input).unwrap();
    for field in ["manufacturer", "mpn", "package", "location"] {
        assert_eq!(output["part"].get(field), None, "{field}");
    }
    assert_store_consistent(home.home());
}

#[test]
fn limits_are_enforced() {
    let home = TestHome::new();
    let buhin = home.open();
    let long = "a".repeat(201);
    let text = "a".repeat(10_001);
    let hole = json!({"x_mm": 0, "y_mm": 0, "diameter_mm": 1});
    for (field, value, reported) in [
        ("name", json!(""), "name"),
        ("name", json!(long), "name"),
        ("manufacturer", json!(long), "manufacturer"),
        ("mpn", json!("a\nb"), "mpn"),
        ("package", json!(long), "package"),
        ("location", json!(long), "location"),
        ("description", json!(text), "description"),
        ("notes", json!(text), "notes"),
        ("tags", json!(vec!["a"; 51]), "tags"),
        ("tags", json!(["a".repeat(51)]), "tags[0]"),
        ("extra", json!({"a": "a".repeat(64 * 1024)}), "extra"),
        ("dimensions", json!({"notes": text}), "dimensions.notes"),
        (
            "dimensions",
            json!({"mounting_holes": vec![hole; 201]}),
            "dimensions.mounting_holes",
        ),
        ("dimensions", json!({"width_mm": -1}), "dimensions.width_mm"),
        ("initial_stock", json!(-1), "initial_stock"),
        ("initial_stock", json!(1_000_000_001), "initial_stock"),
    ] {
        let mut input = json!({"name": "a", "category": "other"});
        input[field] = value;
        rejects(&buhin, "part_create", input, reported);
    }
    assert_eq!(number(&home, COUNT), 0);
    assert_store_consistent(home.home());
}

#[test]
fn unknown_catalog_values_list_the_valid_ones() {
    let home = TestHome::new();
    let buhin = home.open();
    for (field, valid) in [("category", "resistor"), ("stock_unit", "pcs")] {
        let mut input = json!({"name": "a", "category": "other"});
        input[field] = json!("widget");
        let error = fails(&buhin, "part_create", input, "invalid_input");
        assert_eq!(error.details()["field"], field);
        let allowed = error.details()["allowed"].as_array().unwrap();
        assert!(allowed.contains(&json!(valid)));
    }
    assert_store_consistent(home.home());
}

#[test]
fn manufacturer_and_mpn_are_unique() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = |name: &str, manufacturer: &str, mpn: &str| {
        json!({
            "name": name, "category": "ic", "manufacturer": manufacturer, "mpn": mpn,
            "initial_stock": 2,
        })
    };
    let output = call(&buhin, "part_create", input("a", "Yageo", "RC-1")).unwrap();
    for allow_duplicate in [false, true] {
        let mut input = input("b", " YAGEO ", "rc -1");
        input["allow_duplicate"] = json!(allow_duplicate);
        let error = fails(&buhin, "part_create", input, "conflict");
        assert_eq!(error.details()["reason"], "unique_key");
        assert_eq!(
            error.details()["existing"],
            json!({
                "id": output["part"]["id"], "name": "a", "category": "ic", "manufacturer": "Yageo",
                "mpn": "RC-1", "stock_unit": "pcs", "on_hand": 2, "archived": false,
            })
        );
        assert!(error.hint().is_some());
    }
    assert_eq!(number(&home, COUNT), 1);
    assert_store_consistent(home.home());
}

#[test]
fn a_similar_part_needs_permission() {
    let home = TestHome::new();
    let buhin = home.open();
    let first = json!({"name": "a", "category": "ic", "manufacturer": "Yageo", "mpn": "RC-1"});
    let first = call(&buhin, "part_create", first).unwrap()["part"]["id"].take();
    let second = json!(add_part(&buhin, "b", 0));
    let cases = [
        // Two keys in common with one part make one candidate.
        (
            json!({"name": "A", "category": "ic", "manufacturer": "Vishay", "mpn": "rc-1"}),
            vec![&first],
        ),
        (
            json!({"name": " B", "category": "ic", "mpn": "RC-1"}),
            vec![&first, &second],
        ),
    ];
    for (input, expected) in &cases {
        let error = fails(&buhin, "part_create", input.clone(), "possible_duplicate");
        let candidates = error.details()["candidates"].as_array().unwrap();
        let ids: Vec<&Value> = candidates.iter().map(|part| &part["id"]).collect();
        assert_eq!(ids, *expected);
        assert!(error.hint().unwrap().contains("allow_duplicate: true"));
    }
    assert_eq!(number(&home, COUNT), 2);
    for (mut input, _) in cases {
        input["allow_duplicate"] = json!(true);
        call(&buhin, "part_create", input).unwrap();
    }
    assert_eq!(number(&home, COUNT), 4);
    assert_store_consistent(home.home());
}

#[test]
fn only_the_first_similar_parts_are_listed() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({"name": "a", "category": "other"});
    let mut allowed = input.clone();
    allowed["allow_duplicate"] = json!(true);
    for existing in 1..=21 {
        call(&buhin, "part_create", allowed.clone()).unwrap();
        if existing < 20 {
            continue;
        }
        let error = fails(&buhin, "part_create", input.clone(), "possible_duplicate");
        assert_eq!(error.details()["candidates"].as_array().unwrap().len(), 20);
        let hint = error.hint().unwrap();
        assert!(hint.contains("allow_duplicate: true"));
        assert_eq!(hint.contains("20 oldest of 21"), existing == 21, "{hint}");
    }
    assert_store_consistent(home.home());
}

#[test]
fn placeholders_are_no_keys() {
    let home = TestHome::new();
    let buhin = home.open();
    for (name, manufacturer, mpn) in [
        ("a", "Generic", "N/A"),
        ("b", "generic", "n/a"),
        ("c", "unknown", "7805"),
    ] {
        let input =
            json!({"name": name, "category": "ic", "manufacturer": manufacturer, "mpn": mpn});
        call(&buhin, "part_create", input).unwrap();
    }
    // Without a known manufacturer the MPN is a soft key only.
    let input = json!({"name": "d", "category": "ic", "manufacturer": "unknown", "mpn": "7805"});
    fails(&buhin, "part_create", input, "possible_duplicate");
    assert_store_consistent(home.home());
}

#[test]
fn part_get_needs_an_existing_id() {
    let home = TestHome::new();
    let buhin = home.open();
    let unknown = "0193f1c0-0000-7000-8000-000000000001";
    let error = fails(&buhin, "part_get", json!({"part_id": unknown}), "not_found");
    assert_eq!(error.details()["kind"], "part");
    assert_eq!(error.details()["id"], unknown);
    rejects(&buhin, "part_get", json!({"part_id": "10k"}), "part_id");
    assert_store_consistent(home.home());
}

fn with_params(params: Value) -> Value {
    json!({"name": "a", "category": "other", "params": params, "allow_duplicate": true})
}

#[test]
fn parameters_are_stored_canonically() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = with_params(json!({
        "R": "4k7", "hfe": 100, "colour": "blue", "mounting": true, "vcc_min": "3V3",
        "vcc_max": 5, "vcc_typ": "5000mV",
    }));
    let output = call(&buhin, "part_create", input).unwrap();
    assert_eq!(output.get("warnings"), None);
    assert_eq!(
        output["part"]["params"],
        json!({
            "resistance": {"text": "4.7 kΩ", "num": 4700.0, "unit": "Ω"},
            "gain": {"text": "100", "num": 100.0},
            "color": {"text": "blue"},
            "mounting": {"text": "true"},
            "supply_voltage_min": {"text": "3.3 V", "num": 3.3, "unit": "V"},
            "supply_voltage_max": {"text": "5 V", "num": 5.0, "unit": "V"},
            "supply_voltage_typ": {"text": "5 V", "num": 5.0, "unit": "V"},
        })
    );
    let id = &output["part"]["id"];
    let read = call(&buhin, "part_get", json!({"part_id": id})).unwrap();
    assert_eq!(read["part"], output["part"]);
    // The schema keeps an empty unit for a number without one.
    let plain = "SELECT count(*) FROM part_params WHERE key = 'gain' AND unit = ''";
    assert_eq!(number(&home, plain), 1);
    let indexed = "SELECT count(*) FROM parts_fts WHERE parts_fts MATCH '\"4.7 kΩ\"'";
    assert_eq!(number(&home, indexed), 1);
    assert_store_consistent(home.home());
}

#[test]
fn equal_quantities_are_stored_equal() {
    let home = TestHome::new();
    let buhin = home.open();
    for value in [json!("100nF"), json!("0.1uF"), json!(1e-7)] {
        let input = with_params(json!({"capacitance": value}));
        let output = call(&buhin, "part_create", input).unwrap();
        assert_eq!(
            output["part"]["params"]["capacitance"],
            json!({"text": "100 nF", "num": 1e-7, "unit": "F"})
        );
    }
    assert_store_consistent(home.home());
}

#[test]
fn an_unknown_parameter_is_kept_with_a_warning() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = with_params(json!({"flavour": " 4k7 ", "layers": 2}));
    let output = call(&buhin, "part_create", input).unwrap();
    assert_eq!(
        output["part"]["params"],
        json!({"flavour": {"text": " 4k7 "}, "layers": {"text": "2", "num": 2.0}})
    );
    let warnings = output["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].as_str().unwrap().contains("`flavour`"));
    assert!(warnings[1].as_str().unwrap().contains("`layers`"));
    assert_store_consistent(home.home());
}

#[test]
fn bad_parameters_are_rejected() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = with_params(json!({"r": "3-5k"}));
    let error = fails(&buhin, "part_create", input, "invalid_input");
    assert_eq!(error.details()["field"], "params.r");
    assert!(error.hint().unwrap().contains("resistance_max"));

    let many = |count: usize| -> Value {
        (0..count)
            .map(|index| (format!("k{index}"), json!(index)))
            .collect()
    };
    for (params, field) in [
        (json!({"resistance": [1]}), "params.resistance"),
        (json!({"resistance": {"text": "1"}}), "params.resistance"),
        (json!({"resistance": null}), "params.resistance"),
        (
            json!({"r": "10k", "resistance": "10k"}),
            "params.resistance",
        ),
        (json!({"Bad Key": 1}), "params.Bad Key"),
        (json!({"color": "a".repeat(201)}), "params.color"),
        (many(101), "params"),
        (json!([]), "params"),
    ] {
        rejects(&buhin, "part_create", with_params(params), field);
    }
    assert_eq!(number(&home, COUNT), 0);
    call(&buhin, "part_create", with_params(many(100))).unwrap();
    assert_eq!(number(&home, "SELECT count(*) FROM part_params"), 100);
    assert_store_consistent(home.home());
}

#[test]
fn the_same_value_and_package_is_a_similar_part() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = |name: &str, category: &str, value: &str, package: Option<&str>| {
        json!({
            "name": name, "category": category, "package": package,
            "params": {"resistance": value},
        })
    };
    let first = part("first", "resistor", "4k7", Some("SOT-23"));
    let first = call(&buhin, "part_create", first).unwrap()["part"]["id"].take();
    let mut same = part("same", "resistor", "4700", Some("sot23"));
    for similar in [&same, &part("open", "resistor", "4.7k", None)] {
        let error = fails(&buhin, "part_create", similar.clone(), "possible_duplicate");
        let candidates = error.details()["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["id"], first);
        assert_eq!(candidates[0]["params"]["resistance"], "4.7 kΩ");
    }
    for different in [
        part("package", "resistor", "4k7", Some("0805")),
        part("value", "resistor", "47k", Some("SOT-23")),
        // The value does not identify a part of this category.
        part("category", "ic", "4k7", Some("SOT-23")),
    ] {
        call(&buhin, "part_create", different).unwrap();
    }
    same["allow_duplicate"] = json!(true);
    call(&buhin, "part_create", same).unwrap();
    assert_store_consistent(home.home());
}

#[test]
fn extra_is_kept_up_to_the_deepest_level() {
    let home = TestHome::new();
    let buhin = home.open();
    let (deepest, too_deep) = deepest_extra();
    let mut input = json!({"name": "a", "category": "other", "extra": deepest});
    let first = buhin
        .call("part_create", input.clone(), &keyed("k"))
        .unwrap();
    let replay = buhin
        .call("part_create", input.clone(), &keyed("k"))
        .unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["part"], first["part"]);
    let id = &first["part"]["id"];
    let read = call(&buhin, "part_get", json!({"part_id": id})).unwrap();
    assert_eq!(read["part"]["extra"], deepest);
    input["extra"] = too_deep;
    rejects(&buhin, "part_create", input, "extra");
    assert_store_consistent(home.home());
}

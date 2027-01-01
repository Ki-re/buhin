#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use buhin_core::op::{CallMeta, Idempotency, OpKind, Operation, Paths};
use buhin_core::ops::parts::{PartCreate, PartCreateInput};
use buhin_core::testkit::{TestHome, assert_store_consistent};
use buhin_core::{Buhin, Error};
use serde_json::{Value, json};

use common::{add_part, call, fails, keyed, number, rejects};

const PARTS: &str = "SELECT count(*) FROM parts";

fn is_snake_case(name: &str) -> bool {
    name.split('_').count() >= 2
        && name
            .split('_')
            .all(|word| !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()))
}

/// The rules every root schema follows.
fn root_problems(schema: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    if schema["type"] != "object" {
        problems.push("the root is not an object".to_owned());
    }
    for keyword in ["oneOf", "anyOf", "allOf", "$ref"] {
        if schema.get(keyword).is_some() {
            problems.push(format!("the root has {keyword}"));
        }
    }
    let text = schema.to_string();
    if text.contains("\"$ref\"") || text.contains("\"$defs\"") {
        problems.push("a reference is not inlined".to_owned());
    }
    problems
}

/// The rules for `Input` types that a schema shows.
fn input_problems(schema: &Value) -> Vec<String> {
    let mut problems = root_problems(schema);
    if schema["additionalProperties"] != false {
        problems.push("unknown fields are not denied".to_owned());
    }
    patch_problems(schema, &mut problems);
    problems
}

/// No direct property of an object named `patch` is required or has a default.
fn patch_problems(schema: &Value, problems: &mut Vec<String>) {
    match schema {
        Value::Object(fields) => {
            for (name, value) in fields {
                if name == "patch" && value.is_object() {
                    if value.get("required").is_some() {
                        problems.push("a patch property is required".to_owned());
                    }
                    let properties = value["properties"].as_object();
                    for (name, property) in properties.into_iter().flatten() {
                        if property.get("default").is_some() {
                            problems.push(format!("the patch property {name} has a default"));
                        }
                    }
                }
                patch_problems(value, problems);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| patch_problems(item, problems)),
        _ => {}
    }
}

fn requires(schema: &Value, field: &str) -> bool {
    schema["required"]
        .as_array()
        .is_some_and(|required| required.contains(&json!(field)))
}

fn check_key_and_marker(operation: &Operation) {
    let key = operation.input_schema["properties"].get("idempotency_key");
    let marker = operation.output_schema["properties"].get("replayed");
    let is_key_required = requires(&operation.input_schema, "idempotency_key");
    match operation.kind {
        OpKind::Read => assert_eq!((key, marker), (None, None)),
        OpKind::Write { idempotency } => {
            assert_eq!(key.unwrap()["type"], "string");
            assert_eq!(marker.unwrap()["type"], "boolean");
            assert_eq!(is_key_required, idempotency == Idempotency::Required);
        }
    }
    assert!(!requires(&operation.output_schema, "replayed"));
}

#[test]
fn every_operation_follows_the_contract() {
    let names: Vec<&str> = Buhin::registry().iter().map(|op| op.name).collect();
    for operation in Buhin::registry().iter() {
        let name = operation.name;
        assert!(is_snake_case(name), "{name}");
        assert_eq!(names.iter().filter(|n| **n == name).count(), 1, "{name}");
        assert!(!operation.description.is_empty(), "{name}");
        assert!(operation.description.len() < 2_000, "{name}");
        assert_eq!(input_problems(&operation.input_schema), [""; 0], "{name}");
        assert_eq!(root_problems(&operation.output_schema), [""; 0], "{name}");
        // Output types tolerate fields a later version adds.
        assert_eq!(operation.output_schema.get("additionalProperties"), None);
        check_key_and_marker(operation);
    }
}

/// How the table of SPEC section 6 begins the row of an operation.
fn spec_row(name: &str, kind: OpKind, paths: Paths) -> String {
    let kind = match kind {
        OpKind::Read => "R",
        OpKind::Write {
            idempotency: Idempotency::Optional,
        } => "W",
        OpKind::Write {
            idempotency: Idempotency::Required,
        } => "W!",
    };
    let paths = if paths == Paths::None { "" } else { ", paths" };
    format!("| `{name}` | {kind}{paths} |")
}

#[test]
fn operations_have_the_kind_and_paths_the_specification_gives() {
    let spec = include_str!("../../../docs/SPEC.md");
    let write = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    // The notation for paths, whether or not such an operation is registered.
    let examples = [
        ("attachment_add", write, Paths::Reads),
        ("attachment_export", OpKind::Read, Paths::Writes),
    ];
    let registered = Buhin::registry()
        .iter()
        .map(|operation| (operation.name, operation.kind, operation.paths));
    for (name, kind, paths) in examples.into_iter().chain(registered) {
        let row = spec_row(name, kind, paths);
        assert!(spec.contains(&row), "{row}");
    }
}

/// Exactly the group `registry` uses the network.
fn has_the_right_network_flag(operation: &Operation) -> bool {
    operation.network == operation.name.starts_with("registry_")
}

#[test]
fn only_registry_operations_use_the_network() {
    for operation in Buhin::registry().iter() {
        assert!(has_the_right_network_flag(operation), "{}", operation.name);
    }
    // The rule finds both mistakes, whether or not there is an operation of that group.
    let local = Buhin::registry().get("part_get").unwrap();
    let mut flagged = local.clone();
    flagged.network = true;
    assert!(!has_the_right_network_flag(&flagged));
    let mut unflagged = local.clone();
    unflagged.name = "registry_toy";
    assert!(!has_the_right_network_flag(&unflagged));
}

#[test]
fn the_rules_reject_a_bad_schema() {
    let good = json!({
        "type": "object", "additionalProperties": false,
        "properties": {"patch": {"type": "object", "properties": {
            "name": {"type": "string"},
            // What is nested deeper has rules of its own.
            "holes": {"type": "array", "items": {
                "type": "object", "required": ["x_mm"],
                "properties": {"x_mm": {"type": "number"}, "notes": {"default": ""}},
            }},
        }}},
    });
    assert_eq!(input_problems(&good), [""; 0]);
    for (pointer, field, value) in [
        ("", "type", json!("array")),
        ("", "additionalProperties", json!(true)),
        ("", "oneOf", json!([])),
        ("", "anyOf", json!([])),
        ("", "allOf", json!([])),
        ("/properties", "a", json!({"$ref": "#/$defs/A"})),
        ("/properties/patch", "required", json!(["name"])),
        ("/properties/patch/properties/name", "default", json!("")),
    ] {
        let mut bad = good.clone();
        bad.pointer_mut(pointer).unwrap()[field] = value;
        assert_eq!(input_problems(&bad).len(), 1, "{bad}");
    }
}

#[test]
fn the_same_request_written_differently_is_one_request() {
    let home = TestHome::new();
    let buhin = home.open();
    let no_key = CallMeta::default();
    let first = r#"{"idempotency_key": "k", "name": "a", "category": "other",
                    "extra": {"x": 1, "y": {"b": 1, "a": 2}}}"#;
    let same = [
        (first, no_key.clone()),
        // Another order, also inside `extra`.
        (
            r#"{"extra": {"y": {"a": 2, "b": 1}, "x": 1}, "category": "other", "name": "a",
                "idempotency_key": "k"}"#,
            no_key.clone(),
        ),
        // Defaults spelled out.
        (
            r#"{"idempotency_key": "k", "name": "a", "category": "other", "stock_unit": "pcs",
                "mpn": null, "tags": [], "dimensions": {}, "initial_stock": 0,
                "extra": {"x": 1, "y": {"b": 1, "a": 2}}}"#,
            no_key,
        ),
        // The key beside the input, or in both places.
        (
            r#"{"name": "a", "category": "other", "extra": {"x": 1, "y": {"b": 1, "a": 2}}}"#,
            keyed("k"),
        ),
        (first, keyed("k")),
    ];
    let mut outputs = same.into_iter().map(|(input, meta)| {
        let input = serde_json::from_str(input).unwrap();
        buhin.call("part_create", input, &meta).unwrap()
    });
    let mut expected = outputs.next().unwrap();
    assert_eq!(expected.get("replayed"), None);
    expected["replayed"] = json!(true);
    for output in outputs {
        assert_eq!(output, expected);
    }
    assert_eq!(number(&home, PARTS), 1);
    assert_store_consistent(home.home());
}

#[test]
fn json_and_typed_calls_share_their_keys() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({"name": "a", "category": "other", "initial_stock": 2});
    let typed: PartCreateInput = serde_json::from_value(input.clone()).unwrap();
    let first = buhin.run::<PartCreate>(typed.clone(), &keyed("k")).unwrap();
    assert!(!first.replayed);
    let mut second = buhin.call("part_create", input, &keyed("k")).unwrap();
    assert_eq!(second["replayed"].take(), json!(true));
    assert_eq!(second["part"], json!(first.output.part));
    let third = buhin.run::<PartCreate>(typed, &keyed("k")).unwrap();
    assert!(third.replayed);
    assert_eq!(third.output, first.output);
    assert_eq!(number(&home, PARTS), 1);
    assert_store_consistent(home.home());
}

#[test]
fn a_key_belongs_to_one_input() {
    let home = TestHome::new();
    let buhin = home.open();
    for (op, first, second) in [
        (
            "part_create",
            json!({"name": "a", "category": "other"}),
            json!({"name": "b", "category": "other"}),
        ),
        // Also where the key is optional.
        ("project_create", json!({"name": "a"}), json!({"name": "b"})),
    ] {
        buhin.call(op, first.clone(), &keyed("k")).unwrap();
        let error = buhin.call(op, second, &keyed("k")).unwrap_err();
        assert_eq!(error.code().as_str(), "idempotency_conflict");
        assert_eq!(
            buhin.call(op, first, &keyed("k")).unwrap()["replayed"],
            true
        );
    }
    assert_store_consistent(home.home());
}

#[test]
fn a_replay_returns_the_first_result() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 5);
    let input = json!({"part_id": part, "quantity": 5, "reason": "lost"});
    let mut first = buhin
        .call("stock_remove", input.clone(), &keyed("k"))
        .unwrap();
    // By now the same call with a new key fails.
    fails(&buhin, "stock_remove", input.clone(), "insufficient_stock");
    first["replayed"] = json!(true);
    assert_eq!(
        buhin.call("stock_remove", input, &keyed("k")).unwrap(),
        first
    );
    assert_store_consistent(home.home());
}

#[test]
fn a_failed_call_does_not_use_up_its_key() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let remove = json!({"part_id": part, "quantity": 1, "reason": "lost"});
    let error = buhin
        .call("stock_remove", remove.clone(), &keyed("k"))
        .unwrap_err();
    assert_eq!(error.code().as_str(), "insufficient_stock");
    let add = json!({"part_id": part, "quantity": 1, "reason": "adjust"});
    call(&buhin, "stock_add", add).unwrap();
    let output = buhin.call("stock_remove", remove, &keyed("k")).unwrap();
    assert_eq!(output.get("replayed"), None);
    assert_store_consistent(home.home());
}

#[test]
fn keys_are_checked() {
    let home = TestHome::new();
    let buhin = home.open();
    let error_of = |input: Value, meta: &CallMeta| -> Error {
        buhin.call("part_create", input, meta).unwrap_err()
    };
    let without = json!({"name": "a", "category": "other"});
    let error = error_of(without.clone(), &CallMeta::default());
    assert_eq!(error.code().as_str(), "idempotency_key_required");

    let with = |key: Value| {
        let mut input = without.clone();
        input["idempotency_key"] = key;
        input
    };
    let no_key = CallMeta::default();
    for error in [
        error_of(with(json!("a")), &keyed("b")),
        error_of(with(json!("")), &no_key),
        error_of(with(json!("a".repeat(129))), &no_key),
        error_of(with(json!("é")), &no_key),
        error_of(with(json!(1)), &no_key),
        error_of(with(Value::Null), &no_key),
        error_of(without.clone(), &keyed("")),
    ] {
        assert_eq!(error.code().as_str(), "invalid_input");
        assert_eq!(error.details()["field"], "idempotency_key");
    }

    // A read has no key: beside the input it is ignored, inside it is an unknown field.
    let read = |input, meta: &CallMeta| buhin.call("catalog_describe", input, meta);
    read(json!({}), &keyed("k")).unwrap();
    let error = read(json!({"idempotency_key": "k"}), &no_key).unwrap_err();
    assert_eq!(error.details()["field"], "idempotency_key");

    // An optional key can be left out.
    let input = json!({"name": "a"});
    buhin.call("project_create", input, &no_key).unwrap();
    assert_eq!(number(&home, PARTS), 0);
    assert_store_consistent(home.home());
}

#[test]
fn errors_name_the_offending_field() {
    let home = TestHome::new();
    let buhin = home.open();
    let hole = json!({"x_mm": 1, "diameter_mm": 1});
    for (field, input) in [
        ("name", json!({"category": "other"})),
        ("name", json!({"name": 1, "category": "other"})),
        (
            "colour",
            json!({"name": "a", "category": "other", "colour": "red"}),
        ),
        (
            "tags[1]",
            json!({"name": "a", "category": "other", "tags": ["a", 2]}),
        ),
        (
            "dimensions.lenght_mm",
            json!({"name": "a", "category": "other", "dimensions": {"lenght_mm": 1}}),
        ),
        (
            "dimensions.mounting_holes[0].y_mm",
            json!({"name": "a", "category": "other", "dimensions": {"mounting_holes": [hole]}}),
        ),
    ] {
        rejects(&buhin, "part_create", input, field);
    }
    for input in [json!([]), json!("a"), Value::Null] {
        rejects(&buhin, "part_create", input, "input");
    }
    assert_store_consistent(home.home());
}

#[test]
fn unknown_operations_and_bad_actors_are_errors() {
    let home = TestHome::new();
    let buhin = home.open();
    fails(&buhin, "part_destroy", json!({}), "unknown_op");
    for actor in ["a".repeat(201), "a\nb".to_owned()] {
        let meta = CallMeta {
            actor,
            ..CallMeta::default()
        };
        let error = buhin.call("store_info", json!({}), &meta).unwrap_err();
        assert_eq!(error.code().as_str(), "invalid_input");
        assert_eq!(error.details()["field"], "actor");
    }
    assert_store_consistent(home.home());
}

#[test]
fn only_an_operation_with_a_path_takes_a_stand_in() {
    let home = TestHome::new();
    let buhin = home.open();
    let meta = CallMeta {
        idempotency_key: Some("k".to_owned()),
        stand_in: Some(home.home().root().join("none")),
        ..CallMeta::default()
    };
    for operation in Buhin::registry().iter() {
        let error = buhin.call(operation.name, json!({}), &meta).unwrap_err();
        let refused = error.details()["field"] == "file";
        assert_eq!(refused, operation.paths == Paths::None, "{error}");
        assert_eq!(error.code().as_str(), "invalid_input");
    }
    assert_store_consistent(home.home());
}

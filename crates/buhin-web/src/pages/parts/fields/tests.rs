use serde_json::json;

use super::*;

fn part(more: Value) -> Part {
    let mut part = json!({
        "id": "0193f1c0-0000-7000-8000-000000000001", "name": "10k", "category": "resistor",
        "stock_unit": "pcs", "on_hand": 0, "revision": 1, "archived": false,
        "created_at": "2026-12-24T10:00:00.000Z", "updated_at": "2026-12-24T10:00:00.000Z",
    });
    let more = more.as_object().unwrap().clone();
    part.as_object_mut().unwrap().extend(more);
    serde_json::from_value(part).unwrap()
}

fn full() -> Part {
    part(json!({
        "location": "Drawer A3", "manufacturer": "Yageo", "mpn": "RC0805", "package": "0805",
        "tags": ["smd", "two\nlines", "reel"],
        "dimensions": {
            "length_mm": 2.0, "width_mm": 1.25, "pin_count": 2, "weight_g": 0.01,
            "mounting_holes": [{"x_mm": 3.5, "y_mm": 3.0, "diameter_mm": 3.2}], "notes": "a\r\nb",
        },
        "params": {
            "resistance": {"text": "4.7 kΩ", "num": 4700.0, "unit": "Ω"},
            "remark": {"text": "one\ntwo"},
            "finish": {"text": "a: b"},
        },
        "extra": {"reel": 7, "box": {"a": [1, 2]}, "none": null},
        "description": "First.\r\nSecond.", "notes": "\nn",
    }))
}

/// The form of the part with other values in some of its controls.
fn form(part: &Part, other: &[(&str, &str)]) -> Values {
    let other = other
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
    let shown = shown(part);
    let names = [
        "name",
        "category",
        "location",
        "manufacturer",
        "mpn",
        "package",
        "params",
        "dimensions-length_mm",
        "dimensions-width_mm",
        "dimensions-pin_count",
        "dimensions-weight_g",
        "dimensions-mounting_holes",
        "dimensions-notes",
        "tags",
        "description",
        "notes",
        "extra",
    ];
    // The first value of a name counts.
    let rest = names.map(|name| (name.to_owned(), shown.get(name).replace('\n', "\r\n")));
    other.chain(rest).collect::<Vec<_>>().into()
}

fn patch(part: &Part, other: &[(&str, &str)]) -> Value {
    let changes = changes(part, &form(part, other));
    assert!(changes.errors.is_empty(), "{:?}", changes.errors);
    let patch = serde_json::to_value(&changes.patch).unwrap();
    assert_eq!(patch == json!({}), changes.differing.is_empty());
    patch
}

#[test]
fn an_untouched_form_changes_nothing() {
    for part in [part(json!({})), full()] {
        assert_eq!(patch(&part, &[]), json!({}));
    }
}

#[test]
fn a_value_that_is_only_written_differently_is_no_change() {
    for other in [
        ("dimensions-length_mm", "2.00"),
        ("dimensions-pin_count", " 02 "),
        ("dimensions-mounting_holes", "\n3.50,3 , 3.2\n"),
        ("tags", " smd\n\nreel "),
        ("params", "ohms: 4k7\n\n finish :a: b"),
        (
            "extra",
            "{\"box\":{\"a\":[1,2]},\"none\":null,\"reel\":7,\"x\":null}",
        ),
    ] {
        assert_eq!(patch(&full(), &[other]), json!({}), "{other:?}");
    }
}

#[test]
fn an_emptied_field_is_cleared() {
    for (name, expected) in [
        ("location", json!({"location": null})),
        ("mpn", json!({"mpn": null})),
        ("description", json!({"description": null})),
        ("notes", json!({"notes": null})),
        (
            "dimensions-length_mm",
            json!({"dimensions": {"length_mm": null}}),
        ),
        (
            "dimensions-pin_count",
            json!({"dimensions": {"pin_count": null}}),
        ),
        ("dimensions-notes", json!({"dimensions": {"notes": null}})),
        (
            "dimensions-mounting_holes",
            json!({"dimensions": {"mounting_holes": null}}),
        ),
        ("extra", json!({"extra": null})),
        // The entries with a line break are not in the form, so they stay.
        ("tags", json!({"tags": ["two\nlines"]})),
        (
            "params",
            json!({"params": {"finish": null, "resistance": null}}),
        ),
    ] {
        assert_eq!(patch(&full(), &[(name, " ")]), expected, "{name}");
    }
    let one = part(json!({"tags": ["smd"]}));
    assert_eq!(patch(&one, &[("tags", "")]), json!({"tags": []}));
}

#[test]
fn only_what_differs_is_sent() {
    let params = "resistance: 10k\nfinish: a: b\ntolerance: 1%";
    let extra = r#"{"reel": 8, "box": {"a": [1, 2]}, "new": "x"}"#;
    let holes = "3.5, 3, 3.2\n1, 2, 3";
    assert_eq!(
        patch(
            &full(),
            &[
                ("name", "11k"),
                ("params", params),
                ("extra", extra),
                ("tags", "smd"),
                ("dimensions-width_mm", "1.5"),
                ("dimensions-mounting_holes", holes),
            ]
        ),
        json!({
            "name": "11k",
            "params": {"resistance": "10k", "tolerance": "1%"},
            "extra": {"reel": 8, "none": null, "new": "x"},
            "tags": ["smd", "two\nlines"],
            "dimensions": {
                "width_mm": 1.5,
                "mounting_holes": [
                    {"x_mm": 3.5, "y_mm": 3.0, "diameter_mm": 3.2},
                    {"x_mm": 1.0, "y_mm": 2.0, "diameter_mm": 3.0},
                ],
            },
        })
    );
}

#[test]
fn every_error_is_found_at_once_and_names_its_line() {
    let values = vec![
        ("category", "resistor"),
        ("dimensions-length_mm", "2,5"),
        ("dimensions-pin_count", "4294967296"),
        ("dimensions-mounting_holes", "\n1, 2\n1, 2, 3, 4\n1, x, 3"),
        (
            "params",
            "resistance\n: 5\nx:\nohms: 1k\nresistance: 2k\nresistance_min: q",
        ),
        ("extra", "[1]"),
        ("initial_stock", "1.5"),
        ("allow_duplicate", "yes"),
    ];
    let values = values
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()));
    let errors = create(&values.collect::<Vec<_>>().into()).unwrap_err();
    let found: Vec<_> = errors
        .iter()
        .map(|error| {
            let message = error.message();
            let line = message.split(':').next().unwrap();
            let line = Some(line).filter(|line| line.starts_with("line "));
            let field = error.details()["field"].as_str().unwrap();
            (field, line.unwrap_or_default())
        })
        .collect();
    assert_eq!(
        found,
        [
            ("name", ""),
            ("dimensions.length_mm", ""),
            ("dimensions.pin_count", ""),
            ("dimensions.mounting_holes", "line 2"),
            ("dimensions.mounting_holes", "line 3"),
            ("dimensions.mounting_holes", "line 4"),
            ("params", "line 1"),
            ("params", "line 2"),
            ("params", "line 3"),
            ("params", "line 5"),
            ("params", "line 6"),
            ("extra", ""),
            ("initial_stock", ""),
            ("allow_duplicate", ""),
        ]
    );
}

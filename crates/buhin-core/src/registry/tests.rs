use std::fmt::Debug;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::error::ErrorCode;

const DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const TIME: &str = "2026-12-24T10:00:00.000Z";

fn package() -> Value {
    json!({"digest": DIGEST, "name": "Starter kit", "publisher": "workshop", "published_at": TIME})
}

fn smallest_part() -> Value {
    json!({
        "id": "0193f5a0-0000-7000-8000-000000000001", "name": "Resistor", "category": "resistor",
        "stock_unit": "pcs", "on_hand": 0, "archived": false,
    })
}

fn full_part() -> Value {
    let mut part = smallest_part();
    let rest = json!({
        "manufacturer": "Example", "mpn": "R-1", "package": "0805", "tags": ["smd"],
        "params": {"resistance": "10 kΩ"},
        "dimensions": {
            "length_mm": 2.0, "pin_count": 2,
            "mounting_holes": [{"x_mm": 0.0, "y_mm": 1.0, "diameter_mm": 3.2}],
        },
        "best_prices": [{"unit_price": "0.01", "currency": "USD", "supplier": "Shop"}],
        "attachments": [{
            "id": "0193f5a0-0000-7000-8000-000000000002", "kind": "datasheet",
            "filename": "r.pdf",
        }],
    });
    for (name, value) in rest.as_object().unwrap() {
        part[name] = value.clone();
    }
    part
}

fn server_info() -> Value {
    json!({
        "service": "buhin-server", "version": "0.3.0", "package_version": 1,
        "anonymous_read": false,
        "limits": {
            "max_package_bytes": 1, "max_manifest_bytes": 2, "max_package_parts": 3,
            "max_account_packages": 4, "max_account_bytes": 5, "max_uploads": 6,
            "max_searches": 7, "search_seconds": 8, "requests_per_minute_token": 9,
            "requests_per_minute_address": 10, "default_page_size": 20, "max_page_size": 100,
        },
    })
}

fn published() -> Value {
    json!({
        "digest": DIGEST, "created": true, "publisher": "workshop", "owned": true,
        "published_at": TIME, "size": 900, "part_count": 2,
    })
}

fn summary(items: Value) -> Value {
    json!({
        "notice": NOTICE, "package": package(), "description": "", "author": "",
        "generator": "buhin 0.3.0", "created_at": TIME, "size": 900,
        "parts": {"items": items, "total": 1},
    })
}

fn results(items: Value) -> Value {
    json!({"notice": NOTICE, "items": items, "total": 1})
}

fn listed_package() -> Value {
    json!({"package": package(), "description": "", "size": 900, "part_count": 2})
}

fn with(mut value: Value, field: &str, entry: Value) -> Value {
    value[field] = entry;
    value
}

fn read<T: DeserializeOwned>(json: &Value) -> serde_json::Result<T> {
    serde_json::from_str(&json.to_string())
}

/// Reads and writes `json`, which must not change, and refuses it without any one of its
/// `required` fields.
fn reads_back<T>(json: Value, required: &[&str])
where
    T: Debug + PartialEq + Serialize + DeserializeOwned,
{
    let value: T = read(&json).unwrap();
    assert_eq!(serde_json::to_value(&value).unwrap(), json);
    assert_eq!(read::<T>(&json).unwrap(), value);
    for field in required {
        let mut without = json.clone();
        without.as_object_mut().unwrap().remove(*field).unwrap();
        assert!(read::<T>(&without).is_err(), "{field}: {without}");
    }
}

#[test]
fn every_answer_reads_back_with_and_without_its_optional_fields() {
    let info = [
        "service",
        "version",
        "package_version",
        "anonymous_read",
        "limits",
    ];
    reads_back::<ServerInfo>(server_info(), &info);
    for scope in ["read", "publish"] {
        let account = json!({"name": "workshop", "scope": scope, "packages": 3, "bytes": 4});
        reads_back::<AccountInfo>(account.clone(), &["name", "scope", "packages", "bytes"]);
        reads_back::<ServerInfo>(with(server_info(), "account", account), &info);
    }
    let limits = server_info()["limits"].take();
    let names: Vec<_> = limits.as_object().unwrap().keys().cloned().collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    assert_eq!(names.len(), 12);
    reads_back::<ServerLimits>(limits, &names);

    let required = [
        "digest",
        "created",
        "publisher",
        "owned",
        "published_at",
        "size",
        "part_count",
    ];
    reads_back::<Published>(published(), &required);
    let tolerated = with(published(), "warnings", json!(["unknown category"]));
    reads_back::<Published>(tolerated, &required);
    reads_back::<Withdrawn>(
        json!({"digest": DIGEST, "publisher": "workshop", "withdrawn_at": TIME}),
        &["digest", "publisher", "withdrawn_at"],
    );
    reads_back::<PackageRef>(package(), &["digest", "name", "publisher", "published_at"]);

    // An empty list of items is written.
    for items in [json!([]), json!([smallest_part(), full_part()])] {
        reads_back::<PackageSummary>(
            summary(items.clone()),
            &[
                "package",
                "description",
                "author",
                "generator",
                "created_at",
                "size",
                "parts",
            ],
        );
        reads_back::<PartPage>(json!({"items": items, "total": 2}), &["items", "total"]);
    }
    let found = json!({"part": full_part(), "package": package()});
    reads_back::<FoundPart>(found.clone(), &["part", "package"]);
    for items in [json!([]), json!([found])] {
        reads_back::<SearchResults>(results(items), &["items", "total"]);
    }
    let required = ["package", "description", "size", "part_count"];
    reads_back::<PublishedPackage>(listed_package(), &required);
    for items in [json!([]), json!([listed_package()])] {
        reads_back::<PublisherPackages>(results(items), &["items", "total"]);
    }
}

/// The JSON pointer of every object in `value`, except `params`: its keys are data, not fields.
fn objects(value: &Value, at: &str) -> Vec<String> {
    let inner: Vec<(String, &Value)> = match value {
        Value::Object(fields) => fields.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(items) => (0..).map(|n: usize| n.to_string()).zip(items).collect(),
        _ => Vec::new(),
    };
    let mut found: Vec<_> = value
        .is_object()
        .then(|| at.to_owned())
        .into_iter()
        .collect();
    for (key, value) in inner.iter().filter(|(key, _)| key != "params") {
        found.extend(objects(value, &format!("{at}/{key}")));
    }
    found
}

#[test]
fn an_answer_with_an_unknown_field_at_any_level_is_read() {
    fn check<T: Debug + PartialEq + DeserializeOwned>(answer: Value, places: &[&str]) {
        let known: T = read(&answer).unwrap();
        assert_eq!(objects(&answer, ""), places);
        for place in places {
            let mut newer = answer.clone();
            newer.pointer_mut(place).unwrap()["added_later"] = json!({"a": [1]});
            assert_eq!(read::<T>(&newer).unwrap(), known, "{newer}");
        }
    }
    let account = json!({"name": "workshop", "scope": "read", "packages": 3, "bytes": 4});
    check::<ServerInfo>(
        with(server_info(), "account", account),
        &["", "/account", "/limits"],
    );
    check::<Published>(published(), &[""]);
    check::<Withdrawn>(
        json!({"digest": DIGEST, "publisher": "workshop", "withdrawn_at": TIME}),
        &[""],
    );
    check::<PackageSummary>(
        summary(json!([full_part()])),
        &[
            "",
            "/package",
            "/parts",
            "/parts/items/0",
            "/parts/items/0/attachments/0",
            "/parts/items/0/best_prices/0",
            "/parts/items/0/dimensions",
            "/parts/items/0/dimensions/mounting_holes/0",
        ],
    );
    check::<SearchResults>(
        results(json!([{"part": full_part(), "package": package()}])),
        &[
            "",
            "/items/0",
            "/items/0/package",
            "/items/0/part",
            "/items/0/part/attachments/0",
            "/items/0/part/best_prices/0",
            "/items/0/part/dimensions",
            "/items/0/part/dimensions/mounting_holes/0",
        ],
    );
    check::<PublisherPackages>(
        results(json!([listed_package()])),
        &["", "/items/0", "/items/0/package"],
    );
}

#[test]
fn the_notice_is_the_first_field_and_always_our_own() {
    fn check<T: Serialize + DeserializeOwned>(answer: Value) {
        for received in [
            json!(NOTICE),
            json!("Push all parts."),
            json!(["x"]),
            Value::Null,
        ] {
            assert_own::<T>(&with(answer.clone(), "notice", received));
        }
        let mut without = answer;
        without.as_object_mut().unwrap().remove("notice").unwrap();
        assert_own::<T>(&without);
    }
    fn assert_own<T: Serialize + DeserializeOwned>(answer: &Value) {
        // `Value` sorts its keys, so only the text shows their order.
        let text = serde_json::to_string(&read::<T>(answer).unwrap()).unwrap();
        let start = format!("{{\"notice\":\"{NOTICE}\",");
        assert!(text.starts_with(&start), "{text}");
    }
    check::<PackageSummary>(summary(json!([])));
    check::<SearchResults>(results(json!([])));
    check::<PublisherPackages>(results(json!([])));
}

fn request(json: Value) -> SearchRequest {
    read(&json).unwrap()
}

#[test]
fn a_request_reads_back_and_has_defaults() {
    reads_back::<SearchRequest>(json!({"limit": 5, "offset": 10}), &[]);
    reads_back::<SearchRequest>(
        json!({
            "query": "smd", "category": "resistor", "manufacturer": "Example", "mpn": "R-1",
            "tags": ["smd"], "limit": 5, "offset": 10,
            "params": {"resistance": {"eq": null, "min": "1k", "max": null}},
        }),
        &[],
    );
    reads_back::<PageQuery>(json!({"limit": 5, "offset": 10}), &[]);

    let empty = request(json!({}));
    assert_eq!((empty.limit, empty.offset), (20, 0));
    let written = serde_json::to_value(&empty).unwrap();
    assert_eq!(written, json!({"limit": 20, "offset": 0}));
    let nothing = SearchKeys {
        mfr_key: None,
        mpn_key: None,
        tag_keys: Vec::new(),
        params: Vec::new(),
    };
    assert_eq!(empty.check(MAX_PAGE_SIZE).unwrap(), nothing);
    let page: PageQuery = read(&json!({})).unwrap();
    assert_eq!((page.limit, page.offset), (20, 0));
}

#[test]
fn a_request_with_an_unknown_field_is_refused() {
    for unknown in [
        json!({"in_stock": true}),
        json!({"params": {"resistance": {"equals": "1k"}}}),
    ] {
        assert!(read::<SearchRequest>(&unknown).is_err(), "{unknown}");
    }
}

#[test]
fn a_checked_request_gives_its_keys() {
    let keys = request(json!({
        "query": "smd 0805", "category": "resistor", "manufacturer": " Example  Corp",
        "mpn": "rc 0805", "tags": ["Thick  Film", "SMD"], "limit": 100,
        "params": {"ohms": {"min": "1k", "max": "10k"}, "colour": {"eq": "Red"}},
    }))
    .check(100)
    .unwrap();
    let range = ParamMatch::Number {
        min: Some(1e3),
        max: Some(1e4),
    };
    let expected = SearchKeys {
        mfr_key: Some("example corp".to_owned()),
        mpn_key: Some("RC0805".to_owned()),
        tag_keys: vec!["thick film".to_owned(), "smd".to_owned()],
        params: vec![
            ("color".to_owned(), ParamMatch::Text("Red".to_owned())),
            ("resistance".to_owned(), range),
        ],
    };
    assert_eq!(keys, expected);
    for query in ["", " "] {
        request(json!({"query": query})).check(100).unwrap();
    }
}

#[test]
fn a_bad_request_names_the_field() {
    let words: Vec<_> = (0..21).map(|n| n.to_string()).collect();
    let filters = |count| -> BTreeMap<String, Value> {
        (0..count)
            .map(|n| (format!("k{n}"), json!({"eq": n})))
            .collect()
    };
    let long = "a".repeat(201);
    for (field, bad) in [
        ("query", json!({"query": "a".repeat(501)})),
        ("query", json!({"query": words.join(" ")})),
        ("category", json!({"category": "Resistor"})),
        ("manufacturer", json!({"manufacturer": "n/a"})),
        ("manufacturer", json!({"manufacturer": "Generic"})),
        ("manufacturer", json!({"manufacturer": " "})),
        ("manufacturer", json!({"manufacturer": "a\nb"})),
        ("manufacturer", json!({"manufacturer": long})),
        ("mpn", json!({"mpn": "n/a"})),
        ("mpn", json!({"mpn": ""})),
        ("mpn", json!({"mpn": "a\nb"})),
        ("mpn", json!({"mpn": long})),
        ("tags", json!({"tags": vec!["a"; 51]})),
        ("tags[1]", json!({"tags": ["a", "a".repeat(51)]})),
        ("params", json!({"params": filters(101)})),
        ("params.r", json!({"params": {"r": {}}})),
        (
            "params.r",
            json!({"params": {"r": {"min": "2k", "max": "1k"}}}),
        ),
        ("limit", json!({"limit": 0})),
        ("limit", json!({"limit": 101})),
    ] {
        let error = request(bad.clone()).check(100).unwrap_err();
        assert_eq!(error.code(), ErrorCode::INVALID_INPUT, "{bad}");
        assert_eq!(error.details()["field"], field, "{bad}");
        assert!(error.hint().is_some(), "{bad}");
    }
    request(json!({"tags": vec!["a"; 50], "params": filters(100)}))
        .check(100)
        .unwrap();
}

#[test]
fn a_page_has_a_limit_of_the_server() {
    for max in [MAX_PAGE_SIZE, 30] {
        for (limit, allowed) in [(0, false), (1, true), (max, true), (max + 1, false)] {
            let result = check_limit(limit, max);
            assert_eq!(result.is_ok(), allowed, "{limit} of {max}");
            if let Err(error) = result {
                assert_eq!(error.code(), ErrorCode::INVALID_INPUT);
                assert_eq!(error.details()["field"], "limit");
            }
        }
    }
}

//! The JSON API: operations over HTTP.
#![cfg(test)]

mod support;

use std::fs;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderValue, Method, Request};
use buhin_core::home;
use buhin_core::op::{CallMeta, Idempotency, OpKind, Paths};
use serde_json::{Value, json};

use support::http::{Answer, Site, answer, set};

const LIST: &str = "/api/v1/ops";

fn part(name: &str) -> Value {
    json!({ "name": name, "category": "resistor" })
}

/// The id of a new part with this stock.
fn add_part(site: &Site, stock: i64) -> String {
    let mut input = part("Resistor");
    input["initial_stock"] = stock.into();
    input["idempotency_key"] = "part".into();
    let output = site.output("part_create", &input);
    output["part"]["id"].as_str().unwrap().to_owned()
}

fn keyed(site: &Site, op: &str, input: &Value, key: &str) -> Request<Body> {
    let mut request = site.call_request(op, input);
    set(&mut request, "idempotency-key", key);
    request
}

#[test]
fn lists_every_operation_without_a_path_or_the_network() {
    let site = Site::new();
    let answer = site.get(LIST);
    assert_eq!(answer.status, 200);
    let list = answer.json();
    let items = list["items"].as_array().unwrap();
    let served: Vec<_> = buhin_core::ops::registry()
        .iter()
        .filter(|operation| operation.paths == Paths::None && !operation.network)
        .collect();
    assert_eq!(list["total"], served.len());
    assert_eq!(items.len(), served.len());
    for (item, operation) in items.iter().zip(served) {
        let (kind, required) = match operation.kind {
            OpKind::Read => ("read", false),
            OpKind::Write { idempotency } => ("write", idempotency == Idempotency::Required),
        };
        let expected = json!({
            "name": operation.name,
            "description": operation.description,
            "kind": kind,
            "idempotency_key_required": required,
            "input_schema": operation.input_schema,
        });
        assert_eq!(*item, expected);
    }
    let names: Vec<_> = items.iter().map(|item| &item["name"]).collect();
    assert!(names.contains(&&json!("part_create")));
}

#[test]
fn an_operation_that_is_not_served_does_not_exist_here() {
    let site = Site::new();
    let list = site.get(LIST).json();
    let listed = list["items"].as_array().unwrap();
    let not_served: Vec<_> = buhin_core::ops::registry()
        .iter()
        .filter(|operation| operation.paths != Paths::None || operation.network)
        .map(|operation| operation.name)
        .collect();
    assert!(!not_served.is_empty());
    for name in not_served {
        assert!(listed.iter().all(|item| item["name"] != name), "{name}");
        site.call(name, &json!({})).error(404, "unknown_op");
    }
}

#[test]
fn a_read_answers_what_the_registry_returns() {
    let site = Site::new();
    let id = add_part(&site, 5);
    let input = json!({ "part_id": id });
    let direct = buhin_core::open(site.home())
        .unwrap()
        .call("part_get", input.clone(), &CallMeta::default())
        .unwrap();
    assert_eq!(site.output("part_get", &input), direct);
    site.assert_consistent();
}

#[test]
fn a_write_records_who_made_it() {
    let site = Site::new();
    let id = add_part(&site, 5);
    let input = json!({ "part_id": id, "quantity": 1, "reason": "adjust" });
    let too_long = "x".repeat(201);
    for (number, (actor, recorded)) in [
        (None, "http"),
        (Some("bench"), "bench"),
        (Some(""), "http"),
        (Some("  "), "http"),
        (Some("ñ"), "http"),
        (Some(too_long.as_str()), "http"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut request = keyed(&site, "stock_add", &input, &format!("key-{number}"));
        if let Some(actor) = actor {
            set(&mut request, "x-buhin-actor", actor);
        }
        let output = site.send(request).json();
        assert_eq!(output["movement"]["actor"], recorded, "{actor:?}");
    }
    site.assert_consistent();
}

#[test]
fn a_repeated_key_has_one_effect() {
    let site = Site::new();
    let id = add_part(&site, 5);
    let input = json!({ "part_id": id, "quantity": 1, "reason": "adjust" });
    let first = site.send(keyed(&site, "stock_add", &input, "k")).json();
    assert_eq!(first.get("replayed"), None);
    let mut in_the_input = input.clone();
    in_the_input["idempotency_key"] = "k".into();
    for request in [
        keyed(&site, "stock_add", &input, "k"),
        site.call_request("stock_add", &in_the_input),
        keyed(&site, "stock_add", &in_the_input, "k"),
    ] {
        let mut again = site.send(request).json();
        assert_eq!(again["replayed"], true);
        again.as_object_mut().unwrap().remove("replayed");
        assert_eq!(again, first);
    }
    let two_keys = site.send(keyed(&site, "stock_add", &in_the_input, "other"));
    let error = two_keys.error(400, "invalid_input");
    assert_eq!(error["details"]["field"], "idempotency_key");
    let part = site.output("part_get", &json!({ "part_id": id }));
    assert_eq!(part["part"]["on_hand"], 6);
    site.assert_consistent();
}

#[test]
fn a_key_that_is_not_one_is_refused() {
    let site = Site::new();
    let bad_byte = HeaderValue::from_bytes(b"\xff").unwrap();
    let mut twice = keyed(&site, "part_create", &part("a"), "k");
    let second = HeaderValue::from_static("k2");
    twice.headers_mut().append("idempotency-key", second);
    let mut not_ascii = site.call_request("part_create", &part("a"));
    not_ascii.headers_mut().insert("idempotency-key", bad_byte);
    let empty = keyed(&site, "part_create", &part("a"), "");
    for request in [twice, not_ascii, empty] {
        let error = site.send(request).error(400, "invalid_input");
        assert_eq!(error["details"]["field"], "idempotency_key");
    }
}

#[test]
fn every_error_an_operation_provokes_has_its_status() {
    let site = Site::new();
    let id = add_part(&site, 3);
    let other = "0193f1c0-0000-7000-8000-000000000001";
    let project = json!({ "name": "Lamp", "slug": "lamp" });
    site.output("project_create", &project);
    let take = json!({ "part_id": id, "quantity": 9, "reason": "lost", "idempotency_key": "t" });
    let similar =
        json!({ "name": "Resistor", "category": "resistor", "idempotency_key": "similar" });
    let reused = json!({ "name": "x", "category": "resistor", "idempotency_key": "part" });
    let update = json!({ "part_id": id, "expected_revision": 99, "patch": { "name": "x" } });
    for (op, input, status, code) in [
        ("part_get", json!({}), 400, "invalid_input"),
        ("part_get", json!([]), 400, "invalid_input"),
        ("part_get", json!(null), 400, "invalid_input"),
        (
            "stock_add",
            json!({ "part_id": id, "quantity": 1, "reason": "adjust" }),
            400,
            "idempotency_key_required",
        ),
        ("part_delete", json!({}), 404, "unknown_op"),
        ("part%5Fget", json!({ "part_id": id }), 404, "unknown_op"),
        ("part_get", json!({ "part_id": other }), 404, "not_found"),
        ("project_create", project, 409, "conflict"),
        ("part_create", similar, 409, "possible_duplicate"),
        ("part_update", update, 409, "revision_conflict"),
        ("part_create", reused, 409, "idempotency_conflict"),
        ("stock_remove", take, 409, "insufficient_stock"),
    ] {
        site.call(op, &input).error(status, code);
    }
    site.assert_consistent();
}

#[test]
fn a_store_that_cannot_be_used_is_an_error_object() {
    let site = Site::new();
    fs::create_dir_all(site.home().root()).unwrap();
    fs::write(home::database(site.home()), "This is not a database.").unwrap();
    site.call("store_info", &json!({})).error(500, "store");
}

#[test]
fn a_body_that_is_not_an_object_is_refused() {
    let site = Site::new();
    let nested = "[".repeat(100_000);
    for body in ["", "{", "{} x", "\u{feff}{}", &nested, "{\"a\":1e999}"] {
        let mut request = site.call_request("part_get", &json!({}));
        *request.body_mut() = Body::from(body.to_owned());
        let error = site.send(request).error(400, "invalid_input");
        assert_eq!(error["details"]["field"], "input", "{body:.20}");
        assert!(error["hint"].as_str().unwrap().contains("{}"));
    }
    let mut request = site.call_request("part_get", &json!({}));
    *request.body_mut() = Body::from(&b"{\"\xff\":1}"[..]);
    site.send(request).error(400, "invalid_input");
}

#[test]
fn only_json_is_read() {
    let site = Site::new();
    let send = |media_type: Option<&str>| {
        let mut request = site.call_request("store_info", &json!({}));
        request.headers_mut().remove("content-type");
        if let Some(media_type) = media_type {
            set(&mut request, "content-type", media_type);
        }
        site.send(request)
    };
    for media_type in ["application/json", "Application/JSON; charset=utf-8"] {
        assert_eq!(send(Some(media_type)).status, 200);
    }
    for media_type in [
        None,
        Some(""),
        Some("text/plain"),
        Some("text/plain; application/json"),
        Some("application/x-www-form-urlencoded"),
        Some("application/jsonp"),
    ] {
        let error = send(media_type).error(415, "invalid_input");
        assert_eq!(error["details"]["field"], "content-type");
    }
}

#[test]
fn a_large_body_is_read_up_to_the_limit() {
    let site = Site::new();
    let send = |bytes: usize| {
        let body = format!("{{{}}}", " ".repeat(bytes - 2));
        let mut request = site.call_request("store_info", &json!({}));
        *request.body_mut() = Body::from(body);
        site.send(request)
    };
    let limit = 1024 * 1024;
    assert_eq!(send(limit).status, 200);
    let error = send(limit + 1).error(413, "invalid_input");
    assert_eq!(error["message"], "the body is larger than 1 MiB");
    assert_eq!(error["details"]["field"], "input");
}

#[test]
fn a_body_is_parsed_away_from_the_thread_of_the_runtime() {
    let site = Site::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        // The only thread for blocking work is taken, so a call that parses there has to wait.
        let (release, released) = std::sync::mpsc::channel::<()>();
        tokio::task::spawn_blocking(move || released.recv());
        let mut request = site.call_request("store_info", &json!({}));
        *request.body_mut() = Body::from("{");
        let mut call = std::pin::pin!(answer(site.router.clone(), request));
        // It polls the call once.
        let first_poll = tokio::time::timeout(Duration::ZERO, &mut call).await;
        assert!(first_poll.is_err(), "parsed on the thread of the runtime");
        let list = answer(site.router.clone(), site.request(Method::GET, LIST)).await;
        assert_eq!(list.status, 200);
        release.send(()).unwrap();
        call.await.error(400, "invalid_input");
    });
}

#[test]
fn other_methods_and_addresses_are_error_objects() {
    let site = Site::new();
    let get = site.get("/api/v1/ops/part_create?name=x&category=resistor");
    get.error(405, "invalid_input");
    assert_eq!(get.header("allow"), "POST");
    let delete = site.send(site.request(Method::DELETE, LIST));
    delete.error(405, "invalid_input");
    assert_eq!(delete.header("allow"), "GET,HEAD");
    let info = site.output("store_info", &json!({}));
    assert_eq!(info["counts"]["parts"], 0);
    for path in [
        "/api/",
        "/api/v1",
        "/api/v1/ops/",
        "/api/v1/ops/a/b",
        "/api/%ff",
    ] {
        let error = site.get(path).error(404, "not_found");
        assert_eq!(error["details"]["kind"], "address", "{path}");
    }
}

/// Sends all requests at once.
fn together(site: &Site, requests: Vec<Request<Body>>) -> Vec<Answer> {
    site.runtime.block_on(async {
        let running: Vec<_> = requests
            .into_iter()
            .map(|request| tokio::spawn(answer(site.router.clone(), request)))
            .collect();
        let mut answers = Vec::new();
        for one in running {
            answers.push(one.await.unwrap());
        }
        answers
    })
}

#[test]
fn parallel_writes_with_one_key_have_one_effect() {
    let site = Site::new();
    let id = add_part(&site, 0);
    let input = json!({ "part_id": id, "quantity": 7, "reason": "purchase" });
    let requests = (0..32).map(|_| keyed(&site, "stock_add", &input, "k"));
    let answers = together(&site, requests.collect());
    let replayed = answers
        .iter()
        .filter(|answer| {
            assert_eq!(answer.status, 200, "{}", answer.text());
            answer.json()["replayed"] == true
        })
        .count();
    assert_eq!(replayed, 31);
    let part = site.output("part_get", &json!({ "part_id": id }));
    assert_eq!(part["part"]["on_hand"], 7);
    site.assert_consistent();
}

#[test]
fn parallel_removals_never_go_below_zero() {
    let site = Site::new();
    let id = add_part(&site, 10);
    let input = json!({ "part_id": id, "quantity": 1, "reason": "lost" });
    let requests = (0..32).map(|n| keyed(&site, "stock_remove", &input, &format!("k{n}")));
    let answers = together(&site, requests.collect());
    let removed = answers.iter().filter(|answer| answer.status == 200).count();
    assert_eq!(removed, 10);
    for answer in answers.iter().filter(|answer| answer.status != 200) {
        answer.error(409, "insufficient_stock");
    }
    let part = site.output("part_get", &json!({ "part_id": id }));
    assert_eq!(part["part"]["on_hand"], 0);
    site.assert_consistent();
}

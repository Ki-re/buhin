//! The calls of a remote store over HTTP.
#![cfg(test)]

mod support;

use axum::body::Body;
use axum::http::{Method, Request};
use buhin_core::Buhin;
use buhin_core::op::Paths;
use serde_json::{Value, json};
use support::http::{Answer, Reach, Site, TOKEN, set};

const MEDIA_TYPE: &str = "application/vnd.buhin.call";
const MAX_LINE: usize = 8 * 1024 * 1024;

fn request(site: &Site, body: impl Into<Vec<u8>>) -> Request<Body> {
    let body = body.into();
    let mut request = site.request(Method::POST, "/api/v1/call");
    set(&mut request, "content-type", MEDIA_TYPE);
    set(&mut request, "content-length", &body.len().to_string());
    *request.body_mut() = Body::from(body);
    request
}

fn line(call: &Value) -> String {
    format!("{call}\n")
}

#[track_caller]
fn send(site: &Site, call: &Value) -> Answer {
    site.send(request(site, line(call)))
}

/// The output of a call that has to succeed.
#[track_caller]
fn output(answer: &Answer) -> Value {
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_eq!(answer.header("content-type"), MEDIA_TYPE);
    assert_eq!(
        answer.header("content-length"),
        answer.body.len().to_string()
    );
    assert_eq!(answer.header("cache-control"), "no-store");
    let line = answer.text().strip_suffix('\n').unwrap();
    assert!(!line.contains('\n'));
    serde_json::from_str(line).unwrap()
}

fn info() -> Value {
    json!({"protocol": 1, "op": "store_info", "input": {}})
}

#[test]
fn a_call_has_its_actor_and_key_in_the_line() {
    let site = Site::new();
    let create = json!({
        "protocol": 1, "op": "part_create", "idempotency_key": "a",
        "input": {"name": "4.7 kΩ", "category": "resistor", "notes": "a\nb"},
    });
    let part = output(&send(&site, &create))["part"].take();
    assert_eq!(part["name"], "4.7 kΩ");
    assert_eq!(part["notes"], "a\nb");
    assert_eq!(output(&send(&site, &create))["replayed"], true);

    let add = |key: &str, actor: Option<&str>| {
        let input = json!({"part_id": part["id"], "quantity": 1, "reason": "purchase"});
        let mut call =
            json!({"protocol": 1, "op": "stock_add", "input": input, "idempotency_key": key});
        if let Some(actor) = actor {
            call["actor"] = actor.into();
        }
        let mut request = request(&site, line(&call));
        // Only the line counts.
        set(&mut request, "x-buhin-actor", "header");
        set(&mut request, "idempotency-key", "header");
        site.send(request)
    };
    for (key, actor, expected) in [
        ("b", Some("Zoë"), json!("Zoë")),
        ("c", Some(""), Value::Null),
        ("d", None, Value::Null),
    ] {
        assert_eq!(output(&add(key, actor))["movement"]["actor"], expected);
    }
    let error = add("e", Some("a\nb")).error(400, "invalid_input");
    assert_eq!(error["details"]["field"], "actor");
    site.assert_consistent();
}

#[test]
fn errors_have_the_status_of_the_api() {
    let site = Site::new();
    let call =
        |op: &str, input: Value| send(&site, &json!({"protocol": 1, "op": op, "input": input}));
    call("part_get", json!({})).error(400, "invalid_input");
    call("part_get", json!([])).error(400, "invalid_input");
    let unknown = json!({"part_id": "01940000-0000-7000-8000-000000000000"});
    call("part_get", unknown).error(404, "not_found");
    let part = json!({"name": "A", "category": "other"});
    call("part_create", part).error(400, "idempotency_key_required");
    site.assert_consistent();
}

#[test]
fn a_malformed_call_names_what_is_wrong() {
    let site = Site::new();
    let changed = |name: &str, value: Value| {
        let mut call = info();
        call[name] = value;
        line(&call)
    };
    let without = |name: &str| {
        let mut call = info();
        call.as_object_mut().unwrap().remove(name);
        line(&call)
    };
    let newer = json!({"protocol": 2, "op": "store_info", "input": {}, "stream": true});
    for (body, field) in [
        (String::new(), "line"),
        (info().to_string(), "line"),
        ("\n".to_owned(), "line"),
        ("[1]\n".to_owned(), "line"),
        (line(&newer), "protocol"),
        (changed("protocol", json!("1")), "protocol"),
        (without("protocol"), "protocol"),
        (changed("stream", json!(true)), "stream"),
        (without("op"), "op"),
        (changed("op", json!(1)), "op"),
        (without("input"), "input"),
        (changed("actor", json!(1)), "actor"),
        (changed("idempotency_key", json!(null)), "idempotency_key"),
        (line(&info()) + "x", "file"),
        (line(&info()) + "\n", "file"),
    ] {
        let error = site
            .send(request(&site, body.clone()))
            .error(400, "invalid_input");
        assert_eq!(error["details"]["field"], field, "{body}");
        if ["protocol", "stream"].contains(&field) {
            assert!(error["hint"].as_str().unwrap().contains("Update"));
        }
    }
}

#[test]
fn an_operation_with_a_path_or_the_network_is_unknown() {
    let site = Site::new();
    for operation in Buhin::registry().iter() {
        if operation.paths == Paths::None && !operation.network {
            continue;
        }
        let call = json!({"protocol": 1, "op": operation.name, "input": {}});
        for body in [line(&call), line(&call) + "file"] {
            site.send(request(&site, body)).error(404, "unknown_op");
        }
    }
    let call = json!({"protocol": 1, "op": "no_such", "input": {}});
    send(&site, &call).error(404, "unknown_op");
}

#[test]
fn a_line_has_at_most_8_mib() {
    let site = Site::new();
    let padded = |length: usize| {
        let call = info().to_string();
        call.clone() + &" ".repeat(length - call.len()) + "\n"
    };
    output(&site.send(request(&site, padded(MAX_LINE))));
    let answer = site.send(request(&site, padded(MAX_LINE + 1)));
    let error = answer.error(413, "invalid_input");
    assert!(error["message"].as_str().unwrap().contains("8 MiB"));
}

#[test]
fn the_type_and_the_length_are_required() {
    let site = Site::new();
    for media_type in ["application/json", "text/plain", ""] {
        let mut request = request(&site, line(&info()));
        set(&mut request, "content-type", media_type);
        let error = site.send(request).error(415, "invalid_input");
        assert_eq!(error["details"]["field"], "content-type");
    }
    let mut request = request(&site, line(&info()));
    request.headers_mut().remove("content-length");
    let error = site.send(request).error(400, "invalid_input");
    assert_eq!(error["details"]["field"], "content-length");

    let answer = site.get("/api/v1/call");
    answer.error(405, "invalid_input");
    assert_eq!(answer.header("allow"), "POST");
}

#[test]
fn the_rules_of_the_server_hold() {
    let site = Site::new();
    for (name, value) in [
        ("host", "evil.example.com"),
        ("origin", "https://evil.example.com"),
        ("sec-fetch-site", "cross-site"),
    ] {
        let mut request = request(&site, line(&info()));
        set(&mut request, name, value);
        let error = site.send(request).error(403, "invalid_input");
        assert_eq!(error["details"]["field"], name);
    }

    for reach in [Reach::LoopbackWithToken, Reach::Public] {
        let site = Site::reached(reach);
        let login = site.get("/login");
        let csrf = login.hidden("csrf");
        let login = site.post("/login", &[("csrf", &csrf), ("token", TOKEN)]);
        let cookie = login.header("set-cookie").split(';').next().unwrap();
        assert!(cookie.contains('='), "{login:?}");
        let with = |name: &'static str, value: &str| {
            let mut request = request(&site, line(&info()));
            set(&mut request, name, value);
            site.send(request)
        };
        output(&with("authorization", &format!("Bearer {TOKEN}")));
        with("authorization", "Bearer wrong").error(401, "invalid_input");
        // The cookie of the web view opens the pages only.
        with("cookie", cookie).error(401, "invalid_input");
    }
}

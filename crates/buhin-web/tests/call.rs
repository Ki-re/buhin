//! The calls of a remote store over HTTP.
#![cfg(test)]

mod support;

use std::fs;
use std::path::Path;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request};
use buhin_core::home;
use buhin_core::testkit::TestHome;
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
    let export = json!({
        "protocol": 1, "op": "package_export", "input": {"all": true, "dest": ""}, "file": true,
    });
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
        (changed("file", json!(1)), "file"),
        (changed("file", json!(["a", "b"])), "file"),
        (changed("file", json!(true)), "file"),
        (changed("file", json!(true)) + "x", "file"),
        (line(&export) + "x", "file"),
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
fn an_operation_with_the_network_is_unknown() {
    let site = Site::new();
    for operation in buhin_core::ops::registry().iter() {
        if !operation.network {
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

/// The files of requests, of which none may stay.
#[track_caller]
fn assert_no_upload(site: &Site) {
    let left: Vec<_> = fs::read_dir(home::tmp(site.home()))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

fn add_part(site: &Site) -> String {
    let call = json!({
        "protocol": 1, "op": "part_create", "idempotency_key": "part",
        "input": {"name": "Relay", "category": "other"},
    });
    let part = output(&send(site, &call))["part"].take();
    part["id"].as_str().unwrap().to_owned()
}

/// A call that brings a file, or says so.
fn attach(part: &str, path: &str, key: &str) -> Value {
    json!({
        "protocol": 1, "op": "attachment_add", "idempotency_key": key, "file": true,
        "input": {"part_id": part, "path": path},
    })
}

#[test]
fn a_path_of_the_caller_is_never_opened() {
    let site = Site::new();
    let part = add_part(&site);
    let dir = TestHome::new();
    let secret = dir.home().root().join("secret.txt");
    fs::write(&secret, "secret").unwrap();
    let path = secret.to_str().unwrap();
    let name = |error: &Value| {
        let text = error.to_string();
        for hidden in ["secret", "upload-", "tmp"] {
            assert!(!text.contains(hidden), "{text}");
        }
        assert!(text.contains("`path`"), "{text}");
    };

    // No file came.
    let mut call = attach(&part, path, "a");
    call.as_object_mut().unwrap().remove("file");
    name(&send(&site, &call).error(500, "io"));
    for op in ["package_import", "package_inspect"] {
        let call = json!({"protocol": 1, "op": op, "input": {"path": path}});
        name(&send(&site, &call).error(500, "io"));
    }
    // One came, and it is the content.
    let call = attach(&part, path, "b");
    let added = output(&site.send(request(&site, line(&call) + "sent\nfile")));
    assert_eq!(added["attachment"]["filename"], "secret.txt");
    assert_eq!(added["attachment"]["size"], 9);
    // One came with a call that fails.
    for op in ["package_import", "package_inspect"] {
        let call = json!({"protocol": 1, "op": op, "input": {"path": path}, "file": true});
        let answer = site.send(request(&site, line(&call) + "no package"));
        let error = answer.error(422, "package_invalid").to_string();
        assert!(!error.contains("secret") && !error.contains("upload-"));
    }

    // A destination is not written to.
    let id = &added["attachment"]["id"];
    for (op, input) in [
        ("attachment_export", json!({"attachment_id": id})),
        ("package_export", json!({"all": true})),
    ] {
        for dest in [dir.home().root(), &secret, Path::new("relative")] {
            let mut input = input.clone();
            input["dest"] = dest.to_str().unwrap().into();
            input["overwrite"] = true.into();
            let answer = send(&site, &json!({"protocol": 1, "op": op, "input": input}));
            assert_eq!(answer.status, 200);
            assert_eq!(answer.header("content-type"), MEDIA_TYPE);
            assert_eq!(
                answer.header("content-length"),
                answer.body.len().to_string()
            );
            let end = answer.body.iter().position(|byte| *byte == b'\n').unwrap();
            let output: Value = serde_json::from_slice(&answer.body[..end]).unwrap();
            let file = &answer.body[end + 1..];
            assert_eq!(output["size"], file.len());
            if op == "attachment_export" {
                assert_eq!(output["path"], "secret.txt");
                assert_eq!(file, b"sent\nfile");
            } else {
                assert_eq!(output["path"], "Buhin parts.buhin");
                assert!(file.starts_with(b"PK"));
            }
        }
    }
    assert_eq!(fs::read(&secret).unwrap(), b"secret");
    assert_eq!(fs::read_dir(dir.home().root()).unwrap().count(), 1);
    // The last piece was taken, so the task that sent it ends.
    site.runtime
        .block_on(async { tokio::time::sleep(Duration::from_millis(200)).await });
    assert_no_upload(&site);
    site.assert_consistent();
}

#[test]
fn a_remembered_call_needs_no_file() {
    let site = Site::new();
    let part = add_part(&site);
    let mut call = attach(&part, "/b/a.step", "k");
    // A file can be empty.
    let first = output(&send(&site, &call));
    assert_eq!(first["attachment"]["size"], 0);
    assert_eq!(output(&send(&site, &call))["replayed"], true);
    call.as_object_mut().unwrap().remove("file");
    assert_eq!(output(&send(&site, &call))["replayed"], true);
    call["input"]["path"] = "/c/a.step".into();
    send(&site, &call).error(409, "idempotency_conflict");
    assert_no_upload(&site);
    site.assert_consistent();
}

#[test]
fn a_file_has_a_limit_and_has_to_arrive() {
    let site = Site::new();
    let part = add_part(&site);
    let line = line(&attach(&part, "/a.step", "k"));
    let with_length = |length: usize| {
        let mut request = request(&site, line.clone() + "start");
        set(&mut request, "content-length", &length.to_string());
        request
    };
    let largest = 256 * 1024 * 1024;
    let error = site
        .send(with_length(line.len() + largest + 1))
        .error(413, "invalid_input");
    assert_eq!(error["details"]["field"], "file");
    assert!(error["message"].as_str().unwrap().contains("256 MiB"));

    let start = (line.clone() + "start").into_bytes();
    let (answer, waited) = site.send_and_stall(with_length(line.len() + largest), start);
    answer.error(408, "invalid_input");
    assert_eq!(waited.as_secs(), 60);
    assert_no_upload(&site);
    let parts = output(&send(
        &site,
        &json!({"protocol": 1, "op": "part_get", "input": {"part_id": part}}),
    ));
    assert!(parts["part"].get("attachments").is_none(), "{parts}");
    site.assert_consistent();
}

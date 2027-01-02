//! The client against servers that misbehave.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::error;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// What a server does with one request.
enum Act {
    /// Sends this and waits for the next request.
    Send(Vec<u8>),
    /// Sends this and closes the connection.
    SendAndClose(Vec<u8>),
    /// Says nothing until the client is gone.
    Stall,
}

/// A server that treats one request after the other so, and returns them with their connection.
struct Server {
    url: String,
    thread: JoinHandle<(Vec<(usize, String)>, TcpListener)>,
}

impl Server {
    fn new(acts: Vec<Act>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let thread = thread::spawn(move || {
            let mut requests = Vec::new();
            let mut acts = acts.into_iter().peekable();
            let mut connection = 0;
            while acts.peek().is_some() {
                let (mut stream, _) = listener.accept().unwrap();
                connection += 1;
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                while acts.peek().is_some()
                    && let Some(request) = read_request(&mut reader, &mut stream)
                {
                    requests.push((connection, request));
                    match acts.next().unwrap() {
                        Act::Send(bytes) => send(&mut stream, &bytes),
                        Act::SendAndClose(bytes) => {
                            send(&mut stream, &bytes);
                            break;
                        }
                        Act::Stall => {
                            let _ = reader.read(&mut [0]);
                        }
                    }
                }
            }
            (requests, listener)
        });
        Self { url, thread }
    }

    fn client(&self) -> Remote {
        let second = Duration::from_secs(5);
        let timeouts = Timeouts {
            connect: second,
            total: Some(second),
            ..TIMEOUTS
        };
        let mut remote = Remote::new(&self.url, Some(TOKEN), None).unwrap();
        remote.agent = http::agent(&self.url, timeouts, true);
        remote.file_agent = remote.agent.clone();
        remote
    }

    /// Every request with its connection, after it is certain that no more came.
    fn requests(self) -> Vec<(usize, String)> {
        let (requests, listener) = self.thread.join().unwrap();
        listener.set_nonblocking(true).unwrap();
        assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        requests
    }
}

/// The client may be gone when it has seen enough.
fn send(stream: &mut impl Write, bytes: &[u8]) {
    let _ = stream.write_all(bytes);
}

fn read_request(reader: &mut impl BufRead, stream: &mut TcpStream) -> Option<String> {
    let mut request = String::new();
    let mut length = 0;
    loop {
        let start = request.len();
        if reader.read_line(&mut request).unwrap_or(0) == 0 {
            return None;
        }
        let line = request[start..].trim().to_ascii_lowercase();
        if let Some(value) = line.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        if line.is_empty() {
            break;
        }
    }
    send(stream, b"HTTP/1.1 100 Continue\r\n\r\n");
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    Some(request + std::str::from_utf8(&body).unwrap())
}

fn answer(status: &str, media_type: &str, body: &str) -> Vec<u8> {
    let length = body.len();
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {media_type}\r\nContent-Length: {length}\r\n\r\n{body}"
    )
    .into_bytes()
}

fn success(body: &str) -> Vec<u8> {
    answer("200 OK", CALL_MEDIA_TYPE, body)
}

fn error(status: &str, error: &Value) -> Vec<u8> {
    answer(
        status,
        "application/json; charset=utf-8",
        &error.to_string(),
    )
}

fn call(remote: &Remote, op: &str) -> Result<Value> {
    let operation = crate::ops::registry().get(op).unwrap();
    remote.call(operation, &json!({}), &CallMeta::default())
}

/// The error of a read and of a write that get this answer.
fn errors(bytes: &[u8]) -> [Error; 2] {
    ["part_get", "stock_add"].map(|op| {
        let server = Server::new(vec![Act::SendAndClose(bytes.to_vec())]);
        let error = call(&server.client(), op).unwrap_err();
        assert_eq!(server.requests().len(), 1);
        error
    })
}

fn may_have_happened(error: &Error) -> bool {
    error.hint().unwrap().contains("may have taken effect")
}

#[test]
fn a_call_is_one_line_and_so_is_its_output() {
    let server = Server::new(vec![Act::Send(success("{\"a\":1.5}\n"))]);
    let meta = CallMeta {
        actor: "Zoë".to_owned(),
        idempotency_key: Some("k".to_owned()),
    };
    let operation = crate::ops::registry().get("stock_add").unwrap();
    let input = json!({"note": "a\nb"});
    let output = server.client().call(operation, &input, &meta).unwrap();
    assert_eq!(output, json!({"a": 1.5}));
    let requests = server.requests();
    let (head, body) = requests[0].1.split_once("\r\n\r\n").unwrap();
    let head = head.to_ascii_lowercase();
    assert!(head.starts_with("post /api/v1/call http/1.1\r\n"), "{head}");
    assert!(head.contains(&format!("\r\nauthorization: bearer {TOKEN}")));
    assert!(head.contains("\r\ncontent-type: application/vnd.buhin.call"));
    let line = body.strip_suffix('\n').unwrap();
    assert!(!line.contains('\n'));
    assert_eq!(
        serde_json::from_str::<Value>(line).unwrap(),
        json!({"protocol": 1, "op": "stock_add", "input": input, "actor": "Zoë", "idempotency_key": "k"})
    );
}

#[test]
fn without_a_token_an_actor_and_a_key_none_is_sent() {
    let server = Server::new(vec![Act::Send(success("{}\n"))]);
    let remote = Remote::new(&server.url, None, None).unwrap();
    call(&remote, "store_info").unwrap();
    let request = &server.requests()[0].1;
    assert!(!request.to_ascii_lowercase().contains("authorization"));
    assert!(request.ends_with("{\"protocol\":1,\"op\":\"store_info\",\"input\":{}}\n"));
}

#[test]
fn a_refusal_before_the_body_arrives() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        while line != "\r\n" {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        send(&mut &stream, &answer("401 Unauthorized", "text/plain", ""));
        // As `buhin serve` does, because it did not read the body. That never comes.
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut rest = Vec::new();
        let _ = reader.read_to_end(&mut rest);
        rest
    });
    let error = call(&Remote::new(&url, None, None).unwrap(), "stock_add").unwrap_err();
    assert_eq!(error.code(), error::UNAUTHORIZED);
    assert!(server.join().unwrap().is_empty());
}

#[test]
fn an_answer_to_the_head_alone_is_no_answer_to_the_call() {
    for status in ["500 Internal Server Error", "502 Bad Gateway", "503 No"] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            while !lines.next().unwrap().unwrap().is_empty() {}
            send(&mut &stream, &answer(status, "text/html", "<p>proxy</p>"));
            stream.shutdown(std::net::Shutdown::Write).unwrap();
            // The body never comes.
            assert!(lines.next().is_none_or(|line| line.is_err()));
        });
        let error = call(&Remote::new(&url, None, None).unwrap(), "stock_add").unwrap_err();
        server.join().unwrap();
        assert_eq!(error.code(), error::UNAVAILABLE);
        assert_eq!(error.hint(), Some(CHECK_ADDRESS), "{status}");
    }
}

#[test]
fn a_connection_is_kept_and_a_closed_one_is_replaced() {
    let server = Server::new(vec![
        Act::Send(success("{}\n")),
        Act::SendAndClose(success("{}\n")),
        Act::Send(success("{}\n")),
    ]);
    let remote = server.client();
    for _ in 0..2 {
        call(&remote, "stock_add").unwrap();
    }
    // Until the end of the connection has arrived.
    thread::sleep(Duration::from_millis(100));
    call(&remote, "stock_add").unwrap();
    let connections: Vec<_> = server.requests().iter().map(|request| request.0).collect();
    assert_eq!(connections, [1, 1, 2]);
}

#[test]
fn a_request_that_a_kept_connection_lost_is_not_sent_again() {
    let server = Server::new(vec![
        Act::Send(success("{}\n")),
        Act::SendAndClose(Vec::new()),
    ]);
    let remote = server.client();
    call(&remote, "stock_add").unwrap();
    let error = call(&remote, "stock_add").unwrap_err();
    assert_eq!(error.code(), error::UNAVAILABLE);
    assert_eq!(error.details()["reason"], "network");
    assert!(may_have_happened(&error));
    let connections: Vec<_> = server.requests().iter().map(|request| request.0).collect();
    assert_eq!(connections, [1, 1]);
}

#[test]
fn a_lost_or_unusable_answer_says_that_a_write_may_have_happened() {
    let whole = success("{\"a\":1}\n");
    let cut = whole[..whole.len() - 3].to_vec();
    let no_length = b"HTTP/1.1 200 OK\r\nContent-Type: application/vnd.buhin.call\r\n\
                      Connection: close\r\n\r\n{}\n";
    let html = |status| answer(status, "text/html", "<p>proxy</p>");
    // `buhin serve` never answers with 502 or 504, so this is not its error.
    let theirs = json!({"code": "busy", "message": "m", "hint": "h", "retryable": true});
    for (bytes, reason) in [
        (Vec::new(), "network"),
        (cut, "network"),
        (html("502 Bad Gateway"), "network"),
        (html("503 Service Unavailable"), "network"),
        (html("504 Gateway Timeout"), "network"),
        (error("502 Bad Gateway", &theirs), "network"),
        (error("504 Gateway Timeout", &theirs), "network"),
        (html("500 Internal Server Error"), "response"),
        (html("200 OK"), "response"),
        (answer("200 OK", "application/json", "{}\n"), "response"),
        (no_length.to_vec(), "response"),
        (success("{}"), "response"),
        (success("{}\n{}\n"), "response"),
        (success("{\n}\n"), "response"),
        (success("[]\n"), "response"),
        (success("nonsense\n"), "response"),
    ] {
        let text = String::from_utf8_lossy(&bytes);
        let [read, write] = errors(&bytes);
        for error in [&read, &write] {
            assert_eq!(error.code(), error::UNAVAILABLE, "{text}");
            assert_eq!(error.details()["reason"], reason, "{text}");
        }
        assert!(!may_have_happened(&read), "{text}");
        assert!(may_have_happened(&write), "{text}");
    }
}

#[test]
fn a_refused_call_had_no_effect() {
    let address = json!({
        "code": "not_found", "message": "m", "details": {"kind": "address"}, "retryable": false,
    });
    let part = json!({
        "code": "not_found", "message": "theirs", "hint": "their hint",
        "details": {"kind": "part"}, "retryable": false,
    });
    let new_code = json!({"code": "new", "message": "m", "retryable": false});
    let busy = json!({"code": "busy", "message": "m", "retryable": true});
    let moved = "HTTP/1.1 307 Temporary Redirect\r\nLocation: https://evil.example.com/\r\n\
                 Content-Length: 0\r\n\r\n";
    for (bytes, code, hint) in [
        (
            error("401 Unauthorized", &part),
            "unauthorized",
            "BUHIN_TOKEN",
        ),
        (error("404 Not Found", &address), "unavailable", "update"),
        (error("404 Not Found", &part), "not_found", "their hint"),
        (error("503 Service Unavailable", &busy), "busy", ""),
        (
            error("400 Bad Request", &new_code),
            "unavailable",
            "BUHIN_URL",
        ),
        (moved.into(), "unavailable", "BUHIN_URL"),
        (
            answer("413 Content Too Large", "text/html", "<p>proxy</p>"),
            "unavailable",
            "proxy in front of `buhin serve` refuses a call of this size",
        ),
    ] {
        for error in errors(&bytes) {
            assert_eq!(error.code().as_str(), code);
            let given = error.hint().unwrap_or_default();
            assert!(
                given.contains(hint) && !given.contains("may have"),
                "{given}"
            );
            if code == "unavailable" {
                assert_eq!(error.details()["reason"], "response");
                assert!(!error.retryable());
            }
            let shown = json!(error).to_string();
            assert!(!shown.contains(TOKEN) && !shown.contains("evil"), "{shown}");
        }
    }
    let [read, _] = errors(&error("404 Not Found", &part));
    assert_eq!(Some(read), error::from_wire(&part));
}

#[test]
fn an_error_with_the_token_is_not_passed_on() {
    let token = r#"0123456789"abcdef\0123456789abcdef"#;
    let text = format!("Bearer {token}!");
    let in_address = json!({"kind": "address", "id": text});
    let error_with = |member: &str, value: Value| {
        let mut error = json!({
            "code": "not_found", "message": "m", "details": {"kind": "part"}, "retryable": false,
        });
        error[member] = value;
        error
    };
    for (status, body) in [
        ("404 Not Found", error_with("message", json!(text))),
        ("404 Not Found", error_with("hint", json!(text))),
        ("404 Not Found", error_with("details", in_address)),
        (
            "500 Internal Server Error",
            error_with("details", json!({"a": [1, {"b": text}]})),
        ),
        (
            "503 Service Unavailable",
            error_with("details", json!({"a": {text.as_str(): null}})),
        ),
    ] {
        let server = Server::new(vec![Act::SendAndClose(error(status, &body))]);
        let remote = Remote::new(&server.url, Some(token), None).unwrap();
        let error = call(&remote, "stock_add").unwrap_err();
        server.requests();
        let status: u16 = status[..3].parse().unwrap();
        let mut expected = unusable(status);
        if status >= 500 {
            expected = expected.with_hint(MAY_HAVE_HAPPENED);
        }
        assert_eq!(error, expected, "{body}");
    }
}

#[test]
fn an_answer_without_end_is_refused() {
    // One says how long it is, the other does not.
    for head in ["Content-Length: 999999999999", "Transfer-Encoding: chunked"] {
        let mut bytes =
            format!("HTTP/1.1 200 OK\r\nContent-Type: {CALL_MEDIA_TYPE}\r\n{head}\r\n\r\n")
                .into_bytes();
        bytes.extend(format!("800\r\n{}\r\n", " ".repeat(0x800)).as_bytes());
        // It goes on: the connection stays open.
        let server = Server::new(vec![Act::Send(bytes)]);
        let mut remote = server.client();
        assert_eq!(remote.max_answer, 64 * 1024 * 1024);
        if head.starts_with("Transfer") {
            remote.max_answer = 1024;
        }
        let error = call(&remote, "stock_add").unwrap_err();
        assert_eq!(error.details()["reason"], "response", "{head}");
        assert!(may_have_happened(&error));
        drop(remote);
        server.requests();
    }
}

#[test]
fn a_server_that_says_nothing_is_given_up() {
    assert_eq!(TIMEOUTS.connect, Duration::from_secs(10));
    assert_eq!(TIMEOUTS.total, Some(Duration::from_secs(120)));
    let server = Server::new(vec![Act::Stall]);
    let timeouts = Timeouts {
        // Enough to send the request on a busy machine, or the call would not have arrived.
        total: Some(Duration::from_secs(3)),
        ..TIMEOUTS
    };
    let mut remote = server.client();
    remote.agent = http::agent(&server.url, timeouts, true);
    let started = Instant::now();
    let error = call(&remote, "stock_add").unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(120));
    assert_eq!(error.details()["reason"], "timeout");
    assert!(may_have_happened(&error));
    server.requests();
}

#[test]
fn a_server_that_is_not_there_got_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let error = call(&Remote::new(&url, None, None).unwrap(), "stock_add").unwrap_err();
    assert_eq!(error.details()["reason"], "network");
    assert!(error.retryable());
    assert!(!may_have_happened(&error));
    assert!(error.hint().unwrap().contains("BUHIN_URL"));
}

#[test]
fn a_host_name_that_does_not_resolve_got_nothing() {
    // No label is longer than 63 characters, so no name server has to be asked.
    let url = format!("https://{}.example.com", "a".repeat(64));
    let error = call(&Remote::new(&url, None, None).unwrap(), "stock_add").unwrap_err();
    assert_eq!(error.details()["reason"], "network");
    assert_eq!(error.hint(), Some(CHECK_ADDRESS));
}

#[test]
fn only_a_body_that_was_taken_may_have_had_an_effect() {
    let plain: &[u8] = b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
    for (scheme, bytes, expected) in [
        // The TLS handshake fails.
        ("https", &b""[..], false),
        ("https", plain, false),
        // The server closes after the head.
        ("http", b"", false),
        // It asks for the body and does not say what became of it.
        ("http", b"HTTP/1.1 100 Continue\r\n\r\n", true),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("{scheme}://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut received = Vec::new();
            // All there is before the client waits: its first TLS message, or the head.
            while !received.ends_with(b"\r\n\r\n") {
                let mut buffer = [0; 4096];
                let length = stream.read(&mut buffer).unwrap();
                received.extend(&buffer[..length]);
                if scheme == "https" {
                    break;
                }
            }
            send(&mut stream, bytes);
        });
        let error = call(&Remote::new(&url, None, None).unwrap(), "stock_add").unwrap_err();
        server.join().unwrap();
        let case = format!("{scheme} {}", String::from_utf8_lossy(bytes));
        assert_eq!(error.code(), error::UNAVAILABLE, "{case}");
        assert_eq!(error.details()["reason"], "network", "{case}");
        assert_eq!(may_have_happened(&error), expected, "{case}");
    }
}

#[test]
fn what_it_does_not_offer_or_is_too_large_is_not_sent() {
    let server = Server::new(Vec::new());
    let remote = server.client();
    for operation in crate::ops::registry().iter() {
        assert_eq!(Remote::offers(operation), !operation.network);
        if !operation.network {
            continue;
        }
        let error = call(&remote, operation.name).unwrap_err();
        assert_eq!(error.code(), ErrorCode::UNKNOWN_OP);
        assert!(error.hint().unwrap().contains("Run this operation there"));
    }
    let operation = crate::ops::registry().get("stock_add").unwrap();
    let input = json!({"note": "x".repeat(MAX_CALL_LINE)});
    let error = remote
        .call(operation, &input, &CallMeta::default())
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::INVALID_INPUT);
    assert!(server.requests().is_empty());
}

#[test]
fn an_unsafe_address_or_token_is_refused_without_repeating_it() {
    for url in [
        "buhin.example.com",
        "http://buhin.example.com",
        "http://192.0.2.1:7341",
        "https://buhin.example.com?a=1",
        "https://me:secret@buhin.example.com",
    ] {
        let error = Remote::new(url, None, None).unwrap_err();
        assert_eq!(error.code(), ErrorCode::INVALID_INPUT, "{url}");
        assert_eq!(error.details()["field"], "BUHIN_URL");
        assert!(!json!(error).to_string().contains("secret"));
    }
    for token in ["", "secret", "secret secret secret secret secret secret"] {
        let error = Remote::new("https://buhin.example.com", Some(token), None).unwrap_err();
        assert_eq!(error.details()["field"], "token");
        assert!(!json!(error).to_string().contains("secret"));
    }
    let remote = Remote::new("https://buhin.example.com/a/", Some(TOKEN), None).unwrap();
    assert_eq!(remote.url, "https://buhin.example.com/a/api/v1/call");
    assert!(!format!("{remote:?}").contains(TOKEN));
}

/// A client with a local home that does not exist, and the directory beside it for files.
fn client_with_files(server: &Server) -> (Remote, TempDir) {
    let dir = TempDir::new().unwrap();
    let mut remote = server.client();
    remote.home = Some(dir.path().join("none"));
    (remote, dir)
}

fn call_with(remote: &Remote, op: &str, input: &Value, key: Option<&str>) -> Result<Value> {
    let meta = CallMeta {
        idempotency_key: key.map(str::to_owned),
        ..CallMeta::default()
    };
    remote.call(crate::ops::registry().get(op).unwrap(), input, &meta)
}

#[test]
fn the_fields_with_a_path_are_those_the_client_knows() {
    for operation in crate::ops::registry().iter() {
        let properties = &operation.input_schema["properties"];
        let has = |name: &str| properties.get(name).is_some();
        assert_eq!(has("path"), operation.paths == Paths::Reads);
        assert_eq!(has("dest"), operation.paths == Paths::Writes);
        if operation.paths == Paths::Writes {
            assert!(operation.output_schema["properties"].get("size").is_some());
            assert!(has("overwrite") && operation.kind == OpKind::Read);
        }
    }
}

#[test]
fn a_call_with_a_file_may_take_long_but_not_stand_still() {
    assert_eq!(FILE_TIMEOUTS.connect, Duration::from_secs(10));
    assert_eq!(FILE_TIMEOUTS.total, None);
    assert_eq!(FILE_TIMEOUTS.answer, Some(Duration::from_secs(600)));
    assert_eq!(FILE_TIMEOUTS.per_read, Some(Duration::from_secs(30)));
    assert_eq!(FILE_TIMEOUTS.per_write, Some(Duration::from_secs(30)));
    let remote = Remote::new("https://buhin.example.com", None, None).unwrap();
    for (agent, global) in [
        (&remote.agent, TIMEOUTS.total),
        (&remote.file_agent, FILE_TIMEOUTS.total),
    ] {
        assert_eq!(agent.config().timeouts().global, global);
    }
}

#[test]
fn the_content_of_a_file_is_sent_and_its_path_is_not() {
    let acts = || Act::Send(success("{}\n"));
    let server = Server::new(vec![acts(), acts(), acts()]);
    let (remote, dir) = client_with_files(&server);
    let other = dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    for (path, content) in [
        (dir.path().join("a.step"), "line\nline"),
        (other.join("a.step"), ""),
    ] {
        std::fs::write(&path, content).unwrap();
        let input = json!({"path": path.to_str().unwrap(), "part_id": "p"});
        call_with(&remote, "attachment_add", &input, Some("k")).unwrap();
    }
    let input = json!({"dest": dir.path().to_str().unwrap(), "attachment_id": "a"});
    // This answer has no file.
    call_with(&remote, "attachment_export", &input, None).unwrap_err();

    let requests = server.requests();
    let sent: Vec<_> = requests
        .iter()
        .map(|(_, request)| {
            let (_, body) = request.split_once("\r\n\r\n").unwrap();
            let (line, file) = body.split_once('\n').unwrap();
            let directory = dir.path().file_name().unwrap().to_str().unwrap();
            assert!(!request.contains(directory), "{request}");
            (serde_json::from_str::<Value>(line).unwrap(), file)
        })
        .collect();
    assert_eq!(sent[0].1, "line\nline");
    assert_eq!(sent[1].1, "");
    for (call, _) in &sent[..2] {
        assert_eq!(call["file"], true);
        assert_eq!(call["input"]["part_id"], "p");
        assert!(call["input"]["path"].as_str().unwrap().ends_with("/a.step"));
    }
    // The same key with another path has to be another request.
    assert_ne!(sent[0].0["input"]["path"], sent[1].0["input"]["path"]);
    assert_eq!(
        sent[2].0["input"],
        json!({"dest": "", "attachment_id": "a"})
    );
    assert!(sent[2].0.get("file").is_none());
}

#[test]
fn a_file_that_is_gone_is_sent_for_only_when_the_call_can_be_a_repeated_one() {
    let io = json!({"code": "io", "message": "theirs", "retryable": false});
    let conflict = json!({"code": "idempotency_conflict", "message": "m", "retryable": false});
    let server = Server::new(vec![
        Act::Send(success("{\"replayed\":true}\n")),
        Act::Send(error("500 Internal Server Error", &io)),
        Act::Send(error("409 Conflict", &conflict)),
    ]);
    let (remote, dir) = client_with_files(&server);
    let path = dir.path().join("gone");
    let mut input = json!({"path": path.to_str().unwrap()});
    let gone = call_with(&remote, "attachment_add", &input, None).unwrap_err();
    assert_eq!(gone.code(), ErrorCode::IO);
    // Nothing remembers a read.
    let read = call_with(&remote, "package_inspect", &input, Some("k")).unwrap_err();
    assert_eq!(read, gone);

    let again = call_with(&remote, "attachment_add", &input, Some("k")).unwrap();
    assert_eq!(again["replayed"], true);
    input["idempotency_key"] = "k".into();
    let error = call_with(&remote, "package_import", &input, None).unwrap_err();
    assert_eq!(error, gone);
    let error = call_with(&remote, "package_import", &input, None).unwrap_err();
    assert_eq!(error.code(), ErrorCode::IDEMPOTENCY_CONFLICT);
    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    for (_, request) in requests {
        assert!(request.ends_with("}\n") && !request.contains("\"file\""));
    }
}

#[test]
fn a_file_of_another_size_than_announced_ends_the_request() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a");
    std::fs::write(&path, "12345").unwrap();
    // The last piece is held back, which for an empty file is the line.
    for (size, sent, is_whole) in [
        (5, "{}\n12345", true),
        (6, "{}\n12345", false),
        (3, "{}\n", false),
        (0, "", false),
    ] {
        let mut body = Body {
            line: b"{}\n",
            file: Some(File::open(&path).unwrap().take(size)),
            is_used: false,
            broken: None,
        };
        let mut bytes = Vec::new();
        assert_eq!(body.read_to_end(&mut bytes).is_ok(), is_whole, "{size}");
        assert_eq!(body.broken.is_none(), is_whole, "{size}");
        assert_eq!(bytes, sent.as_bytes(), "{size}");
    }
}

#[test]
fn a_file_that_changes_while_it_is_sent_has_no_effect() {
    for new_size in [0, 3, 7] {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a");
        std::fs::write(&path, "12345").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let changed = path.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0_u64;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim().to_ascii_lowercase();
                if let Some(value) = line.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                if line.is_empty() {
                    break;
                }
            }
            // The client has announced the size and waits.
            let file = File::options().write(true).open(changed).unwrap();
            file.set_len(new_size).unwrap();
            send(&mut stream, b"HTTP/1.1 100 Continue\r\n\r\n");
            let mut body = Vec::new();
            // The client may reset the connection.
            let _ = reader.take(length).read_to_end(&mut body);
            (length, body.len() as u64)
        });
        let remote = Remote::new(&url, None, Some(dir.path().join("home"))).unwrap();
        let input = json!({"path": path.to_str().unwrap()});
        let error = call_with(&remote, "attachment_add", &input, None).unwrap_err();
        assert_eq!(error.code(), ErrorCode::IO, "{new_size}: {error}");
        assert!(!may_have_happened(&error), "{new_size}");
        let (announced, received): (u64, u64) = server.join().unwrap();
        assert!(
            received < announced,
            "{new_size}: {received} of {announced}"
        );
    }
}

#[test]
fn a_file_of_an_untrue_answer_leaves_nothing() {
    let line = |path: &str, size: usize| {
        let output = json!({"path": path, "size": size});
        format!("{output}\n")
    };
    let whole = success(&(line("a.step", 5) + "12345"));
    let cut = |bytes: &[u8], by: usize| bytes[..bytes.len() - by].to_vec();
    let endless = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {CALL_MEDIA_TYPE}\r\n\
         Content-Length: 999999999999999\r\n\r\n"
    );
    let no_length = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {CALL_MEDIA_TYPE}\r\nConnection: close\r\n\r\n{}12345",
        line("a.step", 5)
    );
    let moved = "HTTP/1.1 307 Temporary Redirect\r\nLocation: https://evil.example.com/\r\n\
                 Content-Length: 0\r\n\r\n";
    let huge = line("a.step", 999_999_999_999_999);
    let huge = format!(
        "{}{huge}",
        endless.replace(
            "999999999999999",
            &(huge.len() + 999_999_999_999_999).to_string()
        )
    );
    for (bytes, reason) in [
        (cut(&whole, 2), "network"),
        (cut(&whole, 7), "network"),
        (success(&(line("a.step", 4) + "12345")), "response"),
        (success(&(line("a.step", 6) + "12345")), "response"),
        (success("{\"path\":\"a.step\"}\n12345"), "response"),
        (success("{\"size\":5}\n12345"), "response"),
        (success("nonsense\n12345"), "response"),
        (success("{}"), "response"),
        (no_length.into(), "response"),
        (
            (endless.clone() + &line("a.step", 5) + "12345").into(),
            "response",
        ),
        ((endless + &" ".repeat(3000)).into(), "response"),
        (huge.into(), "response"),
        (moved.into(), "response"),
        (success(&(line("../a.step", 5) + "12345")), "response"),
        (success(&(line("/tmp/a.step", 5) + "12345")), "response"),
        (success(&(line(r"C:\a.step", 5) + "12345")), "response"),
        (success(&(line("a.step:b", 5) + "12345")), "response"),
        (success(&(line("NUL", 5) + "12345")), "response"),
        (success(&(line("..", 5) + "12345")), "response"),
        (success(&(line("", 5) + "12345")), "response"),
    ] {
        let server = Server::new(vec![Act::SendAndClose(bytes.clone())]);
        let (mut remote, dir) = client_with_files(&server);
        remote.max_answer = 2048;
        let input = json!({"dest": dir.path().to_str().unwrap()});
        let error = call_with(&remote, "attachment_export", &input, None).unwrap_err();
        let text = String::from_utf8_lossy(&bytes);
        assert_eq!(error.code(), error::UNAVAILABLE, "{text}");
        assert_eq!(error.details()["reason"], reason, "{text}");
        assert!(!may_have_happened(&error));
        let shown = json!(error).to_string();
        assert!(!shown.contains(TOKEN) && !shown.contains("evil"), "{shown}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "{text}");
        server.requests();
    }

    let server = Server::new(vec![Act::Send(whole.clone()), Act::Send(whole)]);
    let (remote, dir) = client_with_files(&server);
    let mut input = json!({"dest": dir.path().to_str().unwrap()});
    for overwrite in [false, true] {
        input["overwrite"] = overwrite.into();
        let output = call_with(&remote, "attachment_export", &input, None).unwrap();
        let path = dir.path().join("a.step");
        assert_eq!(output["path"], path.to_str().unwrap());
        assert_eq!(std::fs::read(path).unwrap(), b"12345");
    }
    let requests = server.requests();
    // The file was taken to its end, so the connection was kept.
    assert_eq!(requests[1].0, 1);
}

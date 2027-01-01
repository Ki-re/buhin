//! The client against servers that misbehave.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use serde_json::json;

use super::*;
use crate::Buhin;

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
            total: second,
            ..TIMEOUTS
        };
        Remote::with_timeouts(&self.url, Some(TOKEN), timeouts).unwrap()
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
    let operation = Buhin::registry().get(op).unwrap();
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
        stand_in: None,
    };
    let operation = Buhin::registry().get("stock_add").unwrap();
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
    let remote = Remote::new(&server.url, None).unwrap();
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
    let error = call(&Remote::new(&url, None).unwrap(), "stock_add").unwrap_err();
    assert_eq!(error.code(), ErrorCode::Unauthorized);
    assert!(server.join().unwrap().is_empty());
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
    assert_eq!(error.code(), ErrorCode::Unavailable);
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
            assert_eq!(error.code(), ErrorCode::Unavailable, "{text}");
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
    assert_eq!(Some(read), Error::from_wire(&part));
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
        let remote = Remote::new(&server.url, Some(token)).unwrap();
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
    assert_eq!(TIMEOUTS.total, Duration::from_secs(120));
    let server = Server::new(vec![Act::Stall]);
    let timeouts = Timeouts {
        // Enough to send the request on a busy machine, or the call would not have arrived.
        total: Duration::from_secs(3),
        ..TIMEOUTS
    };
    let remote = Remote::with_timeouts(&server.url, None, timeouts).unwrap();
    let started = Instant::now();
    let error = call(&remote, "stock_add").unwrap_err();
    assert!(started.elapsed() < TIMEOUTS.total);
    assert_eq!(error.details()["reason"], "timeout");
    assert!(may_have_happened(&error));
    server.requests();
}

#[test]
fn a_server_that_is_not_there_got_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let error = call(&Remote::new(&url, None).unwrap(), "stock_add").unwrap_err();
    assert_eq!(error.details()["reason"], "network");
    assert!(error.retryable());
    assert!(!may_have_happened(&error));
    assert!(error.hint().unwrap().contains("BUHIN_URL"));
}

#[test]
fn a_host_name_that_does_not_resolve_got_nothing() {
    // No label is longer than 63 characters, so no name server has to be asked.
    let url = format!("https://{}.example.com", "a".repeat(64));
    let error = call(&Remote::new(&url, None).unwrap(), "stock_add").unwrap_err();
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
        let error = call(&Remote::new(&url, None).unwrap(), "stock_add").unwrap_err();
        server.join().unwrap();
        let case = format!("{scheme} {}", String::from_utf8_lossy(bytes));
        assert_eq!(error.code(), ErrorCode::Unavailable, "{case}");
        assert_eq!(error.details()["reason"], "network", "{case}");
        assert_eq!(may_have_happened(&error), expected, "{case}");
    }
}

#[test]
fn what_it_does_not_offer_or_is_too_large_is_not_sent() {
    let server = Server::new(Vec::new());
    let remote = server.client();
    for operation in Buhin::registry().iter() {
        let is_offered = operation.paths == Paths::None && !operation.network;
        assert_eq!(Remote::offers(operation), is_offered, "{}", operation.name);
        if is_offered {
            continue;
        }
        let error = call(&remote, operation.name).unwrap_err();
        assert_eq!(error.code(), ErrorCode::UnknownOp);
        let hint = error.hint().unwrap();
        assert!(hint.contains("on the machine") || hint.contains("Run this operation there"));
        assert_eq!(hint.contains("Registries"), operation.network);
    }
    let operation = Buhin::registry().get("stock_add").unwrap();
    let input = json!({"note": "x".repeat(MAX_CALL_LINE)});
    let error = remote
        .call(operation, &input, &CallMeta::default())
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::InvalidInput);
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
        let error = Remote::new(url, None).unwrap_err();
        assert_eq!(error.code(), ErrorCode::InvalidInput, "{url}");
        assert_eq!(error.details()["field"], "BUHIN_URL");
        assert!(!json!(error).to_string().contains("secret"));
    }
    for token in ["", "secret", "secret secret secret secret secret secret"] {
        let error = Remote::new("https://buhin.example.com", Some(token)).unwrap_err();
        assert_eq!(error.details()["field"], "token");
        assert!(!json!(error).to_string().contains("secret"));
    }
    let remote = Remote::new("https://buhin.example.com/a/", Some(TOKEN)).unwrap();
    assert_eq!(remote.url, "https://buhin.example.com/a/api/v1/call");
    assert!(!format!("{remote:?}").contains(TOKEN));
}

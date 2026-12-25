//! `buhin serve`: web view and HTTP API through the real binary (SPEC R41).
#![cfg(test)]
#![cfg(feature = "web")]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use buhin_core::testkit::TestHome;
use serde_json::{Value, json};

use common::{assert_clean, buhin, run};

const READY_DEADLINE: Duration = Duration::from_secs(30);
const TOKEN_A: &str = "0123456789abcdef0123456789abcdef";
const TOKEN_B: &str = "fedcba9876543210fedcba9876543210";

struct RunningServer {
    child: Child,
    address: String,
    token: Option<String>,
}

impl RunningServer {
    fn start(command: &mut Command) -> Result<Self, String> {
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = BufReader::new(child.stderr.take().unwrap());
        let (tx, rx) = channel();
        thread::spawn(move || {
            for line in stderr.lines() {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
        });
        Self::wait_ready(child, rx)
    }

    fn wait_ready(mut child: Child, lines: Receiver<String>) -> Result<Self, String> {
        let deadline = Instant::now() + READY_DEADLINE;
        let mut address = None;
        let mut token = None;
        let mut seen = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("server did not become ready; stderr: {seen:?}"));
            }
            match lines.recv_timeout(remaining) {
                Ok(line) => {
                    if let Some(url) = line.strip_prefix("Buhin is at ") {
                        address = Some(url.to_owned());
                    } else if let Some(secret) = line.strip_prefix("Access token: ") {
                        token = Some(secret.to_owned());
                    } else if line == "Press Ctrl-C to stop." {
                        return Ok(Self {
                            child,
                            address: address.expect("missing greeting URL"),
                            token,
                        });
                    }
                    seen.push(line);
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(seen.join("\n"));
                }
            }
        }
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Sends one HTTP/1.1 request with `Connection: close` and returns `(status_line, body)`.
fn http_exchange(
    connect_addr: &str,
    method: &str,
    path: &str,
    host: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (String, String) {
    let mut stream = TcpStream::connect(connect_addr).unwrap();
    stream.set_read_timeout(Some(READY_DEADLINE)).unwrap();
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() {
        request.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, response_body) = response
        .split_once("\r\n\r\n")
        .unwrap_or((response.as_str(), ""));
    let status = head.lines().next().unwrap_or("").to_owned();
    (status, response_body.to_owned())
}

fn spawn_on_free_non_loopback_port(home: &Path, origin: &str) -> (RunningServer, SocketAddr) {
    for _ in 0..5 {
        let probe = TcpListener::bind("127.0.0.2:0").unwrap();
        let bind = probe.local_addr().unwrap();
        drop(probe);
        let mut command = buhin(home);
        command.args([
            "serve",
            "--bind",
            &bind.to_string(),
            "--public-origin",
            origin,
        ]);
        match RunningServer::start(&mut command) {
            Ok(server) => return (server, bind),
            Err(stderr) if stderr.contains("cannot listen on") => continue,
            Err(stderr) => panic!("server failed to start: {stderr}"),
        }
    }
    panic!("could not bind a free port on 127.0.0.2");
}

#[test]
fn loopback_serves_web_view_and_http_api_without_a_token() {
    let test = TestHome::new();
    let home = test.home().root();
    let mut command = buhin(home);
    command.args(["serve", "--bind", "127.0.0.1:0"]);
    let mut server = RunningServer::start(&mut command).unwrap();
    assert_eq!(server.token, None);
    let host = server
        .address
        .strip_prefix("http://")
        .expect("loopback http URL");
    assert!(host.starts_with("127.0.0.1:"), "{host}");

    for (path, expected) in [
        ("/", "Dashboard"),
        ("/stock", "Stock movements"),
        ("/suppliers", "Suppliers"),
    ] {
        let (status, body) = http_exchange(host, "GET", path, host, &[], "");
        assert_eq!(status, "HTTP/1.1 200 OK", "{path}");
        assert!(body.contains(expected), "{path}: {body}");
    }

    let (status, ops_body) = http_exchange(host, "GET", "/api/v1/ops", host, &[], "");
    assert_eq!(status, "HTTP/1.1 200 OK");
    let ops: Value = serde_json::from_str(&ops_body).unwrap();
    assert!(ops["total"].as_u64().unwrap() > 0);

    let create_body = json!({"name": "Desk lamp"}).to_string();
    let (status, created) = http_exchange(
        host,
        "POST",
        "/api/v1/ops/project_create",
        host,
        &[],
        &create_body,
    );
    assert_eq!(status, "HTTP/1.1 200 OK");
    let created: Value = serde_json::from_str(&created).unwrap();
    assert_eq!(created["project"]["slug"], "desk-lamp");

    server.stop();
    assert_clean(test.home());
}

#[test]
fn non_loopback_requires_public_origin_and_generates_a_token() {
    let test = TestHome::new();
    let home = test.home().root();

    let missing = run(home, &["serve", "--bind", "127.0.0.2:0"]).error(2, "invalid_input");
    assert_eq!(missing["details"]["field"], "public_origin");

    let (mut server, bind) = spawn_on_free_non_loopback_port(home, "https://buhin.example.com");
    assert_eq!(server.address, "https://buhin.example.com");
    let token = server.token.clone().expect("generated token");
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));

    let connect = bind.to_string();
    let (status, _) = http_exchange(&connect, "GET", "/api/v1/ops", "buhin.example.com", &[], "");
    assert_eq!(status, "HTTP/1.1 401 Unauthorized");

    let auth = format!("Bearer {token}");
    let (status, body) = http_exchange(
        &connect,
        "GET",
        "/api/v1/ops",
        "buhin.example.com",
        &[("Authorization", &auth)],
        "",
    );
    assert_eq!(status, "HTTP/1.1 200 OK");
    let ops: Value = serde_json::from_str(&body).unwrap();
    assert!(ops["total"].as_u64().unwrap() > 0);

    server.stop();
    assert_clean(test.home());
}

#[test]
fn explicit_token_and_env_token_are_not_printed_and_are_enforced() {
    let test = TestHome::new();
    let home = test.home().root();

    let short = run(
        home,
        &["serve", "--bind", "127.0.0.1:0", "--token", "short"],
    )
    .error(2, "invalid_input");
    assert_eq!(short["details"]["field"], "token");

    // BUHIN_TOKEN protects loopback and is not printed.
    let mut env_cmd = buhin(home);
    env_cmd
        .env("BUHIN_TOKEN", TOKEN_A)
        .args(["serve", "--bind", "127.0.0.1:0"]);
    let mut env_server = RunningServer::start(&mut env_cmd).unwrap();
    assert_eq!(env_server.token, None);
    let host = env_server.address.strip_prefix("http://").unwrap();
    let (status, _) = http_exchange(host, "GET", "/api/v1/ops", host, &[], "");
    assert_eq!(status, "HTTP/1.1 401 Unauthorized");
    let auth_a = format!("Bearer {TOKEN_A}");
    let (status, _) = http_exchange(
        host,
        "GET",
        "/api/v1/ops",
        host,
        &[("Authorization", &auth_a)],
        "",
    );
    assert_eq!(status, "HTTP/1.1 200 OK");
    env_server.stop();

    // --token overrides BUHIN_TOKEN and is not printed.
    let mut flag_cmd = buhin(home);
    flag_cmd.env("BUHIN_TOKEN", TOKEN_A).args([
        "serve",
        "--bind",
        "127.0.0.1:0",
        "--token",
        TOKEN_B,
    ]);
    let mut flag_server = RunningServer::start(&mut flag_cmd).unwrap();
    assert_eq!(flag_server.token, None);
    let host = flag_server.address.strip_prefix("http://").unwrap();
    let (status, _) = http_exchange(
        host,
        "GET",
        "/api/v1/ops",
        host,
        &[("Authorization", &auth_a)],
        "",
    );
    assert_eq!(status, "HTTP/1.1 401 Unauthorized");
    let auth_b = format!("Bearer {TOKEN_B}");
    let (status, _) = http_exchange(
        host,
        "GET",
        "/api/v1/ops",
        host,
        &[("Authorization", &auth_b)],
        "",
    );
    assert_eq!(status, "HTTP/1.1 200 OK");
    flag_server.stop();
    assert_clean(test.home());
}

#[cfg(unix)]
#[test]
fn sigint_stops_the_server_gracefully() {
    let test = TestHome::new();
    let home = test.home().root();
    let mut command = buhin(home);
    command.args(["serve", "--bind", "127.0.0.1:0"]);
    let mut server = RunningServer::start(&mut command).unwrap();
    let host = server.address.strip_prefix("http://").unwrap().to_owned();

    let (status, _) = http_exchange(&host, "GET", "/api/v1/ops", &host, &[], "");
    assert_eq!(status, "HTTP/1.1 200 OK");

    let pid = server.child.id().to_string();
    let sent = Command::new("kill").args(["-INT", &pid]).status().unwrap();
    assert!(sent.success());

    let exit = common::wait(&mut server.child, READY_DEADLINE);
    assert!(exit.success(), "expected clean exit on SIGINT, got {exit}");
    assert!(TcpStream::connect(&host).is_err());
    assert_clean(test.home());
}

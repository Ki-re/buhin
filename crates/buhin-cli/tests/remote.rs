//! What only a remote store has: which store is used, what is missing, and lost answers
//! (SPEC R45 to R50).
#![cfg(test)]
#![cfg(feature = "web")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use buhin_core::home;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use dodai::testkit::process::{Conversation, Outcome, finish};
use serde_json::{Value, json};

use common::server::{RunningServer, TOKEN};
use common::{add_part, batch_line, local, on_hand};

/// A server with a token, and a directory where its client has no store.
struct Setup {
    store: TestHome,
    server: RunningServer,
    files: TestHome,
}

impl Setup {
    fn new() -> Self {
        let store = TestHome::new();
        let mut command = local(store.home().root());
        command.env("BUHIN_TOKEN", TOKEN);
        command.args(["serve", "--bind", "127.0.0.1:0"]);
        Self {
            server: RunningServer::start(&mut command).unwrap(),
            store,
            files: TestHome::new(),
        }
    }

    /// The directory of a local store that does not exist.
    fn none(&self) -> PathBuf {
        self.files.home().root().join("none")
    }

    fn client(&self, arguments: &[&str]) -> Command {
        let mut command = client(&self.none(), &self.server.address);
        command.args(arguments);
        command
    }

    #[track_caller]
    fn run(&self, arguments: &[&str]) -> Outcome {
        finish(&mut self.client(arguments))
    }

    #[track_caller]
    fn close(mut self) {
        assert!(!self.none().exists());
        self.server.stop();
        assert_store_consistent(self.store.home());
    }
}

/// The binary with this address and the right token.
fn client(home: &Path, url: &str) -> Command {
    let mut command = local(home);
    command.env("BUHIN_URL", url).env("BUHIN_TOKEN", TOKEN);
    command
}

fn stock_add<'a>(part: &'a str, key: &'a str) -> [&'a str; 6] {
    [
        "stock_add",
        part,
        "quantity=1",
        "reason=purchase",
        "--idempotency-key",
        key,
    ]
}

#[test]
fn a_call_uses_the_store_of_the_server_and_makes_no_local_one() {
    let setup = Setup::new();
    let out = setup.files.home().root().join("out.json");
    let create = [
        "part_create",
        "name=Relay",
        "category=other",
        "--idempotency-key",
        "a",
        "--out",
        out.to_str().unwrap(),
    ];
    let created = setup.run(&create);
    assert_eq!((created.exit, created.stdout.as_str()), (0, ""));
    let created: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(created["part"]["name"], "Relay");
    let info = setup.run(&["store_info"]).json();
    assert_eq!(info["counts"]["parts"], 1);
    assert_eq!(info["home"], setup.store.home().root().to_str().unwrap());

    // The place of the local store stays free.
    let none = setup.none();
    let refused = setup.run(&["store_info", "--out", none.to_str().unwrap()]);
    let error = refused.error(2, "invalid_input");
    assert_eq!(error["details"]["field"], "out");
    setup.close();
}

#[test]
fn a_local_store_is_neither_used_nor_written_into() {
    let setup = Setup::new();
    let other = TestHome::new();
    let home = other.home().root();
    add_part(home, "Local", 1);
    let before = fs::read(home::database(other.home())).unwrap();
    let remote = |arguments: &[&str]| finish(client(home, &setup.server.address).args(arguments));
    assert_eq!(remote(&["store_info"]).json()["counts"]["parts"], 0);
    for path in [
        home.join("x.json"),
        home::tmp(other.home()).join("upload-x"),
    ] {
        let error = remote(&["store_info", "--out", path.to_str().unwrap()]);
        let error = error.error(2, "invalid_input");
        assert_eq!(error["details"]["field"], "out");
        assert!(!path.exists());
    }
    assert_eq!(fs::read(home::database(other.home())).unwrap(), before);

    // The flag wins over the address, and an empty address is none.
    let parts = |command: &mut Command| finish(command).json()["counts"]["parts"].take();
    let flag = ["--home", home.to_str().unwrap(), "store_info"];
    assert_eq!(parts(&mut setup.client(&flag)), 1);
    assert_eq!(parts(client(home, "").arg("store_info")), 1);
    setup.close();
}

#[test]
fn a_remote_store_that_cannot_be_used_is_an_error_and_no_fallback() {
    let setup = Setup::new();
    let address = setup.server.address.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let nobody = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let wrong = "fedcba9876543210fedcba9876543210";
    for (url, token, exit, code, text) in [
        (&*nobody, TOKEN, 5, "unavailable", "BUHIN_URL"),
        (&address, wrong, 1, "unauthorized", "BUHIN_TOKEN"),
        (&address, "", 1, "unauthorized", "BUHIN_TOKEN"),
        (&address, "short-secret", 2, "invalid_input", "BUHIN_TOKEN"),
        ("http://192.0.2.1:7341", TOKEN, 2, "invalid_input", "https"),
        ("nonsense", TOKEN, 2, "invalid_input", "BUHIN_URL"),
        (
            "https://user:short-secret@buhin.example.com",
            TOKEN,
            2,
            "invalid_input",
            "BUHIN_URL",
        ),
    ] {
        let mut command = client(&setup.none(), url);
        command.env("BUHIN_TOKEN", token).arg("store_info");
        let outcome = finish(&mut command);
        outcome.error(exit, code);
        assert!(outcome.stderr.contains(text), "{outcome:?}");
        for secret in [TOKEN, wrong, "short-secret"] {
            assert!(!outcome.stderr.contains(secret), "{outcome:?}");
        }

        // The same is the answer to every line, and the next line is tried again.
        command = client(&setup.none(), url);
        command.env("BUHIN_TOKEN", token).arg("batch");
        let mut batch = Conversation::start(&mut command);
        for _ in 0..2 {
            let answer = batch.ask(&json!({"op": "store_info"}));
            assert_eq!(answer["error"]["code"], code, "{answer}");
        }
        assert!(batch.close().success());
    }
    setup.close();
}

#[test]
fn what_a_remote_store_does_not_offer_is_refused_without_asking() {
    let files = TestHome::new();
    let none = files.home().root().join("none");
    // There is nobody at this address, so an answer proves that nobody was asked.
    let url = "https://buhin.invalid";
    for arguments in [&["registry_list"][..], &["registry_pull", "digest=x"]] {
        let error = finish(client(&none, url).args(arguments)).error(2, "unknown_op");
        let hint = error["hint"].as_str().unwrap();
        assert!(hint.contains("Registries"), "{error}");
    }
    for command in [&["ops"][..], &["guide"], &["schema", "registry_list"]] {
        assert_eq!(finish(client(&none, url).args(command)).exit, 0);
    }

    let mut mcp = Conversation::start(client(&none, url).arg("mcp"));
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let params = json!({"name": "registry_list", "_meta": meta});
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
    let result = mcp.ask(&call)["result"].take();
    assert_eq!(result["isError"], true, "{result}");
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("unknown_op")
    );
    assert!(mcp.close().success());
    assert!(!none.exists());
}

#[test]
fn a_loopback_server_is_reached_without_the_proxy() {
    let setup = Setup::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let nobody = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let mut command = setup.client(&["store_info"]);
    for name in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
        command.env(name, &nobody);
    }
    command.env_remove("NO_PROXY").env_remove("no_proxy");
    finish(&mut command).json();
    setup.close();
}

#[test]
fn an_actor_is_sent_as_it_is() {
    let setup = Setup::new();
    let part = add_part(setup.store.home().root(), "Relay", 0);
    let part = format!("part_id={part}");
    for (actor, expected) in [("Zoë Ω", json!("Zoë Ω")), ("", Value::Null)] {
        let add = stock_add(&part, if actor.is_empty() { "a" } else { "b" });
        let result = setup.run(&[&["--actor", actor], &add[..]].concat()).json();
        assert_eq!(result["movement"]["actor"], expected);
    }
    let add = stock_add(&part, "c");
    let error = setup.run(&[&["--actor", "a\nb"], &add[..]].concat());
    let error = error.error(2, "invalid_input");
    assert_eq!(error["details"]["field"], "actor");
    setup.close();
}

/// Passes one connection on to `server`, and closes it when the whole answer has arrived there.
fn lose_one_answer(server: &str) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = server.strip_prefix("http://").unwrap().to_owned();
    let url = format!("http://127.0.0.1:{port}");
    let relay = thread::spawn(move || {
        let (client, _) = listener.accept().unwrap();
        let mut upstream = TcpStream::connect(&server).unwrap();
        let mut from_client = BufReader::new(client.try_clone().unwrap());
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert!(from_client.read_line(&mut head).unwrap() > 0);
        }
        (&client)
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .unwrap();
        let length = head.to_ascii_lowercase();
        let (_, length) = length.split_once("content-length: ").unwrap();
        let length = length.split_once('\r').unwrap().0.parse().unwrap();
        let mut body = vec![0; length];
        from_client.read_exact(&mut body).unwrap();
        // The server knows itself by its own address only, and ends after one answer.
        let head = head.replace(
            &format!("127.0.0.1:{port}\r\n"),
            &format!("{server}\r\nConnection: close\r\n"),
        );
        upstream.write_all(head.as_bytes()).unwrap();
        upstream.write_all(&body).unwrap();
        let mut answer = Vec::new();
        upstream.read_to_end(&mut answer).unwrap();
        String::from_utf8_lossy(&answer).into_owned()
    });
    (url, relay)
}

#[test]
fn a_lost_answer_is_repeated_with_its_key_without_a_second_effect() {
    let setup = Setup::new();
    let home = setup.store.home().root();
    let part = add_part(home, "Relay", 0);
    let part_id = format!("part_id={part}");
    let add = stock_add(&part_id, "k");
    let (url, relay) = lose_one_answer(&setup.server.address);
    let error = finish(client(&setup.none(), &url).args(add)).error(5, "unavailable");
    let hint = error["hint"].as_str().unwrap();
    assert!(hint.contains("may have taken effect") && hint.contains("same idempotency_key"));
    let lost = relay.join().unwrap();
    assert!(lost.contains("HTTP/1.1 200 OK"), "{lost}");
    assert_eq!(on_hand(home, &part), 1);

    assert_eq!(setup.run(&add).json()["replayed"], true);
    assert_eq!(on_hand(home, &part), 1);
    setup.close();
}

#[test]
fn a_lost_answer_to_a_call_with_a_file_is_repeated_without_a_second_effect() {
    let setup = Setup::new();
    let home = setup.store.home().root();
    let part = format!("part_id={}", add_part(home, "Relay", 0));
    let dir = setup.files.home().root();
    let file = dir.join("a.step");
    fs::write(&file, "content").unwrap();
    let path = format!("path={}", file.display());
    let add = ["attachment_add", &part, &path, "--idempotency-key", "k"];
    let (url, relay) = lose_one_answer(&setup.server.address);
    let error = finish(client(&setup.none(), &url).args(add)).error(5, "unavailable");
    assert!(error["hint"].as_str().unwrap().contains("may have taken"));
    assert!(relay.join().unwrap().contains("HTTP/1.1 200 OK"));
    // Without the file, as nothing promises that it is still there.
    fs::remove_file(&file).unwrap();
    let added = setup.run(&add).json();
    assert_eq!(added["replayed"], true);
    assert_eq!(
        setup.run(&["store_info"]).json()["counts"]["attachments"],
        1
    );

    // An export whose answer is lost leaves no file, so the same call can be made again.
    let id = added["attachment"]["id"].as_str().unwrap();
    let id = format!("attachment_id={id}");
    let dest = format!("dest={}", dir.display());
    let export = ["attachment_export", &id, &dest];
    let (url, relay) = lose_one_answer(&setup.server.address);
    let error = finish(client(&setup.none(), &url).args(export)).error(5, "unavailable");
    assert!(!error["hint"].as_str().unwrap().contains("may have taken"));
    assert!(relay.join().unwrap().contains("HTTP/1.1 200 OK"));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
    assert_eq!(setup.run(&export).json()["path"], file.to_str().unwrap());
    assert_eq!(fs::read(&file).unwrap(), b"content");
    setup.run(&export).error(4, "conflict");
    setup.close();
}

#[test]
fn two_clients_do_not_both_take_the_last_piece() {
    let setup = Setup::new();
    let home = setup.store.home().root();
    for round in 0..5 {
        let part = add_part(home, &"x".repeat(round + 1), 1);
        let mut clients = [0, 1].map(|_| Conversation::start(&mut setup.client(&["batch"])));
        // Both are connected before they race.
        for client in &mut clients {
            assert_eq!(client.ask(&json!({"op": "store_info"}))["ok"], true);
        }
        for (index, client) in clients.iter_mut().enumerate() {
            let input = json!({"part_id": part, "quantity": 1, "reason": "lost"});
            client.send(&batch_line(
                "stock_remove",
                input,
                &format!("{round}/{index}"),
            ));
        }
        let answers = clients.each_ref().map(Conversation::receive);
        let lost: Vec<_> = answers
            .iter()
            .filter(|answer| answer["ok"] == false)
            .collect();
        assert_eq!(lost.len(), 1, "{answers:?}");
        assert_eq!(lost[0]["error"]["code"], "insufficient_stock");
        assert_eq!(on_hand(home, &part), 0);
        for client in clients {
            assert!(client.close().success());
        }
    }
    setup.close();
}

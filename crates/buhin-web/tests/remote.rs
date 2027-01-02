//! The client of a remote store and the server in one process: operations with a file (SPEC R49).
#![cfg(test)]

use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use buhin_core::op::CallMeta;
use buhin_core::remote::Remote;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use buhin_core::{Buhin, Error, ErrorCode, Result, home};
use buhin_web::{App, Config, router};
use serde_json::{Value, json};
use tokio::sync::oneshot;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// A server, a client with a local store, and a directory for the files of the client.
struct Setup {
    store: TestHome,
    local: TestHome,
    files: TestHome,
    remote: Remote,
    url: String,
    running: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

impl Setup {
    fn new() -> Self {
        let (store, local, files) = (TestHome::new(), TestHome::new(), TestHome::new());
        store.open();
        local.open();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let bind = listener.local_addr().unwrap();
        let config = Config {
            home: store.home().clone(),
            bind,
            public_origin: None,
            token: Some(TOKEN.to_owned()),
        };
        let router = router(App::new(&config, bind).unwrap());
        let (stop, stopped) = oneshot::channel();
        let thread = std::thread::spawn(move || {
            runtime.block_on(async {
                tokio::spawn(axum::serve(listener, router).into_future());
                let _ = stopped.await;
            });
        });
        let url = format!("http://{bind}");
        let home = Some(local.home().root().to_owned());
        Self {
            remote: Remote::new(&url, Some(TOKEN), home).unwrap(),
            store,
            local,
            files,
            url,
            running: Some((stop, thread)),
        }
    }

    fn call(&self, op: &str, input: &Value, key: Option<&str>) -> Result<Value> {
        let operation = buhin_core::ops::registry().get(op).unwrap();
        self.remote.call(operation, input, &meta(key))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.files.home().root().join(name)
    }

    fn file(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, content).unwrap();
        path
    }

    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(self.files.home().root()).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn uploads(&self) -> usize {
        let entries = fs::read_dir(home::tmp(self.store.home())).unwrap();
        entries.count()
    }

    fn part(&self) -> String {
        let input = json!({"name": "Relay", "category": "other"});
        let output = self.call("part_create", &input, Some("part")).unwrap();
        output["part"]["id"].as_str().unwrap().to_owned()
    }

    fn attach(&self, part: &str, path: &Path, key: Option<&str>) -> Result<Value> {
        let input = json!({"part_id": part, "path": text(path)});
        self.call("attachment_add", &input, key)
    }

    /// Checks an error, which names no path of either machine and no secret.
    #[track_caller]
    fn refused(&self, result: Result<Value>, code: ErrorCode) -> Error {
        let error = result.unwrap_err();
        assert_eq!(error.code(), code, "{error:?}");
        let shown = json!(error).to_string();
        for home in [&self.store, &self.local, &self.files] {
            let name = home.home().root().file_name().unwrap().to_str().unwrap();
            assert!(!shown.contains(name), "{shown}");
        }
        assert!(
            !shown.contains(TOKEN) && !shown.contains("upload-"),
            "{shown}"
        );
        error
    }

    #[track_caller]
    fn close(mut self) {
        wait_until("no upload is left", || self.uploads() == 0);
        let (stop, thread) = self.running.take().unwrap();
        drop(stop);
        thread.join().unwrap();
        assert_store_consistent(self.store.home());
        assert_store_consistent(self.local.home());
    }
}

fn meta(key: Option<&str>) -> CallMeta {
    CallMeta {
        actor: String::new(),
        idempotency_key: key.map(str::to_owned),
    }
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[track_caller]
fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Takes out what differs between two stores with the same content.
fn without_ids(value: &mut Value) {
    match value {
        Value::Object(members) => {
            members.retain(|name, _| {
                !name.ends_with("id") && !name.ends_with("_at") && name != "digest"
            });
            members.values_mut().for_each(without_ids);
        }
        Value::Array(items) => items.iter_mut().for_each(without_ids),
        _ => {}
    }
}

/// Every operation with a file, one after the other. Returns their outputs.
fn round_trip(dir: &Path, call: impl Fn(&str, Value, &str) -> Value) -> Vec<Value> {
    let part = call(
        "part_create",
        json!({"name": "Relay", "category": "other"}),
        "a",
    );
    let model = dir.join("model.step");
    // More than is in memory at once, and no multiple of that.
    let content: Vec<u8> = (0..1_000_001_u32).map(|n| (n % 251) as u8).collect();
    fs::write(&model, &content).unwrap();
    let input = json!({"part_id": part["part"]["id"], "path": text(&model)});
    let added = call("attachment_add", input, "b");
    fs::remove_file(&model).unwrap();

    let id = &added["attachment"]["id"];
    let to_directory = json!({"attachment_id": id, "dest": text(dir)});
    let in_directory = call("attachment_export", to_directory, "c");
    assert_eq!(fs::read(&model).unwrap(), content);
    let to_file = json!({"attachment_id": id, "dest": text(&dir.join("b.step"))});
    let as_file = call("attachment_export", to_file, "d");
    assert_eq!(fs::read(dir.join("b.step")).unwrap(), content);

    let package = dir.join("all.buhin");
    let input = json!({"all": true, "dest": text(&package)});
    let mut exported = call("package_export", input, "e");
    assert_eq!(exported["size"], fs::metadata(&package).unwrap().len());
    // The times in the package make it longer or shorter.
    exported["size"].take();
    let input = json!({"path": text(&package)});
    let inspected = call("package_inspect", input.clone(), "f");
    let imported = call("package_import", input, "g");
    assert_eq!(imported["skipped"][0]["name"], "Relay");
    vec![added, in_directory, as_file, exported, inspected, imported]
}

#[test]
fn the_outputs_are_those_of_a_local_store() {
    let setup = Setup::new();
    let dir = setup.files.home().root();
    let remote = round_trip(dir, |op, input, key| {
        setup.call(op, &input, Some(key)).unwrap()
    });
    for name in setup.names() {
        fs::remove_file(setup.path(&name)).unwrap();
    }
    let other = TestHome::new();
    let store: Buhin = other.open();
    let local = round_trip(dir, |op, input, key| {
        store.call(op, input, &meta(Some(key))).unwrap()
    });
    let (mut remote, mut local) = (Value::from(remote), Value::from(local));
    without_ids(&mut remote);
    without_ids(&mut local);
    assert_eq!(remote, local);
    setup.close();
}

#[test]
fn a_destination_follows_the_rules_of_this_machine() {
    let setup = Setup::new();
    let source = setup.file("a.step", "content");
    let added = setup.attach(&setup.part(), &source, None).unwrap();
    let export = |dest: &str, overwrite: bool| {
        let id = &added["attachment"]["id"];
        let input = json!({"attachment_id": id, "dest": dest, "overwrite": overwrite});
        setup.call("attachment_export", &input, None)
    };
    let existing = setup.file("existing", "mine");
    for dest in [text(&existing), text(setup.files.home().root())] {
        let error = setup.refused(export(dest, false), ErrorCode::CONFLICT);
        assert_eq!(error.details()["reason"], "file_exists");
    }
    assert_eq!(fs::read(&existing).unwrap(), b"mine");

    for (dest, code) in [
        ("a.step", ErrorCode::INVALID_INPUT),
        (
            text(&setup.local.home().root().join("x")),
            ErrorCode::INVALID_INPUT,
        ),
        (
            text(&home::database(setup.local.home())),
            ErrorCode::INVALID_INPUT,
        ),
        (text(&setup.path("none").join("x")), ErrorCode::IO),
    ] {
        let error = setup.refused(export(dest, true), code);
        let field = &error.details().get("field");
        assert!(field.is_none_or(|field| field == "dest"), "{error:?}");
    }
    assert_eq!(setup.names(), ["a.step", "existing"]);

    // A repeated export is a new one. It replaces only what it may.
    for _ in 0..2 {
        let output = export(text(&existing), true).unwrap();
        assert_eq!(output["path"], text(&existing));
        assert_eq!(fs::read(&existing).unwrap(), b"content");
    }
    setup.close();
}

#[test]
fn a_source_follows_the_rules_of_this_machine() {
    let setup = Setup::new();
    let part = setup.part();
    let large = setup.path("large");
    File::create(&large)
        .unwrap()
        .set_len(256 * 1024 * 1024 + 1)
        .unwrap();
    for (path, code) in [
        (Path::new("a.step"), ErrorCode::INVALID_INPUT),
        (
            &home::database(setup.local.home()),
            ErrorCode::INVALID_INPUT,
        ),
        (&large, ErrorCode::INVALID_INPUT),
        (&setup.path("none"), ErrorCode::IO),
        (setup.files.home().root(), ErrorCode::IO),
    ] {
        for key in [None, Some("k")] {
            let error = setup.refused(setup.attach(&part, path, key), code);
            let field = &error.details().get("field");
            assert!(field.is_none_or(|field| field == "path"), "{error:?}");
        }
    }
    // That of the server is a file like any other, but this machine has to be able to read it. A
    // call with bad input says what is wrong, with its file or without.
    let good = setup.file("a", "x");
    let bad = json!({"part_id": part, "path": text(&good), "x": 1});
    setup.refused(
        setup.call("attachment_add", &bad, None),
        ErrorCode::INVALID_INPUT,
    );
    let bad = json!({"part_id": part});
    let error = setup.refused(
        setup.call("attachment_add", &bad, None),
        ErrorCode::INVALID_INPUT,
    );
    assert_eq!(error.details()["field"], "path");
    setup.close();
}

#[test]
fn a_repeated_call_needs_its_key_and_path_but_not_its_file() {
    let setup = Setup::new();
    let part = setup.part();
    let path = setup.file("a.step", "one");
    let first = setup.attach(&part, &path, Some("k")).unwrap();
    assert_eq!(first["attachment"]["filename"], "a.step");
    let repeated = |path: &Path| setup.attach(&part, path, Some("k"));
    let mut same = first.clone();
    same["replayed"] = true.into();
    fs::write(&path, "two").unwrap();
    assert_eq!(repeated(&path).unwrap(), same);
    fs::remove_file(&path).unwrap();
    assert_eq!(repeated(&path).unwrap(), same);

    fs::create_dir(setup.path("other")).unwrap();
    let other = setup.file("other/a.step", "one");
    setup.refused(repeated(&other), ErrorCode::IDEMPOTENCY_CONFLICT);
    setup.refused(repeated(&setup.path("b")), ErrorCode::IDEMPOTENCY_CONFLICT);
    // The file of a call that was never made is missing.
    let missing = setup.attach(&part, &path, Some("new"));
    setup.refused(missing, ErrorCode::IO);
    setup.close();
}

#[test]
fn a_call_that_is_refused_early_is_read_to_its_end() {
    let setup = Setup::new();
    let address = setup.url.strip_prefix("http://").unwrap();
    let line = b"{\"protocol\":2,\"file\":true}\n";
    let body = [&line[..], &vec![b'x'; 50_000_000]].concat();
    let mut connection = TcpStream::connect(address).unwrap();
    write!(
        connection,
        "POST /api/v1/call HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Type: application/vnd.buhin.call\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    // In pieces, as the client does, which sees at the next one that the connection is closed.
    for piece in body.chunks(64 * 1024) {
        connection.write_all(piece).unwrap();
    }
    let mut answer = String::new();
    connection.read_to_string(&mut answer).unwrap();
    assert!(
        answer.starts_with("HTTP/1.1 400") && answer.contains("protocol 1 only"),
        "{answer}"
    );
    setup.close();
}

#[test]
fn a_request_that_is_cut_leaves_nothing() {
    let setup = Setup::new();
    let part = setup.part();
    let address = setup.url.strip_prefix("http://").unwrap();
    let call = json!({
        "protocol": 1, "op": "attachment_add", "file": true,
        "input": {"part_id": part, "path": "/a.step"},
    });
    let send = |token: &str| {
        let mut connection = TcpStream::connect(address).unwrap();
        write!(
            connection,
            "POST /api/v1/call HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/vnd.buhin.call\r\nContent-Length: 1000000\r\n\r\n\
             {call}\nstart"
        )
        .unwrap();
        connection
    };
    let connection = send(TOKEN);
    wait_until("the upload starts", || setup.uploads() == 1);
    drop(connection);
    wait_until("the file is removed", || setup.uploads() == 0);

    // Without the token nothing is written.
    let mut answer = [0; 12];
    send("wrong").read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"HTTP/1.1 401");
    assert_eq!(setup.uploads(), 0);
    let found = setup
        .call("part_get", &json!({"part_id": part}), None)
        .unwrap();
    assert!(found["part"].get("attachments").is_none(), "{found}");
    setup.close();
}

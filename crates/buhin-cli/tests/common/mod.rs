//! Runs the real binary. Each test file uses only some of the helpers.
#![allow(dead_code, reason = "compiled once per test file")]

#[cfg(feature = "web")]
pub mod server;

use std::path::Path;
use std::process::{Command, Stdio};

use buhin_core::home::Home;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use dodai::testkit::process::{Outcome, finish, finish_with_stdin};
use serde_json::{Value, json};

/// Whether the store of the commands is behind a `buhin serve`: `remote_suites.rs` runs the tests
/// of other files so.
pub fn is_remote() -> bool {
    env!("CARGO_CRATE_NAME") == "remote_suites"
}

/// The binary on the store in `home`, with no actor in its environment.
pub fn buhin(home: &Path) -> Command {
    #[cfg(feature = "web")]
    if is_remote() {
        return server::connect(home);
    }
    local(home)
}

/// Allows that the next command creates the store in `home`. A remote one exists by then.
pub fn expect_store(home: &Path) {
    #[cfg(feature = "web")]
    if is_remote() {
        server::serve(home);
    }
    let _ = home;
}

/// The binary on the local store in `home`.
pub fn local(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_buhin"));
    command
        .env("BUHIN_HOME", home)
        .env_remove("BUHIN_ACTOR")
        .env_remove("BUHIN_TOKEN")
        .env_remove("BUHIN_URL")
        .stdin(Stdio::null());
    command
}

/// Runs the binary with these arguments.
#[track_caller]
pub fn run(home: &Path, arguments: &[&str]) -> Outcome {
    finish(buhin(home).args(arguments))
}

/// Runs the binary with these arguments and this text on stdin.
#[track_caller]
pub fn run_with_stdin(home: &Path, arguments: &[&str], stdin: &[u8]) -> Outcome {
    finish_with_stdin(buhin(home).args(arguments), stdin)
}

/// Creates a part with stock and returns its id. The name is also the idempotency key.
pub fn add_part(home: &Path, name: &str, stock: i64) -> String {
    let arguments = [
        "part_create",
        &format!("name={name}"),
        "category=other",
        &format!("initial_stock={stock}"),
        "--idempotency-key",
        name,
    ];
    let part = run(home, &arguments).json()["part"].take();
    part["id"].as_str().unwrap().to_owned()
}

/// The stock on hand.
pub fn on_hand(home: &Path, part: &str) -> i64 {
    let output = run(home, &["part_get", &format!("part_id={part}")]).json();
    output["part"]["on_hand"].as_i64().unwrap()
}

/// How many parts the store has.
pub fn part_count(home: &Path) -> i64 {
    let output = run(home, &["store_info"]).json();
    output["counts"]["parts"].as_i64().unwrap()
}

/// Asserts that `store_check` finds nothing, through the binary and through the library.
#[track_caller]
pub fn assert_clean(home: &Home) {
    let report = run(home.root(), &["store_check", "verify_hashes=true"]).json();
    assert_eq!(report["ok"], true, "{report}");
    assert_store_consistent(home);
    #[cfg(feature = "web")]
    if is_remote() {
        server::assert_no_local_store();
    }
}

/// The batch line of a call.
pub fn batch_line(op: &str, input: Value, key: &str) -> Value {
    json!({"op": op, "input": input, "idempotency_key": key})
}

/// Uses every operation with a file through `call`, with paths of this machine.
#[track_caller]
pub fn exchange_files(mut call: impl FnMut(&str, Value) -> Value) {
    let files = TestHome::new();
    let path = |name: &str| files.home().root().join(name);
    let text = |name: &str| path(name).to_str().unwrap().to_owned();
    std::fs::write(path("a.step"), "line\nΩ").unwrap();
    let create = json!({"name": "Relay", "category": "other", "idempotency_key": "r"});
    let part = call("part_create", create)["part"]["id"].take();
    let add = json!({"part_id": part, "path": text("a.step"), "idempotency_key": "a"});
    let added = call("attachment_add", add.clone());
    std::fs::remove_file(path("a.step")).unwrap();
    assert_eq!(call("attachment_add", add)["replayed"], true);

    let id = &added["attachment"]["id"];
    let export = json!({"attachment_id": id, "dest": files.home().root()});
    assert_eq!(call("attachment_export", export)["path"], text("a.step"));
    let content = std::fs::read_to_string(path("a.step")).unwrap();
    assert_eq!(content, "line\nΩ");
    let export = json!({"all": true, "dest": text("all.buhin")});
    let package = call("package_export", export)["path"].take();
    assert_eq!(package, text("all.buhin"));
    let inspected = call("package_inspect", json!({"path": package}));
    assert_eq!(inspected["parts"][0]["action"], "skip");
    let import = json!({"path": package, "idempotency_key": "i"});
    assert_eq!(
        call("package_import", import)["skipped"][0]["name"],
        "Relay"
    );
}

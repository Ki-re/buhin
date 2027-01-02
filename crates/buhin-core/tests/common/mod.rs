//! Helpers shared by the integration tests. Each test file uses only some of them.
#![allow(dead_code, reason = "compiled once per test file")]

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use buhin_core::home;
use buhin_core::op::CallMeta;
use buhin_core::testkit::TestHome;
use buhin_core::{Buhin, Error, Result, call_with_stand_in, validate};
use rusqlite::Connection;
use serde_json::{Value, json};

/// A call with this idempotency key.
pub fn keyed(key: &str) -> CallMeta {
    CallMeta {
        actor: "tester".to_owned(),
        idempotency_key: Some(key.to_owned()),
    }
}

/// A call with this idempotency key whose path stands for the file `stand_in`.
pub fn call_standing_in(
    buhin: &Buhin,
    op: &str,
    input: Value,
    key: &str,
    stand_in: &Path,
) -> Result<Value> {
    call_with_stand_in(buhin, op, input, &keyed(key), Some(stand_in.to_owned()))
}

/// Paths that no call may judge when it has a stand-in: one of each system, a relative one and a
/// share.
pub const FOREIGN: [&str; 4] = [
    r"C:\none\a.step",
    "/none/a.step",
    "a.step",
    r"\\server\share\a.step",
];

/// Asserts that an error names the field of the path, but neither the path nor the stand-in.
#[track_caller]
pub fn names_only(error: &Error, field: &str, path: &str, stand_in: &Path) {
    let directory = stand_in.parent().unwrap().to_str().unwrap();
    // JSON doubles the separators of Windows.
    let text = json!(error).to_string().replace(r"\\", r"\");
    assert!(error.message().contains(&format!("`{field}`")), "{text}");
    for secret in [
        path,
        directory,
        stand_in.file_name().unwrap().to_str().unwrap(),
    ] {
        assert!(!text.contains(secret), "{text}");
    }
}

/// A call with a key of its own.
pub fn new_request() -> CallMeta {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    keyed(&format!("auto-{}", NEXT.fetch_add(1, Ordering::Relaxed)))
}

pub fn call(buhin: &Buhin, op: &str, input: Value) -> Result<Value> {
    buhin.call(op, input, &new_request())
}

/// The input of a call that has to fail with this code.
#[track_caller]
pub fn fails(buhin: &Buhin, op: &str, input: Value, code: &str) -> Error {
    let error = call(buhin, op, input.clone()).expect_err(&input.to_string());
    assert_eq!(error.code().as_str(), code, "{input}: {error}");
    error
}

/// The input of a call that has to fail with `invalid_input` for this field.
#[track_caller]
pub fn rejects(buhin: &Buhin, op: &str, input: Value, field: &str) {
    let error = fails(buhin, op, input.clone(), "invalid_input");
    assert_eq!(error.details()["field"], field, "{input}: {error}");
}

/// Creates a part with nothing but a name and stock, and returns its id.
pub fn add_part(buhin: &Buhin, name: &str, stock: i64) -> String {
    let input = json!({"name": name, "category": "other", "initial_stock": stock});
    let output = call(buhin, "part_create", input).unwrap();
    output["part"]["id"].as_str().unwrap().to_owned()
}

/// Creates a project whose name is its slug.
pub fn add_project(buhin: &Buhin, slug: &str) -> Value {
    call(buhin, "project_create", json!({"name": slug})).unwrap()["project"].take()
}

/// The stock on hand.
pub fn on_hand(buhin: &Buhin, part: &str) -> i64 {
    let output = call(buhin, "part_get", json!({"part_id": part})).unwrap();
    output["part"]["on_hand"].as_i64().unwrap()
}

/// The most deeply nested `extra` that is valid, and one a level deeper.
pub fn deepest_extra() -> (Value, Value) {
    let mut deepest = json!({"a": 1});
    loop {
        let deeper = json!({"a": deepest});
        if validate::extra("extra", deeper.as_object().unwrap()).is_err() {
            return (deepest, deeper);
        }
        deepest = deeper;
    }
}

/// A second path to a directory.
pub fn link_directory(link: &Path, directory: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(directory, link).unwrap();
    // Unlike a symbolic link, a junction needs no rights.
    #[cfg(windows)]
    {
        let mut command = std::process::Command::new("cmd");
        let made = command.args(["/C", "mklink", "/J"]).args([link, directory]);
        assert!(made.output().unwrap().status.success());
    }
}

/// A connection for what no operation does yet.
pub fn sqlite(home: &TestHome) -> Connection {
    let conn = Connection::open(home::database(home.home())).unwrap();
    conn.pragma_update(None, "foreign_keys", true).unwrap();
    conn
}

/// Changes rows behind the back of the store.
#[track_caller]
pub fn sql(home: &TestHome, statements: &str) {
    sqlite(home).execute_batch(statements).unwrap();
}

/// The first column of the first row.
#[track_caller]
pub fn number(home: &TestHome, query: &str) -> i64 {
    sqlite(home).query_row(query, [], |row| row.get(0)).unwrap()
}

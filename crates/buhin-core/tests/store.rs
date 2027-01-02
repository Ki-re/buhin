#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use std::fs;

use buhin_core::home;
#[cfg(unix)]
use buhin_core::home::{Home, PLACE};
use buhin_core::testkit::{TestHome, assert_store_consistent};
use buhin_core::{BlobStore, Buhin, Error};
use rusqlite::Connection;
use serde_json::{Value, json};

use common::{add_part, add_project, call, on_hand, sql};

/// The reason why the store cannot be opened.
fn refusal(home: &TestHome) -> Value {
    let error = buhin_core::open(home.home()).map(drop).unwrap_err();
    store_reason(&error)
}

fn store_reason(error: &Error) -> Value {
    assert_eq!(error.code().as_str(), "store", "{error}");
    assert!(error.hint().is_some());
    error.details()["reason"].clone()
}

#[test]
fn opening_creates_the_store_once() {
    let home = TestHome::new();
    // Also when the directory itself is missing.
    fs::remove_dir(home.home().root()).unwrap();
    let part = add_part(&home.open(), "a", 3);
    for path in [home::blobs(home.home()), home::tmp(home.home())] {
        assert!(path.is_dir());
    }
    assert_eq!(on_hand(&home.open(), &part), 3);
    assert_store_consistent(home.home());
}

#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
#[test]
fn a_new_home_is_private() {
    // The directory of the test is private already, so the home is made below it.
    let dir = TestHome::new();
    let parent = dir.home().root().join("missing");
    let home = Home::resolve(Some(parent.join("home")), PLACE).unwrap();
    buhin_core::open(&home).unwrap();
    assert_eq!((mode(&parent), mode(home.root())), (0o700, 0o700));
    assert_store_consistent(&home);
}

#[cfg(unix)]
#[test]
fn an_existing_home_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;

    let home = TestHome::new();
    let root = home.home().root();
    fs::set_permissions(root, fs::Permissions::from_mode(0o755)).unwrap();
    let default = root.join("default");
    fs::create_dir(&default).unwrap();
    home.open();
    assert_eq!(mode(root), 0o755);
    // Only the new database is private, whatever the home allows.
    assert_eq!(mode(&home::blobs(home.home())), mode(&default));
    assert_eq!(mode(&home::database(home.home())), 0o600);
    assert_store_consistent(home.home());
}

#[test]
fn a_database_of_another_program_is_refused_untouched() {
    let home = TestHome::new();
    let database = home::database(home.home());
    let conn = Connection::open(&database).unwrap();
    conn.execute_batch("CREATE TABLE notes (text); INSERT INTO notes VALUES ('mine')")
        .unwrap();
    drop(conn);
    let before = fs::read(&database).unwrap();
    assert_eq!(refusal(&home), "not_a_buhin_store");
    assert_eq!(fs::read(&database).unwrap(), before);
}

#[test]
fn a_file_that_is_no_database_is_refused_untouched() {
    let home = TestHome::new();
    let text = "not a database, but long enough to have the header of one. ".repeat(20);
    fs::write(home::database(home.home()), &text).unwrap();
    assert_eq!(refusal(&home), "not_a_buhin_store");
    assert_eq!(
        fs::read_to_string(home::database(home.home())).unwrap(),
        text
    );
}

#[test]
fn a_store_of_a_newer_version_is_refused() {
    let home = TestHome::new();
    home.open();
    sql(&home, "PRAGMA user_version = 2");
    assert_eq!(refusal(&home), "too_new");
    sql(&home, "PRAGMA user_version = 1");
    assert_store_consistent(home.home());
}

#[test]
fn an_upgrade_stops_the_handles_that_are_open() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 1);
    sql(&home, "PRAGMA user_version = 2");
    let remove = json!({"part_id": part, "quantity": 1, "reason": "lost"});
    for (op, input) in [
        ("part_get", json!({"part_id": part})),
        ("stock_remove", remove),
    ] {
        assert_eq!(
            store_reason(&call(&buhin, op, input).unwrap_err()),
            "upgraded"
        );
    }
    sql(&home, "PRAGMA user_version = 1");
    assert_eq!(on_hand(&buhin, &part), 1);
    assert_store_consistent(home.home());
}

#[test]
fn a_home_that_is_a_file_is_an_io_error() {
    let home = TestHome::new();
    fs::remove_dir(home.home().root()).unwrap();
    fs::write(home.home().root(), "").unwrap();
    let error = buhin_core::open(home.home()).map(drop).unwrap_err();
    assert_eq!(error.code().as_str(), "io");
    fs::remove_file(home.home().root()).unwrap();
}

#[test]
fn store_info_tells_paths_version_and_counts() {
    let home = TestHome::new();
    let buhin = home.open();
    add_part(&buhin, "a", 1);
    add_part(&buhin, "b", 0);
    add_project(&buhin, "lamp");
    let info = call(&buhin, "store_info", json!({})).unwrap();
    assert_eq!(
        info,
        json!({
            "home": home.home().root().display().to_string(),
            "database": home::database(home.home()).display().to_string(),
            "schema_version": 1,
            "counts": {
                "attachments": 0, "bom_lines": 0, "offers": 0, "parts": 2, "projects": 1,
                "stock_movements": 1, "suppliers": 0,
            },
        })
    );
    assert_store_consistent(home.home());
}

/// Adds an attachment row, with its content unless the file is to be missing.
fn attach(home: &TestHome, part: &str, content: &[u8]) -> String {
    let (hash, size) = BlobStore::new(home.home()).put(content, "path").unwrap();
    sql(
        home,
        &format!(
            "INSERT INTO attachments (id, part_id, kind, filename, media_type, size, sha256, created_at)
             VALUES ('0193f1c0-0000-7000-8000-000000000001', '{part}', 'other', 'a', 'text/plain',
                     {size}, '{hash}', '2026-12-24T10:00:00.000Z')"
        ),
    );
    hash
}

/// The violated checks.
fn violations(buhin: &Buhin, verify_hashes: bool) -> Vec<String> {
    let input = json!({"verify_hashes": verify_hashes});
    let report = call(buhin, "store_check", input).unwrap();
    let violations = report.get("violations").cloned().unwrap_or(json!([]));
    let violations = violations.as_array().unwrap();
    assert_eq!(report["ok"], violations.is_empty());
    violations
        .iter()
        .map(|violation| violation["check"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_healthy_store_has_no_violations() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 5);
    call(
        &buhin,
        "stock_remove",
        json!({"part_id": part, "quantity": 2, "reason": "lost"}),
    )
    .unwrap();
    attach(&home, &part, b"content");
    BlobStore::new(home.home())
        .put(b"orphan".as_slice(), "path")
        .unwrap();
    // A file manager leaves such files; it is no content.
    fs::write(home::blobs(home.home()).join(".DS_Store"), "x").unwrap();
    assert_eq!(
        call(&buhin, "store_check", json!({})).unwrap(),
        json!({"ok": true, "orphan_blobs": 1})
    );
    assert_store_consistent(home.home());
}

#[test]
fn damage_to_the_rows_is_reported() {
    for (damage, expected) in [
        ("UPDATE parts SET on_hand = 4", "stock"),
        (
            // The sum fits, but the last balance does not.
            "DROP TRIGGER stock_movements_no_update;
             UPDATE stock_movements SET balance_after = 4",
            "stock",
        ),
        ("UPDATE parts SET notes = 'n'", "search_index"),
        ("DELETE FROM parts_fts", "search_index"),
        (
            "INSERT INTO parts_fts (rowid, body) VALUES (99, 'x')",
            "search_index",
        ),
        ("UPDATE parts SET created_at = 'now'", "part_data"),
        (
            "PRAGMA foreign_keys = OFF;
             INSERT INTO part_params (part_id, key, text) VALUES ('gone', 'color', 'red')",
            "foreign_key",
        ),
        (
            "PRAGMA ignore_check_constraints = ON;
             UPDATE parts SET revision = 1, mpn_key = ''",
            "database",
        ),
    ] {
        let home = TestHome::new();
        let buhin = home.open();
        add_part(&buhin, "a", 5);
        sql(&home, damage);
        assert_eq!(violations(&buhin, false), [expected], "{damage}");
    }
}

#[test]
fn every_balance_is_compared_with_the_sum_so_far() {
    let home = TestHome::new();
    let buhin = home.open();
    // The numbers of the movements are not those of one part.
    add_part(&buhin, "a", 7);
    let part = add_part(&buhin, "b", 0);
    let add = |quantity: i64| {
        let input = json!({"part_id": part, "quantity": quantity, "reason": "adjust"});
        let added = call(&buhin, "stock_add", input).unwrap();
        added["movement"]["seq"].as_i64().unwrap()
    };
    let (first, second) = (add(2), add(3));
    let messages = || -> Vec<String> {
        let report = call(&buhin, "store_check", json!({})).unwrap();
        let violations = report["violations"].as_array().cloned().unwrap_or_default();
        assert_eq!(report["ok"], violations.is_empty());
        let messages = violations.iter().map(|violation| {
            assert_eq!(violation["check"], "stock");
            violation["message"].as_str().unwrap().to_owned()
        });
        messages.collect()
    };
    let set_balance = |seq: i64, balance: i64| {
        sql(
            &home,
            &format!("UPDATE stock_movements SET balance_after = {balance} WHERE seq = {seq}"),
        );
    };
    sql(&home, "DROP TRIGGER stock_movements_no_update");

    // The sum and the last balance still fit the stock.
    set_balance(first, 1);
    let names_the_first = |messages: &[String]| {
        let [message] = messages else {
            panic!("{messages:?}");
        };
        assert!(message.contains(&part), "{message}");
        assert!(message.contains(&format!("movement {first} ")), "{message}");
    };
    names_the_first(&messages());

    // One violation per part, for its earliest movement, also when the stock is wrong too.
    set_balance(second, 6);
    names_the_first(&messages());
    sql(
        &home,
        &format!("UPDATE parts SET on_hand = 9 WHERE id = '{part}'"),
    );
    let both = messages();
    names_the_first(&both);
    assert!(both[0].contains("has 9 on hand"), "{both:?}");
    assert!(both[0].contains("add up to 5"), "{both:?}");

    sql(
        &home,
        &format!("UPDATE parts SET on_hand = 5 WHERE id = '{part}'"),
    );
    set_balance(first, 2);
    set_balance(second, 5);
    assert_store_consistent(home.home());
}

#[test]
fn damage_to_the_content_is_reported() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    let hash = attach(&home, &part, b"content");
    let blob = home::blob(home.home(), &hash).unwrap();
    assert_eq!(violations(&buhin, true), [""; 0]);

    fs::write(&blob, "tnetnoc").unwrap();
    assert_eq!(violations(&buhin, false), [""; 0]);
    assert_eq!(violations(&buhin, true), ["blob"]);
    fs::write(&blob, "short").unwrap();
    assert_eq!(violations(&buhin, false), ["blob"]);
    fs::remove_file(&blob).unwrap();
    assert_eq!(violations(&buhin, false), ["blob"]);

    fs::write(&blob, "content").unwrap();
    sql(
        &home,
        &format!("UPDATE attachments SET sha256 = '{}'", "Z".repeat(64)),
    );
    assert_eq!(violations(&buhin, false), ["blob"]);
    sql(&home, &format!("UPDATE attachments SET sha256 = '{hash}'"));

    // Content that cannot be read: a directory with the expected size.
    fs::remove_file(&blob).unwrap();
    fs::create_dir(&blob).unwrap();
    let size = fs::metadata(&blob).unwrap().len();
    sql(
        &home,
        &format!("UPDATE attachments SET size = {size}; UPDATE parts SET on_hand = 1"),
    );
    assert_eq!(violations(&buhin, true), ["stock", "blob"]);
    sql(
        &home,
        "UPDATE attachments SET size = 7; UPDATE parts SET on_hand = 0",
    );

    fs::remove_dir_all(home::blobs(home.home())).unwrap();
    let error = call(&buhin, "store_check", json!({})).unwrap_err();
    assert_eq!(error.code().as_str(), "io");
    fs::create_dir_all(blob.parent().unwrap()).unwrap();
    fs::write(&blob, "content").unwrap();
    assert_store_consistent(home.home());
}

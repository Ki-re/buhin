#![cfg(test)]

//! End-to-end marketplace tests across two `TestHome` clients and a live `buhin-server`,
//! covering push/search/pull, versioning/withdrawal, replays while the server is down,
//! `too_new` on a running server, partial `account remove` recovery, and full secret-leak audits
//! (SERVER section 10).

mod common;

use std::fs;
use std::process::Command;

use buhin_core::error::ErrorCode;
use buhin_core::op::CallMeta;
use buhin_core::ops::registry::RegistrySetInput;
use buhin_core::registry::{NOTICE, Scope};
use buhin_core::testkit::{TestHome, assert_store_consistent};
use buhin_server::db::{ServerDb, accounts};
use serde_json::{Value, json};

use common::{RunningServer, TestServerHome, assert_server_consistent, send_http};

fn server_bin(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_buhin-server"))
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .expect("run buhin-server")
}

#[test]
fn end_to_end_push_search_pull_versioning_replays_and_secret_audit() {
    let srv_home = TestServerHome::new();
    let srv_root = srv_home.home().root();

    // Provision accounts and tokens via the real `buhin-server` CLI binary.
    assert!(
        server_bin(srv_root, &["account", "add", "alice"])
            .status
            .success()
    );
    assert!(
        server_bin(srv_root, &["account", "add", "bob"])
            .status
            .success()
    );

    let alice_tok_out = server_bin(srv_root, &["token", "add", "alice", "--scope", "publish"]);
    assert!(alice_tok_out.status.success());
    let alice_tok_json: Value = serde_json::from_slice(&alice_tok_out.stdout).unwrap();
    let alice_token = alice_tok_json["token"].as_str().unwrap().to_owned();
    let alice_secret = alice_token.rsplit('_').next().unwrap().to_owned();

    let bob_tok_out = server_bin(srv_root, &["token", "add", "bob", "--scope", "read"]);
    assert!(bob_tok_out.status.success());
    let bob_tok_json: Value = serde_json::from_slice(&bob_tok_out.stdout).unwrap();
    let bob_token = bob_tok_json["token"].as_str().unwrap().to_owned();
    let bob_secret = bob_token.rsplit('_').next().unwrap().to_owned();

    let server = RunningServer::start_with_args(srv_home.home(), |args| {
        args.anonymous_read = false;
    });
    let base_url = format!("http://{}", server.addr);

    // Track every client output and error serialized as text for the secret-leak scan.
    let mut captured_texts: Vec<String> = Vec::new();

    // Verify Debug output of RegistrySetInput hides tokens.
    let dbg_input: RegistrySetInput = serde_json::from_value(json!({
        "name": "workshop",
        "base_url": base_url,
        "token": alice_token,
        "default": true
    }))
    .unwrap();
    captured_texts.push(format!("{dbg_input:?}"));

    // Two independent client stores: Alice (publisher) and Bob (consumer).
    let alice_home = TestHome::new();
    let bob_home = TestHome::new();
    let alice = alice_home.open();
    let bob = bob_home.open();

    let out = alice
        .call(
            "registry_set",
            json!({
                "name": "workshop",
                "base_url": base_url,
                "token": alice_token,
                "default": true
            }),
            &CallMeta::default(),
        )
        .unwrap();
    captured_texts.push(out.to_string());

    let out = bob
        .call(
            "registry_set",
            json!({
                "name": "workshop",
                "base_url": base_url,
                "token": bob_token,
                "default": true
            }),
            &CallMeta::default(),
        )
        .unwrap();
    captured_texts.push(out.to_string());

    // Bob's read-only token cannot push (403 -> unauthorized/scope).
    let work_dir = tempfile::tempdir().unwrap();
    let model_file = work_dir.path().join("resistor.step");
    let model_bytes = b"ISO-10303-21;STEP-MODEL-DATA;";
    fs::write(&model_file, model_bytes).unwrap();

    let bob_part = bob
        .call(
            "part_create",
            json!({
                "name": "Bob Local Part",
                "category": "other",
                "idempotency_key": "bob-p1"
            }),
            &CallMeta::default(),
        )
        .unwrap();
    let bob_push_err = bob
        .call(
            "registry_push",
            json!({
                "part_ids": [bob_part["part"]["id"]],
                "name": "Forbidden Pack"
            }),
            &CallMeta::default(),
        )
        .unwrap_err();
    assert_eq!(bob_push_err.code(), ErrorCode::Unauthorized);
    assert_eq!(bob_push_err.details()["reason"], "scope");
    captured_texts.push(serde_json::to_string(&bob_push_err).unwrap());

    // Alice creates two parts (one with attachment, stock, location, private notes/extra).
    let p1 = alice
        .call(
            "part_create",
            json!({
                "name": "10k 0805 Resistor",
                "category": "resistor",
                "manufacturer": "Yageo",
                "mpn": "RC0805-10K",
                "package": "0805",
                "tags": ["smd", "precision"],
                "params": {"resistance": "10 kΩ"},
                "notes": "PRIVATE ALICE NOTE",
                "extra": {"bin_code": "A-99"},
                "initial_stock": 50,
                "location": "Cabinet-4",
                "offers": [{
                    "supplier": "LCSC",
                    "sku": "C100",
                    "currency": "USD",
                    "prices": [{"min_qty": 1, "pack_price": "0.01"}]
                }],
                "idempotency_key": "alice-p1"
            }),
            &CallMeta::default(),
        )
        .unwrap();
    let p1_id = p1["part"]["id"].as_str().unwrap().to_owned();
    alice
        .call(
            "attachment_add",
            json!({"part_id": p1_id, "kind": "model3d", "path": model_file}),
            &CallMeta::default(),
        )
        .unwrap();

    let p2 = alice
        .call(
            "part_create",
            json!({
                "name": "100nF Ceramic Cap",
                "category": "capacitor",
                "manufacturer": "Murata",
                "mpn": "GRM-100N",
                "params": {"capacitance": "100 nF"},
                "idempotency_key": "alice-p2"
            }),
            &CallMeta::default(),
        )
        .unwrap();
    let p2_id = p2["part"]["id"].as_str().unwrap().to_owned();

    // Unacknowledged push fails locally because of the attachment.
    let warn_err = alice
        .call(
            "registry_push",
            json!({"all": true, "name": "Starter Passives"}),
            &CallMeta::default(),
        )
        .unwrap_err();
    assert_eq!(warn_err.code(), ErrorCode::InvalidInput);
    assert_eq!(warn_err.details()["field"], "acknowledge_warnings");
    captured_texts.push(serde_json::to_string(&warn_err).unwrap());

    // Push with acknowledge_warnings and an idempotency key.
    let push_meta = CallMeta {
        actor: "alice".to_owned(),
        idempotency_key: Some("e2e-push-1".to_owned()),
        stand_in: None,
    };
    let push_v1 = alice
        .call(
            "registry_push",
            json!({
                "all": true,
                "name": "Starter Passives",
                "description": "Common 0805 passives",
                "author": "Alice Workshop",
                "acknowledge_warnings": true
            }),
            &push_meta,
        )
        .unwrap();
    captured_texts.push(push_v1.to_string());
    assert_eq!(push_v1["created"], true);
    assert_eq!(push_v1["publisher"], "alice");
    assert_eq!(push_v1["part_count"], 2);
    let d1 = push_v1["digest"].as_str().unwrap().to_owned();

    // Crash-before-commit retry simulation: push the same selection again with a NEW key
    // (simulating a client that crashed after upload and before committing the idempotency key).
    let crash_retry_meta = CallMeta {
        actor: "alice".to_owned(),
        idempotency_key: Some("e2e-push-after-crash".to_owned()),
        stand_in: None,
    };
    let push_v1_retry = alice
        .call(
            "registry_push",
            json!({
                "all": true,
                "name": "Starter Passives",
                "description": "Common 0805 passives",
                "author": "Alice Workshop",
                "acknowledge_warnings": true
            }),
            &crash_retry_meta,
        )
        .unwrap();
    captured_texts.push(push_v1_retry.to_string());
    assert_eq!(push_v1_retry["created"], false);
    assert_eq!(push_v1_retry["digest"], d1);

    // Bob searches the registry and finds both parts.
    let search = bob
        .call(
            "registry_search",
            json!({"query": "10k", "params": {"R": {"min": "4k7", "max": "20k"}}}),
            &CallMeta::default(),
        )
        .unwrap();
    captured_texts.push(search.to_string());
    assert_eq!(search["notice"], NOTICE);
    assert_eq!(search["registry"], "workshop");
    assert_eq!(search["total"], 1);
    assert_eq!(search["items"][0]["part"]["id"], p1_id);
    assert_eq!(search["items"][0]["part"]["on_hand"], 0);
    assert_eq!(search["items"][0]["package"]["digest"], d1);

    // Bob pulls the package with an idempotency key.
    let pull_meta = CallMeta {
        actor: "bob".to_owned(),
        idempotency_key: Some("e2e-pull-1".to_owned()),
        stand_in: None,
    };
    let pulled = bob
        .call("registry_pull", json!({"digest": d1}), &pull_meta)
        .unwrap();
    captured_texts.push(pulled.to_string());
    assert_eq!(pulled["created"].as_array().unwrap().len(), 2);

    // Verify Bob got the full part data + exact attachment bytes, but NO stock/location/notes/extra.
    let bob_p1 = bob
        .call("part_get", json!({"part_id": p1_id}), &CallMeta::default())
        .unwrap();
    assert_eq!(bob_p1["part"]["name"], "10k 0805 Resistor");
    assert_eq!(bob_p1["part"]["on_hand"], 0);
    assert!(bob_p1["part"].get("location").is_none());
    assert!(bob_p1["part"].get("notes").is_none());
    assert!(bob_p1["part"].get("extra").is_none());
    let att_id = bob_p1["part"]["attachments"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let exported_model = work_dir.path().join("exported.step");
    bob.call(
        "attachment_export",
        json!({"attachment_id": att_id, "dest": exported_model}),
        &CallMeta::default(),
    )
    .unwrap();
    assert_eq!(fs::read(&exported_model).unwrap(), model_bytes);

    // Versioning & withdrawal: Alice updates p1 and pushes v2; Bob sees v2, then v1 after withdraw.
    alice
        .call(
            "part_update",
            json!({"part_id": p1_id, "patch": {"name": "10k 0805 Resistor Rev 2"}}),
            &CallMeta::default(),
        )
        .unwrap();
    let push_v2 = alice
        .call(
            "registry_push",
            json!({
                "part_ids": [p1_id],
                "name": "Starter Passives v2",
                "acknowledge_warnings": true
            }),
            &CallMeta::default(),
        )
        .unwrap();
    let d2 = push_v2["digest"].as_str().unwrap().to_owned();
    assert_ne!(d1, d2);

    let search_v2 = bob
        .call(
            "registry_search",
            json!({"query": "10k"}),
            &CallMeta::default(),
        )
        .unwrap();
    assert_eq!(search_v2["total"], 1);
    assert_eq!(
        search_v2["items"][0]["part"]["name"],
        "10k 0805 Resistor Rev 2"
    );
    assert_eq!(search_v2["items"][0]["package"]["digest"], d2);

    // Withdraw v2 via HTTP DELETE -> v1 reappears in search!
    let alice_auth = format!("Bearer {alice_token}");
    let del = send_http(
        server.addr,
        "DELETE",
        &format!("/api/v1/packages/{d2}"),
        &[("Authorization", &alice_auth)],
        b"",
    );
    assert_eq!(del.status, 200);
    captured_texts.push(String::from_utf8_lossy(&del.body).into_owned());

    let search_after = bob
        .call(
            "registry_search",
            json!({"query": "10k"}),
            &CallMeta::default(),
        )
        .unwrap();
    assert_eq!(search_after["total"], 1);
    assert_eq!(search_after["items"][0]["package"]["digest"], d1);
    assert_eq!(
        search_after["items"][0]["part"]["name"],
        "10k 0805 Resistor"
    );

    // Package list via CLI reflects both visible (d1) and withdrawn (d2).
    let list_out = server_bin(srv_root, &["package", "list", "alice"]);
    assert!(list_out.status.success());
    captured_texts.push(String::from_utf8_lossy(&list_out.stdout).into_owned());
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_json["total"], 2);

    // Also verify publisher listing for a removed account returns 404.
    assert!(
        server_bin(srv_root, &["account", "add", "temp-user"])
            .status
            .success()
    );
    assert!(
        server_bin(srv_root, &["account", "remove", "temp-user"])
            .status
            .success()
    );
    let bob_auth = format!("Bearer {bob_token}");
    let removed_pub = send_http(
        server.addr,
        "GET",
        "/api/v1/publishers/temp-user/packages",
        &[("Authorization", &bob_auth)],
        b"",
    );
    assert_eq!(removed_pub.status, 404);
    captured_texts.push(String::from_utf8_lossy(&removed_pub.body).into_owned());

    // Capture logs and stop the server.
    let logs = server.captured_logs();
    server.stop();

    // Replay BOTH `registry_push` and `registry_pull` with their keys WHILE THE SERVER IS DOWN!
    let replay_push = alice
        .call(
            "registry_push",
            json!({
                "all": true,
                "name": "Starter Passives",
                "description": "Common 0805 passives",
                "author": "Alice Workshop",
                "acknowledge_warnings": true
            }),
            &push_meta,
        )
        .unwrap();
    assert_eq!(replay_push["replayed"], true);
    assert_eq!(replay_push["digest"], d1);

    let replay_pull = bob
        .call("registry_pull", json!({"digest": d1}), &pull_meta)
        .unwrap();
    assert_eq!(replay_pull["replayed"], true);
    assert_eq!(replay_pull["created"], pulled["created"]);

    // Verify bob also still has p2.
    assert!(
        bob.call("part_get", json!({"part_id": p2_id}), &CallMeta::default())
            .is_ok()
    );

    // Secret-leak audit (SERVER section 10): neither token nor secret may appear anywhere except
    // in registries.json!
    let secrets = [
        alice_token.as_str(),
        alice_secret.as_str(),
        bob_token.as_str(),
        bob_secret.as_str(),
    ];
    for needle in secrets {
        assert!(!logs.contains(needle), "secret leaked in server logs");
        for text in &captured_texts {
            assert!(
                !text.contains(needle),
                "secret leaked in output/error: {text}"
            );
        }
        for db_file in [
            alice_home.home().database(),
            alice_home.home().root().join("buhin.db-wal"),
            bob_home.home().database(),
            bob_home.home().root().join("buhin.db-wal"),
            srv_home.home().database(),
            srv_home.home().root().join("buhin-server.db-wal"),
        ] {
            if let Ok(bytes) = fs::read(&db_file) {
                let text = String::from_utf8_lossy(&bytes);
                assert!(
                    !text.contains(needle),
                    "secret leaked in {}",
                    db_file.display()
                );
            }
        }
    }

    assert_server_consistent(srv_home.home());
    assert_store_consistent(alice_home.home());
    assert_store_consistent(bob_home.home());
}

#[test]
fn too_new_database_fails_on_running_server_and_on_start() {
    let srv_home = TestServerHome::new();
    let db = srv_home.open_db();
    accounts::add_account(&db, "alice").unwrap();
    let token = accounts::add_token(&db, "alice", Scope::Read)
        .unwrap()
        .token;
    drop(db);

    let server = RunningServer::start_with_args(srv_home.home(), |args| {
        args.anonymous_read = true;
    });

    // Normal request works before version bump.
    let ok = send_http(server.addr, "GET", "/api/v1/server", &[], b"");
    assert_eq!(ok.status, 200);

    // Simulate an upgrade migrating the database to a newer schema version while this older
    // binary is still running.
    {
        let conn = rusqlite::Connection::open(srv_home.home().database()).unwrap();
        conn.execute_batch("PRAGMA user_version = 999;").unwrap();
    }

    // Next request on the running server opens its own handle and fails with 500 store/too_new!
    let auth = format!("Bearer {token}");
    let resp = send_http(
        server.addr,
        "GET",
        "/api/v1/server",
        &[("Authorization", &auth)],
        b"",
    );
    assert_eq!(resp.status, 500);
    let err = resp.json();
    assert_eq!(err["code"], "store");
    assert_eq!(err["details"]["reason"], "too_new");

    server.stop();

    // Starting a new ServerDb or CLI command on the migrated DB also fails with store/too_new.
    let open_err = ServerDb::open(srv_home.home()).unwrap_err();
    assert_eq!(open_err.code(), ErrorCode::Store);
    assert_eq!(open_err.details()["reason"], "too_new");

    let cli_out = server_bin(srv_home.home().root(), &["account", "list"]);
    assert!(!cli_out.status.success());
    let cli_err: Value = serde_json::from_slice(&cli_out.stderr).unwrap();
    assert_eq!(cli_err["code"], "store");
    assert_eq!(cli_err["details"]["reason"], "too_new");
}

#[test]
fn partial_account_remove_interrupted_between_packages_completes_on_retry() {
    let srv_home = TestServerHome::new();
    let db = srv_home.open_db();
    accounts::add_account(&db, "alice").unwrap();
    let token = accounts::add_token(&db, "alice", Scope::Publish)
        .unwrap()
        .token;
    drop(db);

    let server = RunningServer::start_with_args(srv_home.home(), |_| {});
    let base_url = format!("http://{}", server.addr);

    let alice_home = TestHome::new();
    let alice = alice_home.open();
    alice
        .call(
            "registry_set",
            json!({"name": "srv", "base_url": base_url, "token": token}),
            &CallMeta::default(),
        )
        .unwrap();

    // Publish two distinct packages.
    for i in 1..=2 {
        let created = alice
            .call(
                "part_create",
                json!({
                    "name": format!("Part {i}"),
                    "category": "other",
                    "allow_duplicate": true,
                    "idempotency_key": format!("part-{i}")
                }),
                &CallMeta::default(),
            )
            .unwrap();
        alice
            .call(
                "registry_push",
                json!({
                    "part_ids": [created["part"]["id"]],
                    "name": format!("Pack {i}")
                }),
                &CallMeta::default(),
            )
            .unwrap();
    }
    server.stop();

    // Simulate `account remove` killed after marking `accounts.removed_at` and revoking tokens,
    // leaving its packages still visible.
    {
        let conn = rusqlite::Connection::open(srv_home.home().database()).unwrap();
        conn.execute(
            "UPDATE accounts SET removed_at = '2026-12-25T12:00:00.000Z' WHERE name = 'alice'",
            [],
        )
        .unwrap();
    }

    // Repeating `account remove alice` must finish withdrawing every remaining package and file!
    let out = server_bin(srv_home.home().root(), &["account", "remove", "alice"]);
    assert!(out.status.success());

    let list_out = server_bin(srv_home.home().root(), &["package", "list", "alice"]);
    assert!(list_out.status.success());
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    for item in list_json["items"].as_array().unwrap() {
        assert!(item["withdrawn_at"].is_string());
    }

    assert_server_consistent(srv_home.home());
    assert_store_consistent(alice_home.home());
}

#![cfg(test)]
#![cfg(feature = "testkit")]
#![cfg(feature = "registry")]

//! Integration tests for registry management operations (`registry_list`, `registry_set`,
//! `registry_remove`), concurrency, and token secrecy (SERVER sections 6.1, 6.2, 10).

mod common;

use std::fs;
use std::sync::{Arc, Barrier};
use std::thread;

use buhin_core::Buhin;
use buhin_core::error::ErrorCode;
use buhin_core::op::CallMeta;
use buhin_core::ops::registry::RegistrySetInput;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::json;

#[test]
fn registry_set_list_remove_rules_and_secret_hygiene() {
    let home = TestHome::new();
    let buhin = home.open();
    let token = "buhin_7_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    // Schema marks token as writeOnly.
    let schema = &Buhin::registry().get("registry_set").unwrap().input_schema;
    assert_eq!(schema["properties"]["token"]["writeOnly"], true);

    // Debug output of RegistrySetInput hides the token.
    let parsed_input: RegistrySetInput = serde_json::from_value(json!({
        "name": "workshop",
        "base_url": "https://parts.example.com/",
        "token": token,
        "default": true
    }))
    .unwrap();
    let debug_str = format!("{parsed_input:?}");
    assert!(debug_str.contains("[hidden]"));
    assert!(!debug_str.contains(token));
    assert!(!debug_str.contains(secret));

    // Empty list initially.
    let list = buhin
        .call("registry_list", json!({}), &CallMeta::default())
        .unwrap();
    assert_eq!(list, json!({"items": [], "total": 0}));

    // Invalid names and URLs are rejected.
    for bad in [
        json!({"name": "env", "base_url": "https://parts.example.com"}),
        json!({"name": "BAD NAME", "base_url": "https://parts.example.com"}),
        json!({"name": "a", "base_url": "http://parts.example.com"}),
        json!({"name": "a", "base_url": "https://parts.example.com?x=1"}),
        json!({"name": "a", "base_url": "https://parts.example.com#frag"}),
    ] {
        let err = buhin
            .call("registry_set", bad, &CallMeta::default())
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidInput);
    }

    // Invalid token value is never echoed in the error.
    let bad_tok = "SECRET_INVALID_TOKEN!@#";
    let err = buhin
        .call(
            "registry_set",
            json!({"name": "a", "base_url": "https://parts.example.com", "token": bad_tok}),
            &CallMeta::default(),
        )
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidInput);
    assert!(
        !serde_json::to_string(&err)
            .unwrap()
            .contains("SECRET_INVALID")
    );

    // Add first registry with token and idempotency key; single registry is effective default.
    let meta = CallMeta {
        actor: "tester".to_owned(),
        idempotency_key: Some("reg-set-1".to_owned()),
    };
    let created = buhin
        .call(
            "registry_set",
            json!({
                "name": "workshop",
                "base_url": "https://parts.example.com///",
                "token": token
            }),
            &meta,
        )
        .unwrap();
    assert_eq!(
        created,
        json!({
            "name": "workshop",
            "base_url": "https://parts.example.com",
            "default": true,
            "has_token": true,
            "source": "file"
        })
    );
    assert!(!created.to_string().contains(secret));

    // Replay returns the same response without leaking the token.
    let replayed = buhin
        .call(
            "registry_set",
            json!({
                "name": "workshop",
                "base_url": "https://parts.example.com///",
                "token": token
            }),
            &meta,
        )
        .unwrap();
    assert_eq!(replayed["replayed"], true);
    assert!(!replayed.to_string().contains(secret));

    // Unix permissions on registries.json must be 0600.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(home.home().registries())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Adding a second registry without `default: true` leaves neither as explicit default.
    let second = buhin
        .call(
            "registry_set",
            json!({"name": "local", "base_url": "http://127.0.0.1:8780/"}),
            &CallMeta::default(),
        )
        .unwrap();
    assert_eq!(second["default"], false);
    assert_eq!(second["has_token"], false);
    assert_eq!(second["base_url"], "http://127.0.0.1:8780");

    // Replacing `workshop` without `token` clears its token (address change never inherits token).
    let replaced = buhin
        .call(
            "registry_set",
            json!({"name": "workshop", "base_url": "https://other.example.com", "default": true}),
            &CallMeta::default(),
        )
        .unwrap();
    assert_eq!(replaced["has_token"], false);
    assert_eq!(replaced["default"], true);

    // Passing `default: false` on the current default clears its default role.
    let cleared = buhin
        .call(
            "registry_set",
            json!({"name": "workshop", "base_url": "https://other.example.com", "default": false}),
            &CallMeta::default(),
        )
        .unwrap();
    assert_eq!(cleared["default"], false);

    // Verify token never appeared in buhin.db or its WAL file (even with idempotency_key used!).
    for file in [
        home.home().database(),
        home.home().root().join("buhin.db-wal"),
    ] {
        if let Ok(bytes) = fs::read(&file) {
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                !text.contains(token),
                "token leaked into {}",
                file.display()
            );
            assert!(
                !text.contains(secret),
                "secret leaked into {}",
                file.display()
            );
        }
    }

    // Removing unknown registry -> not_found; removing `workshop` leaves `local` as sole default.
    let err = buhin
        .call(
            "registry_remove",
            json!({"name": "nope"}),
            &CallMeta::default(),
        )
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::NotFound);

    let removed = buhin
        .call(
            "registry_remove",
            json!({"name": "workshop"}),
            &CallMeta::default(),
        )
        .unwrap();
    assert_eq!(removed, json!({"name": "workshop"}));

    let list = buhin
        .call("registry_list", json!({}), &CallMeta::default())
        .unwrap();
    assert_eq!(list["total"], 1);
    assert_eq!(list["items"][0]["name"], "local");
    assert_eq!(list["items"][0]["default"], true);

    assert_store_consistent(home.home());
}

#[test]
fn registry_set_enforces_max_fifty_registries() {
    let home = TestHome::new();
    let buhin = home.open();
    for i in 0..50 {
        buhin
            .call(
                "registry_set",
                json!({"name": format!("reg-{i}"), "base_url": "https://parts.example.com"}),
                &CallMeta::default(),
            )
            .unwrap();
    }
    let err = buhin
        .call(
            "registry_set",
            json!({"name": "reg-50", "base_url": "https://parts.example.com"}),
            &CallMeta::default(),
        )
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidInput);
    assert_store_consistent(home.home());
}

#[test]
fn parallel_registry_set_and_registry_list_lose_no_entries() {
    let home = TestHome::new();
    // Pre-initialize store before concurrent threads open it.
    let _ = home.open();
    let root = home.home().clone();

    let barrier = Arc::new(Barrier::new(10));
    let mut handles = Vec::new();
    // 8 writers with distinct names + 2 concurrent readers.
    for i in 0..8 {
        let h = root.clone();
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            let buhin = Buhin::open(&h).unwrap();
            b.wait();
            buhin
                .call(
                    "registry_set",
                    json!({
                        "name": format!("reg-{i}"),
                        "base_url": format!("https://r{i}.example.com"),
                        "token": format!("buhin_{i}_abcdef0123456789")
                    }),
                    &CallMeta::default(),
                )
                .unwrap();
        }));
    }
    for _ in 0..2 {
        let h = root.clone();
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            let buhin = Buhin::open(&h).unwrap();
            b.wait();
            for _ in 0..10 {
                let list = buhin
                    .call("registry_list", json!({}), &CallMeta::default())
                    .unwrap();
                assert!(list["items"].is_array());
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }

    let buhin = home.open();
    let list = buhin
        .call("registry_list", json!({}), &CallMeta::default())
        .unwrap();
    assert_eq!(list["total"], 8);
    assert_store_consistent(home.home());
}

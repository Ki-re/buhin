#![cfg(test)]

//! Item 2 integration tests: CLI commands, cold start, lost DB, `GET /api/v1/server`,
//! authentication, rate limits, security headers, package DB helpers, and secret-leak checks.

mod common;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::process::Command;
use std::thread;

use buhin_core::id::PartId;
use buhin_core::model::Dimensions;
use buhin_core::normalize;
use buhin_core::package::{
    Extra, FORMAT, Manifest, ManifestPart, Package, PackageInfo, VERSION, listing, write_package,
};
use buhin_core::registry::Scope;
use buhin_core::time::Timestamp;
use buhin_server::db::accounts;
use buhin_server::db::packages::{
    IndexedPart, NewPackage, insert_package, list_packages, list_publisher_packages,
    load_package_by_digest, load_package_parts_page,
};
use serde_json::{Value, json};

use common::{RunningServer, TestServerHome, assert_server_consistent, send_http};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_buhin-server")
}

fn run_cli(home: &TestServerHome, args: &[&str]) -> (i32, Value) {
    let output = Command::new(bin())
        .arg("--home")
        .arg(home.home().root())
        .args(args)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stream = if code == 0 {
        &output.stdout
    } else {
        &output.stderr
    };
    let text = String::from_utf8(stream.clone()).unwrap();
    assert!(text.is_ascii(), "CLI JSON output must be ASCII: {text}");
    let json: Value = serde_json::from_str(text.trim()).unwrap_or_else(|e| {
        panic!(
            "CLI output was not valid JSON (exit {code}): {e}\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (code, json)
}

#[test]
fn cli_accounts_and_tokens_lifecycle_and_secrets() {
    let home = TestServerHome::new();

    // Invalid account names fail with exit 2 (invalid_input).
    for bad in ["UPPER", "two words", "-leading", "trailing-", "a--b", ""] {
        let (code, err) = run_cli(&home, &["account", "add", bad]);
        assert_eq!(code, 2, "{bad}");
        assert_eq!(err["code"], "invalid_input");
    }

    // Add accounts.
    let (code, alice) = run_cli(&home, &["account", "add", "alice"]);
    assert_eq!(code, 0);
    assert_eq!(alice["name"], "alice");

    // Duplicate account fails with exit 4 (conflict / unique_key).
    let (code, dup) = run_cli(&home, &["account", "add", "alice"]);
    assert_eq!(code, 4);
    assert_eq!(dup["code"], "conflict");
    assert_eq!(dup["details"]["reason"], "unique_key");

    // Token add for unknown account fails with exit 3 (not_found).
    let (code, missing) = run_cli(&home, &["token", "add", "nobody", "--scope", "read"]);
    assert_eq!(code, 3);
    assert_eq!(missing["code"], "not_found");

    // Issue read and publish tokens.
    let (code, read_tok) = run_cli(&home, &["token", "add", "alice", "--scope", "read"]);
    assert_eq!(code, 0);
    let read_secret = read_tok["token"].as_str().unwrap().to_owned();
    let read_id = read_tok["token_id"].as_i64().unwrap();
    assert!(read_secret.starts_with(&format!("buhin_{read_id}_")));

    let (code, pub_tok) = run_cli(&home, &["token", "add", "alice", "--scope", "publish"]);
    assert_eq!(code, 0);
    let pub_secret = pub_tok["token"].as_str().unwrap().to_owned();
    let pub_id = pub_tok["token_id"].as_i64().unwrap();
    assert_ne!(read_id, pub_id);
    assert_ne!(read_secret, pub_secret);

    // Lists never reveal raw tokens or secret hexes.
    let (code, listed_accounts) = run_cli(&home, &["account", "list"]);
    assert_eq!(code, 0);
    assert_eq!(listed_accounts["total"], 1);
    assert_eq!(listed_accounts["items"][0]["name"], "alice");
    assert_eq!(listed_accounts["items"][0]["packages"], 0);
    assert_eq!(listed_accounts["items"][0]["bytes"], 0);

    let (code, listed_tokens) = run_cli(&home, &["token", "list", "alice"]);
    assert_eq!(code, 0);
    assert_eq!(listed_tokens["total"], 2);
    let listed_str = listed_tokens.to_string();
    let read_hex = read_secret.rsplit('_').next().unwrap();
    let pub_hex = pub_secret.rsplit('_').next().unwrap();
    assert!(!listed_str.contains(&read_secret));
    assert!(!listed_str.contains(read_hex));
    assert!(!listed_str.contains(&pub_secret));
    assert!(!listed_str.contains(pub_hex));

    // Revoking is idempotent.
    let (code, rev1) = run_cli(&home, &["token", "revoke", &read_id.to_string()]);
    assert_eq!(code, 0);
    let (code, rev2) = run_cli(&home, &["token", "revoke", &read_id.to_string()]);
    assert_eq!(code, 0);
    assert_eq!(rev1["revoked_at"], rev2["revoked_at"]);

    // Revoking unknown token fails with exit 3.
    let (code, err) = run_cli(&home, &["token", "revoke", "999999"]);
    assert_eq!(code, 3);
    assert_eq!(err["code"], "not_found");

    // Secrets never appear in buhin-server.db or its WAL file.
    for file in [
        home.home().database(),
        home.home().root().join("buhin-server.db-wal"),
    ] {
        if let Ok(bytes) = fs::read(&file) {
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                !text.contains(&read_secret),
                "token leaked in {}",
                file.display()
            );
            assert!(
                !text.contains(read_hex),
                "secret leaked in {}",
                file.display()
            );
            assert!(
                !text.contains(&pub_secret),
                "token leaked in {}",
                file.display()
            );
            assert!(
                !text.contains(pub_hex),
                "secret leaked in {}",
                file.display()
            );
        }
    }

    assert_server_consistent(home.home());
}

#[test]
fn cold_start_of_empty_data_dir_by_many_processes_succeeds() {
    let home = TestServerHome::new();
    // Remove root so processes race even on directory creation.
    fs::remove_dir(home.home().root()).unwrap();
    let root = home.home().root().to_path_buf();

    let handles: Vec<_> = (0..8)
        .map(|i| {
            let root = root.clone();
            thread::spawn(move || {
                let name = format!("user-{i}");
                let output = Command::new(bin())
                    .arg("--home")
                    .arg(&root)
                    .args(["account", "add", &name])
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "process {i} failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }

    let (code, listed) = run_cli(&home, &["account", "list"]);
    assert_eq!(code, 0);
    assert_eq!(listed["total"], 8);
    assert_server_consistent(home.home());
}

#[test]
fn lost_database_blocks_cli_and_preserves_package_files() {
    let home = TestServerHome::new();
    let fan_out = home.home().packages().join("aa");
    fs::create_dir_all(&fan_out).unwrap();
    let pkg = fan_out.join(format!("{}.buhin", "aa".repeat(32)));
    fs::write(&pkg, b"precious-package").unwrap();

    // Missing DB -> exit 1, store / corrupt, DB not created.
    let (code, err) = run_cli(&home, &["account", "add", "alice"]);
    assert_eq!(code, 1);
    assert_eq!(err["code"], "store");
    assert_eq!(err["details"]["reason"], "corrupt");
    assert!(!home.home().database().exists());
    assert_eq!(fs::read(&pkg).unwrap(), b"precious-package");

    // Misnamed copy.db -> still refused.
    fs::write(home.home().root().join("copy.db"), b"snapshot").unwrap();
    let (code, err) = run_cli(&home, &["account", "add", "alice"]);
    assert_eq!(code, 1);
    assert_eq!(err["details"]["reason"], "corrupt");

    // Empty 0-byte DB -> still refused.
    fs::write(home.home().database(), b"").unwrap();
    let (code, err) = run_cli(&home, &["account", "add", "alice"]);
    assert_eq!(code, 1);
    assert_eq!(err["details"]["reason"], "corrupt");
    assert_eq!(fs::read(&pkg).unwrap(), b"precious-package");
}

#[test]
fn server_info_auth_headers_rate_limits_and_secret_hygiene() {
    let home = TestServerHome::new();
    let db = home.open_db();
    accounts::add_account(&db, "workshop").unwrap();
    let read_tok = accounts::add_token(&db, "workshop", Scope::Read).unwrap();
    let pub_tok = accounts::add_token(&db, "workshop", Scope::Publish).unwrap();
    let revoked_tok = accounts::add_token(&db, "workshop", Scope::Read).unwrap();
    accounts::revoke_token(&db, revoked_tok.token_id).unwrap();
    drop(db);

    let server = RunningServer::start_with_args(home.home(), |args| {
        args.anonymous_read = true;
        args.trust_proxy = true;
        args.rate_per_address = 100;
        args.rate_per_token = 2;
    });

    // 1. Anonymous GET /api/v1/server succeeds and sets security headers.
    let resp = send_http(server.addr, "GET", "/api/v1/server", &[], b"");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(resp.header("referrer-policy"), Some("no-referrer"));
    assert_eq!(resp.header("cache-control"), Some("no-store"));
    assert_eq!(
        resp.header("content-security-policy"),
        Some("default-src 'none'; frame-ancestors 'none'")
    );
    assert!(resp.header("access-control-allow-origin").is_none());
    assert!(resp.header("set-cookie").is_none());
    let body = resp.json();
    assert_eq!(body["service"], "buhin-server");
    assert_eq!(body["anonymous_read"], true);
    assert!(body.get("account").is_none());
    assert_eq!(body["limits"]["default_page_size"], 20);

    // 2. Valid token adds `account` info.
    let auth_header = format!("Bearer {}", pub_tok.token);
    let resp = send_http(
        server.addr,
        "GET",
        "/api/v1/server",
        &[("Authorization", &auth_header)],
        b"",
    );
    assert_eq!(resp.status, 200);
    let body = resp.json();
    assert_eq!(
        body["account"],
        json!({"name": "workshop", "scope": "publish", "packages": 0, "bytes": 0})
    );

    // 3. Invalid, unknown, malformed, or revoked tokens fail with 401 + WWW-Authenticate
    // even on /api/v1/server with --anonymous-read.
    let bad_headers = [
        "Bearer not-a-token".to_owned(),
        format!("Bearer buhin_999_{}", "a".repeat(64)),
        format!("Bearer buhin_{}_{}", read_tok.token_id, "0".repeat(64)),
        format!("Bearer {}", revoked_tok.token),
        "Basic dXNlcjpwYXNz".to_owned(),
    ];
    for header in &bad_headers {
        let resp = send_http(
            server.addr,
            "GET",
            "/api/v1/server",
            &[("Authorization", header)],
            b"",
        );
        assert_eq!(resp.status, 401, "{header}");
        assert_eq!(resp.header("www-authenticate"), Some("Bearer"));
        let err = resp.json();
        assert_eq!(err["code"], "unauthorized");
        assert_eq!(err["details"]["reason"], "token");
    }

    // 4. Token rate limit triggers 429 with Retry-After after 2 requests.
    let read_auth = format!("Bearer {}", read_tok.token);
    for _ in 0..2 {
        let resp = send_http(
            server.addr,
            "GET",
            "/api/v1/server",
            &[("Authorization", &read_auth)],
            b"",
        );
        assert_eq!(resp.status, 200);
    }
    let limited = send_http(
        server.addr,
        "GET",
        "/api/v1/server",
        &[("Authorization", &read_auth)],
        b"",
    );
    assert_eq!(limited.status, 429);
    assert!(limited.header("retry-after").is_some());
    let err = limited.json();
    assert_eq!(err["code"], "unavailable");
    assert_eq!(err["details"]["reason"], "rate");
    assert!(err["details"]["retry_after_s"].as_u64().unwrap() >= 1);

    // 5. Method not allowed (405) and unknown route (404).
    let resp405 = send_http(server.addr, "POST", "/api/v1/server", &[], b"");
    assert_eq!(resp405.status, 405);
    assert_eq!(resp405.json()["code"], "invalid_input");
    assert_eq!(resp405.json()["details"]["field"], "method");

    let resp404 = send_http(
        server.addr,
        "GET",
        "/api/v1/does-not-exist?secret=1",
        &[],
        b"",
    );
    assert_eq!(resp404.status, 404);
    assert_eq!(resp404.json()["code"], "not_found");
    assert_eq!(resp404.json()["details"]["kind"], "route");

    // 6. Verify logs contain no tokens, secrets, or query strings.
    let logs = server.captured_logs();
    for tok in [&read_tok.token, &pub_tok.token, &revoked_tok.token] {
        let hex = tok.rsplit('_').next().unwrap();
        assert!(!logs.contains(tok), "full token leaked in logs");
        assert!(!logs.contains(hex), "token secret leaked in logs");
    }
    assert!(!logs.contains("secret=1"), "query string leaked in logs");
    assert!(logs.contains("workshop GET /api/v1/server 200"));

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn address_rate_limit_normalizes_forwarded_ipv4_mapped_ipv6() {
    let home = TestServerHome::new();
    let server = RunningServer::start_with_args(home.home(), |args| {
        args.trust_proxy = true;
        args.rate_per_address = 2;
    });

    // IPv4 and IPv4-mapped IPv6 share one bucket.
    let r1 = send_http(
        server.addr,
        "GET",
        "/api/v1/server",
        &[("X-Forwarded-For", "198.51.100.1, 203.0.113.7")],
        b"",
    );
    assert_eq!(r1.status, 200);
    let r2 = send_http(
        server.addr,
        "GET",
        "/api/v1/server",
        &[("X-Forwarded-For", "198.51.100.9, ::ffff:203.0.113.7")],
        b"",
    );
    assert_eq!(r2.status, 200);
    let r3 = send_http(
        server.addr,
        "GET",
        "/api/v1/server",
        &[("X-Forwarded-For", "::ffff:203.0.113.7")],
        b"",
    );
    assert_eq!(r3.status, 429);

    // Another IPv4-mapped address gets its own bucket.
    let r4 = send_http(
        server.addr,
        "GET",
        "/api/v1/server",
        &[("X-Forwarded-For", "::ffff:203.0.113.8")],
        b"",
    );
    assert_eq!(r4.status, 200);

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn db_packages_insert_load_page_and_list_are_consistent() {
    let home = TestServerHome::new();
    let db = home.open_db();
    accounts::add_account(&db, "maker").unwrap();

    // Build a real .buhin package file.
    let part_id: PartId = "0193f1c0-0000-7000-8000-000000000001".parse().unwrap();
    let mut params = BTreeMap::new();
    params.insert("resistance".to_owned(), "10 kΩ".to_owned());
    let manifest = Manifest {
        format: FORMAT.to_owned(),
        version: VERSION,
        package: PackageInfo {
            id: "0193f1c0-0000-7000-8000-000000000000".to_owned(),
            name: "Starter pack".to_owned(),
            description: "Resistors".to_owned(),
            author: "Maker".to_owned(),
            created_at: Timestamp::now(),
            generator: "buhin 0.2.0".to_owned(),
        },
        parts: vec![ManifestPart {
            id: part_id,
            name: "10k 0805".to_owned(),
            category: "resistor".to_owned(),
            description: "1%".to_owned(),
            manufacturer: Some("Yageo".to_owned()),
            mpn: Some("RC0805-10K".to_owned()),
            package: Some("0805".to_owned()),
            stock_unit: "pcs".to_owned(),
            tags: vec!["SMD".to_owned()],
            dimensions: Dimensions::default(),
            params,
            extra: Extra::from(serde_json::Map::new()),
            notes: String::new(),
            offers: Vec::new(),
            attachments: Vec::new(),
            stock: None,
        }],
    };
    let tmp_file = home.home().tmp().join("test.buhin");
    let mut out = File::create(&tmp_file).unwrap();
    let digest = write_package::<File>(&manifest, |_| unreachable!(), &mut out).unwrap();
    drop(out);
    let size = fs::metadata(&tmp_file).unwrap().len();

    let opened = Package::open(File::open(&tmp_file).unwrap()).unwrap();
    let listed = listing(&opened.manifest.parts[0], "/parts/0").unwrap();
    let part = &opened.manifest.parts[0];
    let tag_keys: Vec<String> = part.tags.iter().map(|t| normalize::name_key(t)).collect();
    let indexed = IndexedPart {
        part_id: part.id,
        category: part.category.clone(),
        mfr_key: part
            .manufacturer
            .as_deref()
            .map(normalize::mfr_key)
            .unwrap_or_default(),
        mpn_key: part.mpn.as_deref().and_then(normalize::mpn_key),
        tag_keys_json: serde_json::to_string(&tag_keys).unwrap(),
        summary_json: serde_json::to_string(&listed.summary).unwrap(),
        params: listed
            .params
            .iter()
            .map(|(k, v)| (k.clone(), v.text.clone(), v.num))
            .collect(),
        fts_body: listed.text,
    };

    let final_path = home.home().package(&digest).unwrap();
    fs::create_dir_all(final_path.parent().unwrap()).unwrap();
    fs::rename(&tmp_file, &final_path).unwrap();

    let tx = db.begin_write().unwrap();
    let account = accounts::find_account_by_name(&tx, "maker")
        .unwrap()
        .unwrap();
    let seq = insert_package(
        &tx,
        &NewPackage {
            digest: digest.clone(),
            account_id: account.id,
            size,
            manifest_size: opened.manifest_size,
            name: opened.manifest.package.name.clone(),
            description: opened.manifest.package.description.clone(),
            author: opened.manifest.package.author.clone(),
            generator: opened.manifest.package.generator.clone(),
            created_at: opened.manifest.package.created_at,
            parts: vec![indexed],
        },
        Timestamp::now(),
    )
    .unwrap();
    tx.commit().unwrap();

    let tx = db.begin_read().unwrap();
    let loaded = load_package_by_digest(&tx, &digest).unwrap().unwrap();
    assert_eq!(loaded.seq, seq);
    assert_eq!(loaded.publisher, "maker");
    assert_eq!(loaded.part_count, 1);

    let page = load_package_parts_page(&tx, seq, 20, 0).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, part_id);

    let pub_pkgs = list_publisher_packages(&tx, "maker", 20, 0).unwrap();
    assert_eq!(pub_pkgs.total, 1);
    assert_eq!(pub_pkgs.items[0].package.digest, digest);
    drop(tx);

    let all_pkgs = list_packages(&db, Some("maker")).unwrap();
    assert_eq!(all_pkgs.len(), 1);
    assert_eq!(all_pkgs[0].digest, digest);
    drop(db);

    assert_server_consistent(home.home());
}

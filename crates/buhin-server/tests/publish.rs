#![cfg(test)]

//! Item 3 integration tests: publish, withdraw, account remove, start-up cleanup,
//! limits, quotas, concurrency, races, and crash recovery (SERVER sections 4.5-4.7, 5.5, 5.8, 10).

mod common;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, SystemTime};

use buhin_core::id::PartId;
use buhin_core::model::{AttachmentKind, Dimensions};
use buhin_core::package::{
    Extra, FORMAT, Manifest, ManifestAttachment, ManifestPart, ManifestStock, PackageInfo, VERSION,
    write_package,
};
use buhin_core::registry::Scope;
use buhin_core::time::Timestamp;
use buhin_server::db::accounts;
use buhin_server::settings::{ServeArgs, Settings};
use serde_json::Value;
use sha2::{Digest, Sha256};

use common::{RunningServer, TestServerHome, assert_server_consistent, send_http};

const PKG_CT: &str = "application/vnd.buhin.package+zip";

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
    let json: Value = serde_json::from_str(text.trim()).unwrap_or_else(|e| {
        panic!(
            "CLI output was not JSON (exit {code}): {e}\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (code, json)
}

fn make_part(seed: u128, name: &str) -> ManifestPart {
    let uuid = format!("0193f1c0-0000-7000-8000-{seed:012x}");
    let id: PartId = uuid.parse().unwrap();
    ManifestPart {
        id,
        name: name.to_owned(),
        category: "resistor".to_owned(),
        description: "Test component".to_owned(),
        manufacturer: Some("Yageo".to_owned()),
        mpn: Some(format!("MPN-{seed}")),
        package: Some("0805".to_owned()),
        stock_unit: "pcs".to_owned(),
        tags: vec!["smd".to_owned()],
        dimensions: Dimensions::default(),
        params: BTreeMap::from([("resistance".to_owned(), "10 kΩ".to_owned())]),
        extra: Extra::from(serde_json::Map::new()),
        notes: String::new(),
        offers: Vec::new(),
        attachments: Vec::new(),
        stock: None,
    }
}

fn build_package_bytes(name: &str, parts: Vec<ManifestPart>) -> (Vec<u8>, String) {
    build_package_with_blobs(name, parts, BTreeMap::new())
}

fn build_package_with_blobs(
    name: &str,
    parts: Vec<ManifestPart>,
    blobs: BTreeMap<String, Vec<u8>>,
) -> (Vec<u8>, String) {
    let manifest = Manifest {
        format: FORMAT.to_owned(),
        version: VERSION,
        package: PackageInfo {
            id: "0193f1c0-0000-7000-8000-000000000000".to_owned(),
            name: name.to_owned(),
            description: "Pack".to_owned(),
            author: "Tester".to_owned(),
            created_at: "2026-12-24T10:00:00.000Z".parse::<Timestamp>().unwrap(),
            generator: "buhin 0.2.0".to_owned(),
        },
        parts,
    };
    let mut cursor = Cursor::new(Vec::new());
    let digest = write_package(
        &manifest,
        |sha256| {
            let data = blobs.get(sha256).cloned().unwrap_or_default();
            Ok(Cursor::new(data))
        },
        &mut cursor,
    )
    .unwrap();
    (cursor.into_inner(), digest)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn setup_accounts(home: &TestServerHome) -> (String, String, String) {
    let db = home.open_db();
    accounts::add_account(&db, "alice").unwrap();
    accounts::add_account(&db, "bob").unwrap();
    let alice_pub = accounts::add_token(&db, "alice", Scope::Publish)
        .unwrap()
        .token;
    let alice_read = accounts::add_token(&db, "alice", Scope::Read)
        .unwrap()
        .token;
    let bob_pub = accounts::add_token(&db, "bob", Scope::Publish)
        .unwrap()
        .token;
    (alice_pub, alice_read, bob_pub)
}

#[test]
fn publish_consequence_table_and_withdraw_rules() {
    let home = TestServerHome::new();
    let (alice_pub, alice_read, bob_pub) = setup_accounts(&home);
    let server = RunningServer::start_with_args(home.home(), |args| {
        args.max_account_packages = 1;
    });

    let (pkg_bytes, expected_digest) = build_package_bytes("Pack A", vec![make_part(1, "10k")]);
    let alice_auth = format!("Bearer {alice_pub}");
    let read_auth = format!("Bearer {alice_read}");
    let bob_auth = format!("Bearer {bob_pub}");

    // Read token cannot publish -> 403 scope + Connection: close.
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &read_auth), ("Content-Type", PKG_CT)],
        &pkg_bytes,
    );
    assert_eq!(resp.status, 403);
    assert_eq!(resp.json()["code"], "unauthorized");
    assert_eq!(resp.json()["details"]["reason"], "scope");
    assert_eq!(resp.header("connection"), Some("close"));

    // Wrong Content-Type -> 415.
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[
            ("Authorization", &alice_auth),
            ("Content-Type", "application/octet-stream"),
        ],
        &pkg_bytes,
    );
    assert_eq!(resp.status, 415);
    assert_eq!(resp.json()["details"]["field"], "content-type");

    // Content-Encoding refused -> 415.
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[
            ("Authorization", &alice_auth),
            ("Content-Type", PKG_CT),
            ("Content-Encoding", "gzip"),
        ],
        &pkg_bytes,
    );
    assert_eq!(resp.status, 415);
    assert_eq!(resp.json()["details"]["field"], "content-encoding");

    // First publish -> 201 created: true, owned: true.
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &pkg_bytes,
    );
    assert_eq!(resp.status, 201);
    let created = resp.json();
    assert_eq!(created["digest"], expected_digest);
    assert_eq!(created["created"], true);
    assert_eq!(created["owned"], true);
    assert_eq!(created["publisher"], "alice");
    assert_eq!(created["part_count"], 1);
    assert_eq!(created["size"], pkg_bytes.len() as u64);

    // Same account publishes visible digest again EVEN WHEN AT QUOTA (max_account_packages=1) -> 200 created: false.
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &pkg_bytes,
    );
    assert_eq!(resp.status, 200);
    let again = resp.json();
    assert_eq!(again["created"], false);
    assert_eq!(again["owned"], true);
    assert_eq!(again["publisher"], "alice");
    assert_eq!(again["published_at"], created["published_at"]);

    // Another account publishes visible digest -> 200 created: false, owned: false, publisher stays alice.
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &bob_auth), ("Content-Type", PKG_CT)],
        &pkg_bytes,
    );
    assert_eq!(resp.status, 200);
    let by_bob = resp.json();
    assert_eq!(by_bob["created"], false);
    assert_eq!(by_bob["owned"], false);
    assert_eq!(by_bob["publisher"], "alice");

    // Same manifest digest with different archive bytes (an archive comment appended to EOCD)
    // keeps the first stored file byte-for-byte.
    let mut alt_bytes = pkg_bytes.clone();
    let comment = b"extra-comment";
    let eocd_comment_len_pos = alt_bytes.len() - 2;
    let old_len = u16::from_le_bytes([
        alt_bytes[eocd_comment_len_pos],
        alt_bytes[eocd_comment_len_pos + 1],
    ]);
    let new_len = old_len + u16::try_from(comment.len()).unwrap();
    alt_bytes[eocd_comment_len_pos..eocd_comment_len_pos + 2]
        .copy_from_slice(&new_len.to_le_bytes());
    alt_bytes.extend_from_slice(comment);
    assert_ne!(alt_bytes, pkg_bytes);
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &alt_bytes,
    );
    assert_eq!(resp.status, 200);
    assert_eq!(resp.json()["created"], false);
    assert_eq!(
        fs::read(home.home().package(&expected_digest).unwrap()).unwrap(),
        pkg_bytes
    );

    // Different package exceeds alice's quota (max_account_packages=1) -> 409 conflict/quota.
    let (pkg_b, _) = build_package_bytes("Pack B", vec![make_part(2, "20k")]);
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &pkg_b,
    );
    assert_eq!(resp.status, 409);
    let err = resp.json();
    assert_eq!(err["code"], "conflict");
    assert_eq!(err["details"]["reason"], "quota");
    assert_eq!(err["details"]["limit"], "max_account_packages");
    assert_eq!(err["details"]["max"], 1);

    // Bob cannot withdraw Alice's visible package -> 403 owner.
    let del_path = format!("/api/v1/packages/{expected_digest}");
    let resp = send_http(
        server.addr,
        "DELETE",
        &del_path,
        &[("Authorization", &bob_auth)],
        b"",
    );
    assert_eq!(resp.status, 403);
    assert_eq!(resp.json()["code"], "unauthorized");
    assert_eq!(resp.json()["details"]["reason"], "owner");

    // Malformed digest on DELETE -> 422 invalid_input.
    let resp = send_http(
        server.addr,
        "DELETE",
        "/api/v1/packages/not-a-digest",
        &[("Authorization", &alice_auth)],
        b"",
    );
    assert_eq!(resp.status, 422);
    assert_eq!(resp.json()["code"], "invalid_input");

    // Alice withdraws her package -> 200; repeating -> 200 with identical timestamp.
    let resp1 = send_http(
        server.addr,
        "DELETE",
        &del_path,
        &[("Authorization", &alice_auth)],
        b"",
    );
    assert_eq!(resp1.status, 200);
    let w1 = resp1.json();
    assert_eq!(w1["digest"], expected_digest);
    assert_eq!(w1["publisher"], "alice");
    assert!(!home.home().package(&expected_digest).unwrap().exists());

    let resp2 = send_http(
        server.addr,
        "DELETE",
        &del_path,
        &[("Authorization", &alice_auth)],
        b"",
    );
    assert_eq!(resp2.status, 200);
    assert_eq!(resp2.json()["withdrawn_at"], w1["withdrawn_at"]);

    // Bob deleting Alice's now-withdrawn package gets 404 (not told apart from unknown).
    let resp = send_http(
        server.addr,
        "DELETE",
        &del_path,
        &[("Authorization", &bob_auth)],
        b"",
    );
    assert_eq!(resp.status, 404);
    assert_eq!(resp.json()["code"], "not_found");

    // Republishing a withdrawn digest fails with 409 conflict/archived for both Alice and Bob.
    for auth in [&alice_auth, &bob_auth] {
        let resp = send_http(
            server.addr,
            "POST",
            "/api/v1/packages",
            &[("Authorization", auth), ("Content-Type", PKG_CT)],
            &pkg_bytes,
        );
        assert_eq!(resp.status, 409);
        assert_eq!(resp.json()["code"], "conflict");
        assert_eq!(resp.json()["details"]["reason"], "archived");
    }

    server.stop();
    assert_server_consistent(home.home());
}

/// A raw upload request head; `extra` holds the framing headers.
fn upload_head(server: &RunningServer, auth: &str, extra: &str) -> String {
    format!(
        "POST /api/v1/packages HTTP/1.1\r\nHost: {}\r\nAuthorization: {auth}\r\n\
         Content-Type: {PKG_CT}\r\nConnection: close\r\n{extra}\r\n\r\n",
        server.addr
    )
}

/// One HTTP chunk of `len` bytes.
fn chunk(len: usize) -> Vec<u8> {
    let mut chunk = format!("{len:x}\r\n").into_bytes();
    chunk.resize(chunk.len() + len, b'A');
    chunk.extend_from_slice(b"\r\n");
    chunk
}

#[test]
fn refused_upload_answers_a_client_that_sends_everything_before_it_reads() {
    let home = TestServerHome::new();
    let (alice_pub, _, _) = setup_accounts(&home);
    let alice_auth = format!("Bearer {alice_pub}");
    let server = RunningServer::start_with_args(home.home(), |args| args.max_package_mib = 1);
    let body = vec![b'A'; 4 * 1024 * 1024];

    // Refused before the body is touched.
    for (auth, status) in [(alice_auth.as_str(), 413), ("Bearer wrong", 401)] {
        let resp = send_http(
            server.addr,
            "POST",
            "/api/v1/packages",
            &[("Authorization", auth), ("Content-Type", PKG_CT)],
            &body,
        );
        assert_eq!(resp.status, status);
    }

    // Refused in the middle of the body.
    let mut stream = TcpStream::connect(server.addr).unwrap();
    let head = upload_head(&server, &alice_auth, "Transfer-Encoding: chunked");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(&chunk(4 * 1024 * 1024)).unwrap();
    stream.write_all(b"0\r\n\r\n").unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    assert!(text.starts_with("HTTP/1.1 413"), "{text}");

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn refused_upload_is_not_asked_to_continue() {
    let home = TestServerHome::new();
    let (alice_pub, _, _) = setup_accounts(&home);
    let alice_auth = format!("Bearer {alice_pub}");
    let server = RunningServer::start_with_args(home.home(), |args| args.max_package_mib = 1);

    for (auth, status) in [(alice_auth.as_str(), "413"), ("Bearer wrong", "401")] {
        let mut stream = TcpStream::connect(server.addr).unwrap();
        let head = upload_head(
            &server,
            auth,
            "Expect: 100-continue\r\nContent-Length: 4194304",
        );
        stream.write_all(head.as_bytes()).unwrap();
        // Far less than the 30 s for which a server that reads the body would wait.
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        assert!(text.starts_with(&format!("HTTP/1.1 {status}")), "{text}");
    }
    server.stop();
}

#[test]
fn draining_a_refused_upload_is_bounded_and_holds_no_permit() {
    let home = TestServerHome::new();
    let (alice_pub, _, _) = setup_accounts(&home);
    let alice_auth = format!("Bearer {alice_pub}");
    let args = ServeArgs {
        max_package_mib: 1,
        max_uploads: 1,
        ..ServeArgs::default()
    };
    let mut settings = Settings::from_args(args).unwrap();
    settings.upload_pause = Duration::from_secs(2);
    let server = RunningServer::start(home.home(), settings);
    let head = upload_head(&server, &alice_auth, "Transfer-Encoding: chunked");

    // Refused in the middle of the body and still open: the only permit is free again.
    let mut open = TcpStream::connect(server.addr).unwrap();
    open.write_all(head.as_bytes()).unwrap();
    open.write_all(&chunk(2 * 1024 * 1024)).unwrap();
    let mut status = [0u8; 12];
    open.read_exact(&mut status).unwrap();
    assert_eq!(&status, b"HTTP/1.1 413");
    let (pkg, _) = build_package_bytes("Free", vec![make_part(600, "free")]);
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &pkg,
    );
    assert_eq!(resp.status, 201);

    // A client that never stops sending small pieces is cut off by the total time.
    let started = std::time::Instant::now();
    while open.write_all(&chunk(16)).is_ok() {
        assert!(started.elapsed() < Duration::from_secs(20), "never cut off");
        thread::sleep(Duration::from_millis(50));
    }

    // A client that sends far more than the limit is cut off by the byte bound.
    let mut flood = TcpStream::connect(server.addr).unwrap();
    flood.write_all(head.as_bytes()).unwrap();
    let piece = chunk(1024 * 1024);
    assert!((0..256).any(|_| flood.write_all(&piece).is_err()));

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn publish_rejects_stock_oversized_summary_corrupt_blob_and_limits() {
    let home = TestServerHome::new();
    let (alice_pub, _, _) = setup_accounts(&home);
    let alice_auth = format!("Bearer {alice_pub}");

    let args = ServeArgs {
        max_package_mib: 1,
        max_manifest_mib: 1,
        max_package_parts: 2,
        max_account_mib: 1,
        ..ServeArgs::default()
    };
    let mut settings = Settings::from_args(args).unwrap();
    settings.upload_pause = Duration::from_millis(250);
    let server = RunningServer::start(home.home(), settings);

    // 1. Package with stock -> 422 /parts/0/stock.
    let mut with_stock = make_part(10, "stocked");
    with_stock.stock = Some(ManifestStock {
        on_hand: 5,
        location: Some("Bin 1".to_owned()),
    });
    let (bytes, _) = build_package_bytes("Stocked", vec![with_stock]);
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &bytes,
    );
    assert_eq!(resp.status, 422);
    assert_eq!(resp.json()["code"], "package_invalid");
    assert_eq!(resp.json()["details"]["pointer"], "/parts/0/stock");

    // 2. Package with PartSummary > 64 KiB -> 422 /parts/0.
    let mut huge_summary = make_part(11, "huge");
    // `make_part` already inserts `resistance`, so add 99 more (100 total) + 200 attachments + 200 mounting holes.
    for i in 0..99 {
        huge_summary
            .params
            .insert(format!("custom_param_{i:03}"), "v".repeat(190));
    }
    let blob_data = b"x".to_vec();
    let blob_hash = sha256_hex(&blob_data);
    for i in 0..200 {
        let id = format!("0193f1c0-0000-7000-8001-{i:012x}").parse().unwrap();
        huge_summary.attachments.push(ManifestAttachment {
            id,
            kind: AttachmentKind::Other,
            filename: format!("file_{i:03}_{}.bin", "a".repeat(100)),
            media_type: "application/octet-stream".to_owned(),
            size: 1,
            sha256: blob_hash.clone(),
            notes: String::new(),
        });
    }
    for i in 0..200 {
        huge_summary
            .dimensions
            .mounting_holes
            .push(buhin_core::model::MountingHole {
                x_mm: i as f64 + 0.123456,
                y_mm: i as f64 + 0.654321,
                diameter_mm: 3.2,
            });
    }
    let (bytes, _) = build_package_with_blobs(
        "HugeSummary",
        vec![huge_summary],
        BTreeMap::from([(blob_hash.clone(), blob_data.clone())]),
    );
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &bytes,
    );
    assert_eq!(resp.status, 422);
    assert_eq!(resp.json()["code"], "package_invalid");
    assert_eq!(resp.json()["details"]["pointer"], "/parts/0");

    // 3. Package that fails in the last blob -> 422, no row, no file, tmp/ empty.
    let mut bad_blob_part = make_part(12, "badblob");
    let ok_data = b"good-content".to_vec();
    let ok_hash = sha256_hex(&ok_data);
    let bad_data = b"expected-content".to_vec();
    let bad_hash = sha256_hex(&bad_data);
    bad_blob_part.attachments.push(ManifestAttachment {
        id: "0193f1c0-0000-7000-8002-000000000001".parse().unwrap(),
        kind: AttachmentKind::Other,
        filename: "first.bin".to_owned(),
        media_type: "application/octet-stream".to_owned(),
        size: ok_data.len() as u64,
        sha256: ok_hash.clone(),
        notes: String::new(),
    });
    bad_blob_part.attachments.push(ManifestAttachment {
        id: "0193f1c0-0000-7000-8002-000000000002".parse().unwrap(),
        kind: AttachmentKind::Other,
        filename: "last.bin".to_owned(),
        media_type: "application/octet-stream".to_owned(),
        size: bad_data.len() as u64,
        sha256: bad_hash.clone(),
        notes: String::new(),
    });
    // Build a valid archive then tamper with one byte of the last blob's data in the ZIP.
    let (mut tampered, _) = build_package_with_blobs(
        "BadBlob",
        vec![bad_blob_part],
        BTreeMap::from([
            (ok_hash.clone(), ok_data.clone()),
            (bad_hash.clone(), bad_data),
        ]),
    );
    let needle = format!("blobs/{bad_hash}");
    let header_pos = tampered
        .windows(needle.len())
        .position(|w| w == needle.as_bytes())
        .expect("local header for last blob not found");
    // Data immediately follows the filename in the local file header (no extra field).
    let data_pos = header_pos + needle.len();
    tampered[data_pos] ^= 0xff;
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &tampered,
    );
    assert_eq!(resp.status, 422);
    assert_eq!(resp.json()["code"], "package_invalid");
    assert_eq!(fs::read_dir(home.home().tmp()).unwrap().count(), 0);

    // 4. Too many parts (> max_package_parts=2) -> 413 max_package_parts.
    let (bytes, _) = build_package_bytes(
        "ThreeParts",
        vec![make_part(20, "a"), make_part(21, "b"), make_part(22, "c")],
    );
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &bytes,
    );
    assert_eq!(resp.status, 413);
    assert_eq!(resp.json()["code"], "package_invalid");
    assert_eq!(resp.json()["details"]["limit"], "max_package_parts");
    assert_eq!(resp.json()["details"]["max"], 2);

    // 5. Content-Length over max_package_bytes (1 MiB) -> 413 immediately without body.
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[
            ("Authorization", &alice_auth),
            ("Content-Type", PKG_CT),
            ("Content-Length", "2097152"),
        ],
        b"",
    );
    assert_eq!(resp.status, 413);
    assert_eq!(resp.json()["details"]["limit"], "max_package_bytes");

    // 5b. Streaming chunked upload exceeding max_package_bytes mid-stream -> 413 without storing full body.
    {
        let mut stream = TcpStream::connect(server.addr).unwrap();
        write!(
            stream,
            "POST /api/v1/packages HTTP/1.1\r\nHost: {}\r\nAuthorization: {alice_auth}\r\n\
             Content-Type: {PKG_CT}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            server.addr
        )
        .unwrap();
        let chunk = vec![b'A'; 128 * 1024];
        let header = format!("{:x}\r\n", chunk.len());
        // 9 * 128 KiB = 1152 KiB > 1 MiB.
        for _ in 0..9 {
            if stream.write_all(header.as_bytes()).is_err()
                || stream.write_all(&chunk).is_err()
                || stream.write_all(b"\r\n").is_err()
            {
                break;
            }
        }
        let _ = stream.write_all(b"0\r\n\r\n");
        let _ = stream.flush();
        let mut buf = Vec::new();
        let _ = stream.read_to_end(&mut buf);
        let text = String::from_utf8_lossy(&buf);
        assert!(text.starts_with("HTTP/1.1 413"), "{text}");
        assert!(text.contains("\"max_package_bytes\""), "{text}");
    }

    // 6. Small compressed file whose manifest unpacks past max_manifest_mib (1 MiB) -> 413 max_manifest_bytes.
    // 2 parts * ~600 KiB of repetitive text in extra/notes compresses to a few KiB.
    let mut big_p1 = make_part(30, "big1");
    let mut extra_map = serde_json::Map::new();
    extra_map.insert("pad".to_owned(), Value::String("a".repeat(60_000)));
    big_p1.extra = Extra::from(extra_map);
    // Actually each part's extra <= 64 KiB, description <= 10k, notes <= 10k, 100 offers * 10k notes = ~1 MiB!
    for o in 0..70 {
        big_p1.offers.push(buhin_core::package::ManifestOffer {
            id: format!("0193f1c0-0000-7000-8003-{o:012x}").parse().unwrap(),
            supplier: format!("S{o}"),
            sku: Some(format!("SKU{o}")),
            url: None,
            currency: "USD".parse().unwrap(),
            pack_qty: 1,
            moq: 1,
            prices: Vec::new(),
            notes: "n".repeat(9_500),
            checked_at: None,
        });
    }
    let mut big_p2 = big_p1.clone();
    big_p2.id = "0193f1c0-0000-7000-8000-000000000031".parse().unwrap();
    big_p2.mpn = Some("MPN-31".to_owned());
    for (o, offer) in big_p2.offers.iter_mut().enumerate() {
        offer.id = format!("0193f1c0-0000-7000-8004-{o:012x}").parse().unwrap();
    }
    let (big_zip, _) = build_package_bytes("BigManifest", vec![big_p1, big_p2]);
    assert!(
        big_zip.len() < 100 * 1024,
        "zip should be highly compressed"
    );
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &big_zip,
    );
    assert_eq!(resp.status, 413);
    assert_eq!(resp.json()["code"], "package_invalid");
    assert_eq!(resp.json()["details"]["limit"], "max_manifest_bytes");

    // 7. Account byte quota counts unpacked manifest bytes (`size + manifest_size`).
    // One part with ~650 KiB unpacked manifest compresses to ~10 KiB; first fits in 1 MiB, second hits quota.
    let make_compressible = |seed: u128| {
        let mut p = make_part(seed, &format!("comp-{seed}"));
        for o in 0..68 {
            p.offers.push(buhin_core::package::ManifestOffer {
                id: format!("0193f1c0-0000-7000-{:04x}-{o:012x}", 0x8010 + seed)
                    .parse()
                    .unwrap(),
                supplier: format!("S{o}"),
                sku: Some(format!("SKU{o}")),
                url: None,
                currency: "USD".parse().unwrap(),
                pack_qty: 1,
                moq: 1,
                prices: Vec::new(),
                notes: "z".repeat(9_500),
                checked_at: None,
            });
        }
        build_package_bytes(&format!("Comp-{seed}"), vec![p])
    };
    let (c1, _) = make_compressible(40);
    let (c2, _) = make_compressible(41);
    assert!(c1.len() < 50 * 1024 && c2.len() < 50 * 1024);
    let r1 = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &c1,
    );
    assert_eq!(r1.status, 201);
    let r2 = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &c2,
    );
    assert_eq!(r2.status, 409);
    assert_eq!(r2.json()["details"]["reason"], "quota");
    assert_eq!(r2.json()["details"]["limit"], "max_account_bytes");

    // 8. Stalled upload times out with 408 unavailable/timeout.
    let mut stream = TcpStream::connect(server.addr).unwrap();
    write!(
        stream,
        "POST /api/v1/packages HTTP/1.1\r\nHost: {}\r\nAuthorization: {alice_auth}\r\n\
         Content-Type: {PKG_CT}\r\nContent-Length: 100\r\nConnection: close\r\n\r\npartial",
        server.addr
    )
    .unwrap();
    stream.flush().unwrap();
    let mut buf = Vec::new();
    let _ = stream.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    assert!(text.starts_with("HTTP/1.1 408"), "{text}");
    assert!(text.contains("\"timeout\""), "{text}");

    server.stop();
    assert_eq!(fs::read_dir(home.home().tmp()).unwrap().count(), 0);
    assert_server_consistent(home.home());
}

#[test]
fn cli_package_commands_account_remove_and_startup_cleanup() {
    let home = TestServerHome::new();
    let (alice_pub, _, _) = setup_accounts(&home);
    let alice_auth = format!("Bearer {alice_pub}");

    let server = RunningServer::start_with_args(home.home(), |_| {});
    let (p1, d1) = build_package_bytes("Pack 1", vec![make_part(100, "p1")]);
    let (p2, d2) = build_package_bytes("Pack 2", vec![make_part(101, "p2")]);
    let (p3, d3) = build_package_bytes("Pack 3", vec![make_part(102, "p3")]);
    for bytes in [&p1, &p2, &p3] {
        let resp = send_http(
            server.addr,
            "POST",
            "/api/v1/packages",
            &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
            bytes,
        );
        assert_eq!(resp.status, 201);
    }

    // CLI package list & package remove work while server is running.
    let (code, listed) = run_cli(&home, &["package", "list", "alice"]);
    assert_eq!(code, 0);
    assert_eq!(listed["total"], 3);

    let (code, removed) = run_cli(&home, &["package", "remove", &d1]);
    assert_eq!(code, 0);
    assert_eq!(removed["digest"], d1);
    assert!(!home.home().package(&d1).unwrap().exists());

    // Account remove revokes tokens and withdraws remaining packages (d2, d3).
    // Simulate interrupted removal by marking account removed_at first, then running account remove.
    {
        let db = home.open_db();
        db.connection()
            .execute(
                "UPDATE accounts SET removed_at = '2026-12-24T10:00:00.000Z' WHERE name = 'alice'",
                [],
            )
            .unwrap();
    }
    let (code, rem) = run_cli(&home, &["account", "remove", "alice"]);
    assert_eq!(code, 0);
    assert_eq!(rem["name"], "alice");
    assert_eq!(rem["packages_withdrawn"], 2);
    assert!(!home.home().package(&d2).unwrap().exists());
    assert!(!home.home().package(&d3).unwrap().exists());

    // Repeating account remove is idempotent.
    let (code, rem2) = run_cli(&home, &["account", "remove", "alice"]);
    assert_eq!(code, 0);
    assert_eq!(rem2["packages_withdrawn"], 0);
    assert_eq!(rem2["removed_at"], rem["removed_at"]);

    // Removed account's token is rejected immediately, and its name cannot be reused.
    let resp = send_http(
        server.addr,
        "GET",
        "/api/v1/server",
        &[("Authorization", &alice_auth)],
        b"",
    );
    assert_eq!(resp.status, 401);
    let (code, err) = run_cli(&home, &["account", "add", "alice"]);
    assert_eq!(code, 4);
    assert_eq!(err["details"]["reason"], "unique_key");
    server.stop();

    // Start-up clean-up: stale tmp UUID (>24h), fresh tmp UUID, non-UUID tmp, orphan package file.
    let stale_tmp = home
        .home()
        .tmp()
        .join("0193f1c0-0000-7000-8000-000000000999");
    let f = File::create(&stale_tmp).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(25 * 60 * 60))
        .unwrap();
    drop(f);
    let fresh_tmp = home
        .home()
        .tmp()
        .join("0193f1c0-0000-7000-8000-000000000998");
    fs::write(&fresh_tmp, b"fresh").unwrap();
    let other_tmp = home.home().tmp().join("keep-me.txt");
    fs::write(&other_tmp, b"keep").unwrap();
    let orphan_dir = home.home().packages().join("ff");
    fs::create_dir_all(&orphan_dir).unwrap();
    let orphan_file = orphan_dir.join(format!("{}.buhin", "ff".repeat(32)));
    fs::write(&orphan_file, b"orphan").unwrap();

    let server = RunningServer::start_with_args(home.home(), |_| {});
    assert!(!stale_tmp.exists(), "stale UUID temp file should be swept");
    assert!(fresh_tmp.exists(), "fresh UUID temp file should stay");
    assert!(other_tmp.exists(), "non-UUID temp file should stay");
    assert!(!orphan_file.exists(), "orphan package file should be swept");
    server.stop();

    assert_server_consistent(home.home());
}

#[test]
fn startup_logs_missing_file_for_visible_package_without_withdrawing() {
    let home = TestServerHome::new();
    let (alice_pub, _, _) = setup_accounts(&home);
    let alice_auth = format!("Bearer {alice_pub}");

    let server = RunningServer::start_with_args(home.home(), |_| {});
    let (bytes, digest) = build_package_bytes("Pack M", vec![make_part(200, "pm")]);
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &bytes,
    );
    assert_eq!(resp.status, 201);
    server.stop();

    // Remove the file on disk (simulating a wrong mount or partial restore).
    fs::remove_file(home.home().package(&digest).unwrap()).unwrap();

    // Server still starts and logs the missing file without withdrawing the row.
    let server = RunningServer::start_with_args(home.home(), |_| {});
    let logs = server.captured_logs();
    assert!(
        logs.contains(&digest) && logs.contains("missing"),
        "expected missing-file warning in logs: {logs}"
    );
    let (code, listed) = run_cli(&home, &["package", "list", "alice"]);
    assert_eq!(code, 0);
    assert_eq!(listed["items"][0]["digest"], digest);
    assert!(listed["items"][0].get("withdrawn_at").is_none());
    server.stop();
}

#[test]
fn concurrent_publishes_quotas_withdraw_races_and_permits() {
    let home = TestServerHome::new();
    let (alice_pub, _, bob_pub) = setup_accounts(&home);
    let server = RunningServer::start_with_args(home.home(), |args| {
        args.max_account_packages = 4;
        args.max_uploads = 8;
        args.rate_per_address = 500;
        args.rate_per_token = 500;
    });

    // 1. Parallel publication of the same digest by 1 account and by 2 accounts.
    let (same_bytes, same_digest) = build_package_bytes("Shared", vec![make_part(300, "shared")]);
    let same_bytes = Arc::new(same_bytes);
    let barrier = Arc::new(Barrier::new(6));
    let handles: Vec<_> = (0..6)
        .map(|i| {
            let addr = server.addr;
            let bytes = Arc::clone(&same_bytes);
            let auth = format!("Bearer {}", if i < 3 { &alice_pub } else { &bob_pub });
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                barrier.wait();
                let resp = send_http(
                    addr,
                    "POST",
                    "/api/v1/packages",
                    &[("Authorization", &auth), ("Content-Type", PKG_CT)],
                    &bytes,
                );
                (resp.status, resp.json())
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let created_count = results
        .iter()
        .filter(|(s, j)| *s == 201 && j["created"] == true)
        .count();
    let reused_count = results
        .iter()
        .filter(|(s, j)| *s == 200 && j["created"] == false)
        .count();
    assert_eq!(created_count, 1, "{results:?}");
    assert_eq!(reused_count, 5, "{results:?}");
    let publisher = results[0].1["publisher"].as_str().unwrap().to_owned();
    for (_, j) in &results {
        assert_eq!(j["publisher"], publisher);
    }

    // 2. Parallel publication of different packages up to bob's quota (max_account_packages=4).
    // Bob currently has 0 or 1 depending on who won #1; give bob a fresh account `carol` with 0.
    let carol_pub = {
        let db = home.open_db();
        accounts::add_account(&db, "carol").unwrap();
        accounts::add_token(&db, "carol", Scope::Publish)
            .unwrap()
            .token
    };
    let barrier = Arc::new(Barrier::new(7));
    let handles: Vec<_> = (0..7)
        .map(|i| {
            let addr = server.addr;
            let auth = format!("Bearer {carol_pub}");
            let (bytes, _) =
                build_package_bytes(&format!("Carol {i}"), vec![make_part(400 + i, "c")]);
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                barrier.wait();
                send_http(
                    addr,
                    "POST",
                    "/api/v1/packages",
                    &[("Authorization", &auth), ("Content-Type", PKG_CT)],
                    &bytes,
                )
                .status
            })
        })
        .collect();
    let statuses: Vec<u16> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(
        statuses.iter().filter(|&&s| s == 201).count(),
        4,
        "{statuses:?}"
    );
    assert_eq!(
        statuses.iter().filter(|&&s| s == 409).count(),
        3,
        "{statuses:?}"
    );

    // 3. Repeated publish and withdraw of the visible digest at the same time.
    let owner_token = if publisher == "alice" {
        &alice_pub
    } else {
        &bob_pub
    };
    let barrier = Arc::new(Barrier::new(6));
    let handles: Vec<_> = (0..6)
        .map(|i| {
            let addr = server.addr;
            let auth = format!("Bearer {owner_token}");
            let bytes = Arc::clone(&same_bytes);
            let digest = same_digest.clone();
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                barrier.wait();
                if i % 2 == 0 {
                    let resp = send_http(
                        addr,
                        "POST",
                        "/api/v1/packages",
                        &[("Authorization", &auth), ("Content-Type", PKG_CT)],
                        &bytes,
                    );
                    assert!(
                        resp.status == 200 || resp.status == 409,
                        "unexpected publish status during withdraw race: {} {:?}",
                        resp.status,
                        resp.json()
                    );
                    if resp.status == 200 {
                        assert_eq!(resp.json()["created"], false);
                    } else {
                        assert_eq!(resp.json()["details"]["reason"], "archived");
                    }
                    None
                } else {
                    let resp = send_http(
                        addr,
                        "DELETE",
                        &format!("/api/v1/packages/{digest}"),
                        &[("Authorization", &auth)],
                        b"",
                    );
                    assert_eq!(resp.status, 200);
                    Some(resp.json()["withdrawn_at"].as_str().unwrap().to_owned())
                }
            })
        })
        .collect();
    let withdrawn_times: Vec<String> = handles
        .into_iter()
        .filter_map(|h| h.join().unwrap())
        .collect();
    assert_eq!(withdrawn_times.len(), 3);
    assert!(withdrawn_times.iter().all(|t| t == &withdrawn_times[0]));
    assert!(!home.home().package(&same_digest).unwrap().exists());

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn upload_permit_exhaustion_and_disconnect_release() {
    let home = TestServerHome::new();
    let (alice_pub, _, _) = setup_accounts(&home);
    let alice_auth = format!("Bearer {alice_pub}");

    let server = RunningServer::start_with_args(home.home(), |args| {
        args.max_uploads = 1;
    });

    // Hold the single upload permit open; hyper sends `100 Continue` only when `receive_upload`
    // first polls the body, which happens strictly after the permit is acquired.
    let mut stalled = TcpStream::connect(server.addr).unwrap();
    write!(
        stalled,
        "POST /api/v1/packages HTTP/1.1\r\nHost: {}\r\nAuthorization: {alice_auth}\r\n\
         Content-Type: {PKG_CT}\r\nExpect: 100-continue\r\nContent-Length: 1000\r\n\r\n",
        server.addr
    )
    .unwrap();
    stalled.flush().unwrap();
    let mut cont = [0u8; 25];
    stalled.read_exact(&mut cont).unwrap();
    assert_eq!(&cont, b"HTTP/1.1 100 Continue\r\n\r\n");

    // Permit is guaranteed held now: a competing upload gets 503 busy immediately.
    let (pkg, _) = build_package_bytes("After", vec![make_part(500, "after")]);
    let resp = send_http(
        server.addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
        &pkg,
    );
    assert_eq!(resp.status, 503);
    assert_eq!(resp.json()["code"], "unavailable");
    assert_eq!(resp.json()["details"]["reason"], "busy");
    assert_eq!(resp.header("retry-after"), Some("5"));

    // Disconnect the stalled client; permit must be returned so the next upload succeeds.
    drop(stalled);
    let mut succeeded = false;
    for _ in 0..80 {
        let resp = send_http(
            server.addr,
            "POST",
            "/api/v1/packages",
            &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
            &pkg,
        );
        if resp.status == 201 {
            succeeded = true;
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(
        succeeded,
        "upload permit was not released after client disconnect"
    );

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn publish_racing_with_account_remove_leaves_nothing_visible() {
    let home = TestServerHome::new();
    let (alice_pub, _, _) = setup_accounts(&home);
    let server = RunningServer::start_with_args(home.home(), |args| {
        args.rate_per_address = 500;
        args.rate_per_token = 500;
    });

    let addr = server.addr;
    let auth = format!("Bearer {alice_pub}");
    let publisher = thread::spawn(move || {
        for i in 0..10 {
            let (bytes, _) =
                build_package_bytes(&format!("Race {i}"), vec![make_part(600 + i, "r")]);
            let resp = send_http(
                addr,
                "POST",
                "/api/v1/packages",
                &[("Authorization", &auth), ("Content-Type", PKG_CT)],
                &bytes,
            );
            if resp.status == 401 {
                break;
            }
        }
    });

    thread::sleep(Duration::from_millis(30));
    let (code, _) = run_cli(&home, &["account", "remove", "alice"]);
    assert_eq!(code, 0);
    publisher.join().unwrap();

    // After account remove returned, nothing of alice may be visible.
    let (code, listed) = run_cli(&home, &["package", "list", "alice"]);
    assert_eq!(code, 0);
    for item in listed["items"].as_array().unwrap() {
        assert!(
            item.get("withdrawn_at").is_some(),
            "package remained visible after account remove: {item}"
        );
    }

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn server_killed_mid_publishes_recovers_cleanly_on_restart() {
    let home = TestServerHome::new();
    let (alice_pub, _, _) = setup_accounts(&home);
    let alice_auth = format!("Bearer {alice_pub}");

    // Reserve an ephemeral port, drop listener, and spawn the real `buhin-server serve` binary.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let addr: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();

    let mut child = Command::new(bin())
        .arg("--home")
        .arg(home.home().root())
        .args(["serve", "--bind", &addr.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    // Wait for server to listen.
    let mut up = false;
    for _ in 0..80 {
        if TcpStream::connect(addr).is_ok() {
            up = true;
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(up, "buhin-server child did not bind in time");

    // Publish 3 packages and remember acknowledged digests.
    let mut acked = Vec::new();
    for i in 0..3 {
        let (bytes, digest) =
            build_package_bytes(&format!("Kill {i}"), vec![make_part(700 + i, "k")]);
        let resp = send_http(
            addr,
            "POST",
            "/api/v1/packages",
            &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
            &bytes,
        );
        assert_eq!(resp.status, 201);
        acked.push(digest);
    }

    // Start a concurrent stream of publishes and kill the server mid-flight.
    let worker = thread::spawn(move || {
        for i in 3..20 {
            let (bytes, _) =
                build_package_bytes(&format!("Kill {i}"), vec![make_part(700 + i, "k")]);
            if TcpStream::connect(addr).is_err() {
                break;
            }
            let _ = std::panic::catch_unwind(|| {
                send_http(
                    addr,
                    "POST",
                    "/api/v1/packages",
                    &[("Authorization", &alice_auth), ("Content-Type", PKG_CT)],
                    &bytes,
                )
            });
        }
    });
    thread::sleep(Duration::from_millis(40));
    let _ = child.kill();
    let _ = child.wait();
    let _ = worker.join();

    // Restarting runs start-up clean-up; every acknowledged package is present and store is consistent.
    let restarted = RunningServer::start_with_args(home.home(), |_| {});
    let (code, listed) = run_cli(&home, &["package", "list", "alice"]);
    assert_eq!(code, 0);
    let visible_digests: Vec<&str> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item.get("withdrawn_at").is_none())
        .map(|item| item["digest"].as_str().unwrap())
        .collect();
    for digest in &acked {
        assert!(
            visible_digests.contains(&digest.as_str()),
            "acknowledged package {digest} lost after kill"
        );
    }
    restarted.stop();
    assert_server_consistent(home.home());
}

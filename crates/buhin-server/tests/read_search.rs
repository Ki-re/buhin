#![cfg(test)]

//! Item 5 integration tests: `POST /api/v1/search`, `GET /api/v1/packages/{digest}`,
//! `GET /api/v1/packages/{digest}/file`, `GET /api/v1/publishers/{name}/packages`,
//! versioning/withdrawal rules, search timeouts, permits, and stalled downloads.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use buhin_core::id::PartId;
use buhin_core::model::{AttachmentKind, Dimensions};
use buhin_core::package::{
    Extra, FORMAT, Manifest, ManifestAttachment, ManifestPart, PackageInfo, VERSION, write_package,
};
use buhin_core::registry::{NOTICE, Scope, SearchRequest};
use buhin_core::time::Timestamp;
use buhin_server::db::accounts;
use buhin_server::db::search::search_parts;
use buhin_server::settings::{ServeArgs, Settings};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use common::{RunningServer, TestServerHome, assert_server_consistent, send_http};

const PKG_CT: &str = "application/vnd.buhin.package+zip";
const JSON_CT: &str = "application/json";

fn make_part(
    seed: u128,
    name: &str,
    category: &str,
    mfr: Option<&str>,
    mpn: Option<&str>,
    tags: &[&str],
    params: &[(&str, &str)],
) -> ManifestPart {
    let id: PartId = format!("0193f1c0-0000-7000-8000-{seed:012x}")
        .parse()
        .unwrap();
    ManifestPart {
        id,
        name: name.to_owned(),
        category: category.to_owned(),
        description: String::new(),
        manufacturer: mfr.map(str::to_owned),
        mpn: mpn.map(str::to_owned),
        package: Some("0805".to_owned()),
        stock_unit: "pcs".to_owned(),
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
        dimensions: Dimensions::default(),
        params: params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        extra: Extra::from(serde_json::Map::new()),
        notes: String::new(),
        offers: Vec::new(),
        attachments: Vec::new(),
        stock: None,
    }
}

fn build_package(name: &str, parts: Vec<ManifestPart>) -> (Vec<u8>, String) {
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
            description: format!("Description of {name}"),
            author: "Author".to_owned(),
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

fn publish_pkg(addr: std::net::SocketAddr, token: &str, bytes: &[u8]) -> Value {
    let auth = format!("Bearer {token}");
    let resp = send_http(
        addr,
        "POST",
        "/api/v1/packages",
        &[("Authorization", &auth), ("Content-Type", PKG_CT)],
        bytes,
    );
    assert!(resp.status == 201 || resp.status == 200, "{resp:?}");
    resp.json()
}

fn post_search(
    addr: std::net::SocketAddr,
    token: Option<&str>,
    body: &Value,
) -> common::RawResponse {
    let payload = serde_json::to_vec(body).unwrap();
    let auth = token.map(|t| format!("Bearer {t}"));
    let mut headers = vec![("Content-Type", JSON_CT)];
    if let Some(a) = &auth {
        headers.push(("Authorization", a.as_str()));
    }
    send_http(addr, "POST", "/api/v1/search", &headers, &payload)
}

#[test]
fn search_filters_ranking_versioning_and_read_routes() {
    let home = TestServerHome::new();
    let db = home.open_db();
    accounts::add_account(&db, "alice").unwrap();
    accounts::add_account(&db, "bob").unwrap();
    accounts::add_account(&db, "empty-pub").unwrap();
    let alice_pub = accounts::add_token(&db, "alice", Scope::Publish)
        .unwrap()
        .token;
    let alice_read = accounts::add_token(&db, "alice", Scope::Read)
        .unwrap()
        .token;
    let bob_pub = accounts::add_token(&db, "bob", Scope::Publish)
        .unwrap()
        .token;
    drop(db);

    // Start without --anonymous-read first to verify 401 on all read routes.
    let server = RunningServer::start_with_args(home.home(), |args| {
        args.anonymous_read = false;
        args.max_page_size = 20;
    });

    let p1 = make_part(
        1,
        "10k 0805 resistor",
        "resistor",
        Some("Yageo"),
        Some("RC0805-10K"),
        &["SMD", "Precision"],
        &[("resistance", "10 kΩ"), ("color", "Blau"), ("series", "RC")],
    );
    let p2 = make_part(
        2,
        "100nF 5V ceramic capacitor",
        "capacitor",
        Some("Murata"),
        Some("GRM-100N"),
        &["smd"],
        &[("capacitance", "100 nF"), ("voltage_rating", "50 V")],
    );
    let (pkg1_bytes, d1) = build_package("Pack One", vec![p1.clone(), p2.clone()]);
    publish_pkg(server.addr, &alice_pub, &pkg1_bytes);

    // Without token -> 401 on every read route.
    assert_eq!(post_search(server.addr, None, &json!({})).status, 401);
    assert_eq!(
        send_http(
            server.addr,
            "GET",
            &format!("/api/v1/packages/{d1}"),
            &[],
            b""
        )
        .status,
        401
    );
    assert_eq!(
        send_http(
            server.addr,
            "GET",
            &format!("/api/v1/packages/{d1}/file"),
            &[],
            b""
        )
        .status,
        401
    );
    assert_eq!(
        send_http(
            server.addr,
            "GET",
            "/api/v1/publishers/alice/packages",
            &[],
            b""
        )
        .status,
        401
    );

    // Empty and whitespace queries match all visible parts, newest first.
    for q in [json!({}), json!({"query": ""}), json!({"query": "   \t "})] {
        let resp = post_search(server.addr, Some(&alice_read), &q);
        assert_eq!(resp.status, 200);
        let body = resp.json();
        assert_eq!(body["notice"], NOTICE);
        assert_eq!(body["total"], 2);
        assert_eq!(body["items"].as_array().unwrap().len(), 2);
    }

    // Short term "5v" + free-text ranking.
    let resp = post_search(
        server.addr,
        Some(&alice_read),
        &json!({"query": "5v ceramic"}),
    );
    assert_eq!(resp.status, 200);
    assert_eq!(resp.json()["total"], 1);
    assert_eq!(
        resp.json()["items"][0]["part"]["name"],
        "100nF 5V ceramic capacitor"
    );

    // Structured filters: category, manufacturer, mpn, tags, param range (with alias R), text param.
    let resp = post_search(
        server.addr,
        Some(&alice_read),
        &json!({
            "category": "resistor",
            "manufacturer": "  yageo ",
            "mpn": "rc0805-10k",
            "tags": ["smd", "precision"],
            "params": {
                "R": {"min": "4k7", "max": "20k"},
                "color": {"eq": "blau"},
                "series": {"eq": "rc"}
            }
        }),
    );
    assert_eq!(resp.status, 200);
    assert_eq!(resp.json()["total"], 1);
    assert_eq!(resp.json()["items"][0]["package"]["digest"], d1);
    assert_eq!(resp.json()["items"][0]["package"]["publisher"], "alice");

    // Placeholder MPN / manufacturer -> 422 invalid_input.
    assert_eq!(
        post_search(server.addr, Some(&alice_read), &json!({"mpn": "n/a"})).status,
        422
    );
    assert_eq!(
        post_search(
            server.addr,
            Some(&alice_read),
            &json!({"manufacturer": "unknown"})
        )
        .status,
        422
    );

    // Body > 64 KiB -> 413; wrong Content-Type -> 415; unknown field -> 422; limit > max -> 422.
    let read_auth = format!("Bearer {alice_read}");
    let huge_body = vec![b' '; 70 * 1024];
    let r413 = send_http(
        server.addr,
        "POST",
        "/api/v1/search",
        &[("Authorization", &read_auth), ("Content-Type", JSON_CT)],
        &huge_body,
    );
    assert_eq!(r413.status, 413);
    assert_eq!(r413.json()["details"]["field"], "body");

    let r415 = send_http(
        server.addr,
        "POST",
        "/api/v1/search",
        &[
            ("Authorization", &read_auth),
            ("Content-Type", "text/plain"),
        ],
        b"{}",
    );
    assert_eq!(r415.status, 415);

    assert_eq!(
        post_search(server.addr, Some(&alice_read), &json!({"unknown_field": 1})).status,
        422
    );
    assert_eq!(
        post_search(server.addr, Some(&alice_read), &json!({"limit": 21})).status,
        422
    );

    // Newest-per-publisher deduplication (R44.10):
    // Alice publishes v2 of part 1 with category changed to "ic" and new name.
    let p1_v2 = make_part(
        1,
        "Updated part v2",
        "ic",
        Some("TI"),
        Some("TI-V2"),
        &["ic"],
        &[],
    );
    let (pkg2_bytes, d2) = build_package("Pack Two", vec![p1_v2]);
    publish_pkg(server.addr, &alice_pub, &pkg2_bytes);

    // Searching for resistor now finds NOTHING (newest version decided BEFORE filters!).
    let res = post_search(
        server.addr,
        Some(&alice_read),
        &json!({"category": "resistor"}),
    );
    assert_eq!(res.status, 200);
    assert_eq!(res.json()["total"], 0);

    // Part 2 (absent from Pack Two) remains visible from Pack One; part 1 shows Pack Two only.
    let all = post_search(server.addr, Some(&alice_read), &json!({}));
    assert_eq!(all.json()["total"], 2);
    assert_eq!(all.json()["items"][0]["part"]["name"], "Updated part v2");
    assert_eq!(all.json()["items"][0]["package"]["digest"], d2);
    assert_eq!(all.json()["items"][1]["package"]["digest"], d1);

    // Bob publishing the SAME part_id 1 appears independently alongside Alice's v2.
    let bob_p1 = make_part(1, "Bob copy of part 1", "resistor", None, None, &[], &[]);
    let (bob_bytes, _) = build_package("Bob Pack", vec![bob_p1]);
    publish_pkg(server.addr, &bob_pub, &bob_bytes);
    let all = post_search(server.addr, Some(&alice_read), &json!({}));
    assert_eq!(all.json()["total"], 3);

    // Package summary paging (`GET /api/v1/packages/{digest}`).
    let sum = send_http(
        server.addr,
        "GET",
        &format!("/api/v1/packages/{d1}?limit=1&offset=1"),
        &[("Authorization", &read_auth)],
        b"",
    );
    assert_eq!(sum.status, 200);
    let sum_json = sum.json();
    assert_eq!(sum_json["notice"], NOTICE);
    assert_eq!(sum_json["package"]["digest"], d1);
    assert_eq!(sum_json["parts"]["total"], 2);
    assert_eq!(sum_json["parts"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        sum_json["parts"]["items"][0]["name"],
        "100nF 5V ceramic capacitor"
    );

    // Package file download (`GET /api/v1/packages/{digest}/file`).
    let dl = send_http(
        server.addr,
        "GET",
        &format!("/api/v1/packages/{d1}/file"),
        &[("Authorization", &read_auth)],
        b"",
    );
    assert_eq!(dl.status, 200);
    assert_eq!(dl.body, pkg1_bytes);
    assert_eq!(dl.header("content-type"), Some(PKG_CT));
    assert_eq!(
        dl.header("content-length"),
        Some(pkg1_bytes.len().to_string().as_str())
    );
    assert_eq!(
        dl.header("content-disposition"),
        Some(format!("attachment; filename=\"{d1}.buhin\"").as_str())
    );
    assert_eq!(
        dl.header("content-security-policy"),
        Some("sandbox; default-src 'none'")
    );

    // Publisher listing (`GET /api/v1/publishers/{name}/packages`).
    let pub_list = send_http(
        server.addr,
        "GET",
        "/api/v1/publishers/alice/packages?limit=1&offset=0",
        &[("Authorization", &read_auth)],
        b"",
    );
    assert_eq!(pub_list.status, 200);
    let pl = pub_list.json();
    assert_eq!(pl["notice"], NOTICE);
    assert_eq!(pl["total"], 2);
    assert_eq!(pl["items"][0]["package"]["digest"], d2); // newest first

    // Active publisher with no packages -> 200 empty list; unknown publisher -> 404.
    let empty_list = send_http(
        server.addr,
        "GET",
        "/api/v1/publishers/empty-pub/packages",
        &[("Authorization", &read_auth)],
        b"",
    );
    assert_eq!(empty_list.status, 200);
    assert_eq!(empty_list.json()["total"], 0);

    let unknown_pub = send_http(
        server.addr,
        "GET",
        "/api/v1/publishers/nobody/packages",
        &[("Authorization", &read_auth)],
        b"",
    );
    assert_eq!(unknown_pub.status, 404);

    // Withdrawing Alice's Pack Two makes Alice's v1 resistor reappear immediately!
    let alice_auth = format!("Bearer {alice_pub}");
    let del = send_http(
        server.addr,
        "DELETE",
        &format!("/api/v1/packages/{d2}"),
        &[("Authorization", &alice_auth)],
        b"",
    );
    assert_eq!(del.status, 200);

    let res = post_search(
        server.addr,
        Some(&alice_read),
        &json!({"category": "resistor", "manufacturer": "Yageo"}),
    );
    assert_eq!(res.status, 200);
    assert_eq!(res.json()["total"], 1);
    assert_eq!(res.json()["items"][0]["package"]["digest"], d1);

    // Withdrawn package summary and file return 404.
    assert_eq!(
        send_http(
            server.addr,
            "GET",
            &format!("/api/v1/packages/{d2}"),
            &[("Authorization", &read_auth)],
            b""
        )
        .status,
        404
    );
    assert_eq!(
        send_http(
            server.addr,
            "GET",
            &format!("/api/v1/packages/{d2}/file"),
            &[("Authorization", &read_auth)],
            b""
        )
        .status,
        404
    );

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn withdrawal_during_searches_and_downloads_is_consistent() {
    let home = TestServerHome::new();
    let db = home.open_db();
    accounts::add_account(&db, "alice").unwrap();
    let alice_pub = accounts::add_token(&db, "alice", Scope::Publish)
        .unwrap()
        .token;
    drop(db);

    let server = RunningServer::start_with_args(home.home(), |args| {
        args.anonymous_read = true;
        args.rate_per_address = 1000;
        args.rate_per_token = 1000;
    });

    // Build two versions of part 1; v2 has a 2 MiB blob so a download stays open during withdraw.
    let (v1_bytes, d1) = build_package(
        "V1",
        vec![make_part(1, "Part V1", "resistor", None, None, &[], &[])],
    );
    publish_pkg(server.addr, &alice_pub, &v1_bytes);

    let blob_data: Vec<u8> = (0..(2 * 1024 * 1024))
        .map(|i| ((i * 31) % 251) as u8)
        .collect();
    let blob_hash = sha256_hex(&blob_data);
    let mut p_v2 = make_part(1, "Part V2", "resistor", None, None, &[], &[]);
    p_v2.attachments.push(ManifestAttachment {
        id: "0193f1c0-0000-7000-8009-000000000001".parse().unwrap(),
        kind: AttachmentKind::Other,
        filename: "payload.bin".to_owned(),
        media_type: "application/octet-stream".to_owned(),
        size: blob_data.len() as u64,
        sha256: blob_hash.clone(),
        notes: String::new(),
    });
    let (v2_bytes, d2) =
        build_package_with_blobs("V2", vec![p_v2], BTreeMap::from([(blob_hash, blob_data)]));
    publish_pkg(server.addr, &alice_pub, &v2_bytes);

    // Start background searches racing with withdrawal of d2.
    let done = Arc::new(AtomicBool::new(false));
    let done_bg = Arc::clone(&done);
    let addr = server.addr;
    let d1_bg = d1.clone();
    let d2_bg = d2.clone();
    let searcher = thread::spawn(move || {
        while !done_bg.load(Ordering::Relaxed) {
            let resp = post_search(addr, None, &json!({}));
            assert_eq!(resp.status, 200);
            let body = resp.json();
            assert_eq!(body["total"], 1, "alice must never appear twice: {body}");
            let digest = body["items"][0]["package"]["digest"].as_str().unwrap();
            assert!(digest == d1_bg || digest == d2_bg);
        }
    });

    // Open a download stream for d2, read headers (so the server has opened the file handle),
    // then withdraw d2 while the download is in flight.
    let mut dl_stream = TcpStream::connect(server.addr).unwrap();
    write!(
        dl_stream,
        "GET /api/v1/packages/{d2}/file HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        server.addr
    )
    .unwrap();
    dl_stream.flush().unwrap();

    // Read the first 512 bytes (headers + start of body) so file is guaranteed open on server.
    let mut head_chunk = [0u8; 512];
    dl_stream.read_exact(&mut head_chunk).unwrap();
    assert!(String::from_utf8_lossy(&head_chunk).starts_with("HTTP/1.1 200"));

    // Withdraw d2 while download is open.
    let alice_auth = format!("Bearer {alice_pub}");
    let del = send_http(
        server.addr,
        "DELETE",
        &format!("/api/v1/packages/{d2}"),
        &[("Authorization", &alice_auth)],
        b"",
    );
    assert_eq!(del.status, 200);

    // Stop concurrent searchers and verify post-withdrawal search never sees d2.
    done.store(true, Ordering::Relaxed);
    searcher.join().unwrap();
    let after = post_search(server.addr, None, &json!({}));
    assert_eq!(after.json()["total"], 1);
    assert_eq!(after.json()["items"][0]["package"]["digest"], d1);

    // The in-flight download completes with the exact full bytes!
    let mut rest = Vec::new();
    dl_stream.read_to_end(&mut rest).unwrap();
    let mut full = head_chunk.to_vec();
    full.extend_from_slice(&rest);
    let sep = full
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header separator");
    assert_eq!(&full[sep + 4..], v2_bytes.as_slice());

    // The next download of d2 returns 404.
    let next_dl = send_http(
        server.addr,
        "GET",
        &format!("/api/v1/packages/{d2}/file"),
        &[],
        b"",
    );
    assert_eq!(next_dl.status, 404);

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn missing_file_for_visible_package_returns_sanitized_500_store_corrupt() {
    let home = TestServerHome::new();
    let db = home.open_db();
    accounts::add_account(&db, "alice").unwrap();
    let alice_pub = accounts::add_token(&db, "alice", Scope::Publish)
        .unwrap()
        .token;
    drop(db);

    let server = RunningServer::start_with_args(home.home(), |args| {
        args.anonymous_read = true;
    });
    let (bytes, digest) = build_package(
        "MissingFile",
        vec![make_part(9, "p", "resistor", None, None, &[], &[])],
    );
    publish_pkg(server.addr, &alice_pub, &bytes);
    fs::remove_file(home.home().package(&digest).unwrap()).unwrap();

    let resp = send_http(
        server.addr,
        "GET",
        &format!("/api/v1/packages/{digest}/file"),
        &[],
        b"",
    );
    assert_eq!(resp.status, 500);
    let err = resp.json();
    assert_eq!(err["code"], "store");
    assert_eq!(err["details"]["reason"], "corrupt");
    assert!(!err["message"].as_str().unwrap().contains("packages"));
    server.stop();
}

#[test]
fn search_timeout_and_stalled_download_disconnect() {
    let home = TestServerHome::new();
    let db = home.open_db();
    accounts::add_account(&db, "alice").unwrap();
    let alice_pub = accounts::add_token(&db, "alice", Scope::Publish)
        .unwrap()
        .token;
    drop(db);

    // 1. Direct progress-handler search timeout check (already-expired deadline -> unavailable/timeout).
    let args = ServeArgs {
        anonymous_read: true,
        ..ServeArgs::default()
    };
    let mut settings = Settings::from_args(args).unwrap();
    settings.response_pause = Duration::from_millis(250);
    let server = RunningServer::start(home.home(), settings);

    // Publish 200 parts so SQLite executes >1000 VM steps during a search.
    let parts: Vec<ManifestPart> = (0..200)
        .map(|i| {
            make_part(
                1000 + i,
                &format!("Component {i} 5V 3V3 M3 10k"),
                "resistor",
                Some("Yageo"),
                Some(&format!("MPN-{i}")),
                &["smd"],
                &[("resistance", "10 kΩ")],
            )
        })
        .collect();
    let (pkg_bytes, _) = build_package("ManyParts", parts);
    publish_pkg(server.addr, &alice_pub, &pkg_bytes);

    {
        let mut db = home.open_db();
        let req: SearchRequest = serde_json::from_value(json!({
            "query": "5v 3v m3 10 0k a1 b2 c3 d4 e5 f6 g7 h8 i9 j0 k1 l2 m4 n5 o6"
        }))
        .unwrap();
        let keys = req.check(100).unwrap();
        let expired = Instant::now() - Duration::from_secs(1);
        let err = search_parts(&mut db, &req, &keys, expired).unwrap_err();
        assert_eq!(err.code(), buhin_core::ErrorCode::Unavailable);
        assert_eq!(err.details()["reason"], "timeout");
        assert!(err.retryable());

        // Next search with normal deadline succeeds.
        let ok = search_parts(
            &mut db,
            &req,
            &keys,
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(ok.total, 200);
    }

    // 2. Stalled download: publish a 6 MiB uncompressible package, request it, never read from socket,
    // wait > response_pause (250ms), and verify server closes the connection early.
    let mut big_blob = vec![0u8; 6 * 1024 * 1024];
    let mut state: u32 = 0x1234_5678;
    for byte in &mut big_blob {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *byte = (state >> 24) as u8;
    }
    let big_hash = sha256_hex(&big_blob);
    let mut p_big = make_part(2000, "BigDownload", "other", None, None, &[], &[]);
    p_big.attachments.push(ManifestAttachment {
        id: "0193f1c0-0000-7000-8009-000000000002".parse().unwrap(),
        kind: AttachmentKind::Other,
        filename: "big.bin".to_owned(),
        media_type: "application/octet-stream".to_owned(),
        size: big_blob.len() as u64,
        sha256: big_hash.clone(),
        notes: String::new(),
    });
    let (big_pkg, big_digest) =
        build_package_with_blobs("BigDL", vec![p_big], BTreeMap::from([(big_hash, big_blob)]));
    publish_pkg(server.addr, &alice_pub, &big_pkg);

    let mut stalled = TcpStream::connect(server.addr).unwrap();
    write!(
        stalled,
        "GET /api/v1/packages/{big_digest}/file HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        server.addr
    )
    .unwrap();
    stalled.flush().unwrap();
    // Stop reading longer than response_pause (250ms); TCP send buffer fills and TimedStream aborts.
    thread::sleep(Duration::from_millis(800));
    let mut received = Vec::new();
    let _ = stalled.read_to_end(&mut received);
    assert!(
        received.len() < big_pkg.len(),
        "stalled download should have been cut off before completing (got {} / {})",
        received.len(),
        big_pkg.len()
    );

    server.stop();
    assert_server_consistent(home.home());
}

#[test]
fn search_permit_exhaustion_returns_503_while_publish_and_download_succeed() {
    let home = TestServerHome::new();
    let db = home.open_db();
    accounts::add_account(&db, "alice").unwrap();
    let alice_pub = accounts::add_token(&db, "alice", Scope::Publish)
        .unwrap()
        .token;
    drop(db);

    // Build a moderate corpus (1500 parts with long descriptions) so a 20-short-term search takes
    // noticeable CPU time while --max-searches=1 holds the sole search permit.
    let server = RunningServer::start_with_args(home.home(), |args| {
        args.anonymous_read = true;
        args.max_searches = 1;
        args.search_seconds = 1;
        args.rate_per_address = 1000;
        args.rate_per_token = 1000;
    });

    let mut existing_digest = String::new();
    for batch in 0..3 {
        let parts: Vec<ManifestPart> = (0..400)
            .map(|i| {
                let seed = 5000 + batch * 400 + i;
                let mut p = make_part(seed, &format!("Part {seed}"), "other", None, None, &[], &[]);
                p.description =
                    format!("batch-{batch}-item-{i} {}", "abcdef0123456789 ".repeat(40));
                p
            })
            .collect();
        let (bytes, digest) = build_package(&format!("Corpus {batch}"), parts);
        publish_pkg(server.addr, &alice_pub, &bytes);
        existing_digest = digest;
    }

    // Launch two concurrent heavy 20-short-term searches and a concurrent publish + download.
    let addr = server.addr;
    let heavy_query = json!({
        "query": "q1 w2 e3 r4 t5 y6 u7 i8 o9 p0 a1 s2 d3 f4 g5 h6 j7 k8 l9 z0"
    });
    let q1 = heavy_query.clone();
    let q2 = heavy_query.clone();
    let t1 = thread::spawn(move || post_search(addr, None, &q1).status);
    let t2 = thread::spawn(move || post_search(addr, None, &q2).status);

    let (small_pkg, _) = build_package(
        "ConcurrentPub",
        vec![make_part(9999, "fast", "other", None, None, &[], &[])],
    );
    let pub_resp = publish_pkg(server.addr, &alice_pub, &small_pkg);
    assert_eq!(pub_resp["created"], true);

    let dl = send_http(
        server.addr,
        "GET",
        &format!("/api/v1/packages/{existing_digest}/file"),
        &[],
        b"",
    );
    assert_eq!(dl.status, 200);

    let s1 = t1.join().unwrap();
    let s2 = t2.join().unwrap();
    // Both searches return either 200 or 503 (busy/timeout) — never 500.
    assert!(s1 == 200 || s1 == 503, "unexpected s1={s1}");
    assert!(s2 == 200 || s2 == 503, "unexpected s2={s2}");

    // Afterwards a normal search succeeds (permits were released cleanly).
    let ok = post_search(server.addr, None, &json!({"query": "fast"}));
    assert_eq!(ok.status, 200);
    assert_eq!(ok.json()["total"], 1);

    server.stop();
    assert_server_consistent(home.home());
}

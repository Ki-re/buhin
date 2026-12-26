//! Shared test helpers and `assert_server_consistent` (SERVER section 10).

#![cfg(test)]
#![allow(dead_code, clippy::type_complexity)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use buhin_core::normalize;
use buhin_core::package::{Package, listing};
use buhin_server::db::ServerDb;
use buhin_server::home::ServerHome;
use buhin_server::http::{self, LogSink};
use buhin_server::settings::{ServeArgs, Settings};
use tempfile::TempDir;
use tokio::sync::oneshot;

/// Temporary server data directory that cleans itself up on drop.
pub struct TestServerHome {
    _dir: TempDir,
    home: ServerHome,
}

impl TestServerHome {
    /// Creates an empty temporary server home.
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = ServerHome::resolve(Some(dir.path().to_path_buf())).unwrap();
        Self { _dir: dir, home }
    }

    /// Returns the `ServerHome`.
    pub fn home(&self) -> &ServerHome {
        &self.home
    }

    /// Opens `buhin-server.db` inside this temporary home.
    pub fn open_db(&self) -> ServerDb {
        ServerDb::open(&self.home).unwrap()
    }
}

/// Running test HTTP server bound to an ephemeral loopback port with captured logs.
pub struct RunningServer {
    pub addr: SocketAddr,
    pub logs: Arc<Mutex<Vec<String>>>,
    stop: Option<oneshot::Sender<()>>,
    handle: Option<thread::JoinHandle<buhin_core::Result<()>>>,
}

impl RunningServer {
    /// Starts `buhin-server` on `127.0.0.1:0` with the given settings.
    pub fn start(home: &ServerHome, mut settings: Settings) -> Self {
        settings.bind = "127.0.0.1:0".parse().unwrap();
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink_logs = Arc::clone(&logs);
        let sink: LogSink = Arc::new(move |line| {
            sink_logs.lock().unwrap().push(line.to_owned());
        });
        let (addr_tx, addr_rx) = mpsc::channel();
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let home_owned = home.clone();
        let handle = thread::spawn(move || {
            http::serve_until(
                home_owned,
                settings,
                sink,
                move |bound| {
                    let _ = addr_tx.send(bound);
                },
                async {
                    let _ = stop_rx.await;
                },
            )
        });
        let addr = addr_rx.recv().unwrap();
        Self {
            addr,
            logs,
            stop: Some(stop_tx),
            handle: Some(handle),
        }
    }

    /// Starts with default `ServeArgs` (optionally mutated).
    pub fn start_with_args(home: &ServerHome, configure: impl FnOnce(&mut ServeArgs)) -> Self {
        let mut args = ServeArgs::default();
        configure(&mut args);
        let settings = Settings::from_args(args).unwrap();
        Self::start(home, settings)
    }

    /// Returns all captured log lines joined by newlines.
    pub fn captured_logs(&self) -> String {
        self.logs.lock().unwrap().join("\n")
    }

    /// Stops the server cleanly and asserts no runtime error occurred.
    pub fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(handle) = self.handle.take() {
            handle.join().unwrap().unwrap();
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Simple raw HTTP/1.1 response returned by [`send_http`].
#[derive(Debug)]
pub struct RawResponse {
    pub status: u16,
    pub headers: BTreeMap<String, Vec<String>>,
    pub body: Vec<u8>,
}

impl RawResponse {
    /// Parses the body as JSON.
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| {
            panic!(
                "invalid JSON body (status {}): {e}\n{}",
                self.status,
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    /// Returns the first value of a lowercase header name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .and_then(|vals| vals.first())
            .map(String::as_str)
    }
}

/// Sends one HTTP/1.1 request over a real TCP socket (`Connection: close`) and reads the response.
pub fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> RawResponse {
    let mut stream = TcpStream::connect(addr).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    let has_length = headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"));
    if !body.is_empty() && !has_length {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    if !body.is_empty() {
        stream.write_all(body).unwrap();
    }
    stream.flush().unwrap();

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line).unwrap();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("missing HTTP status code")
        .parse()
        .unwrap();

    let mut resp_headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut is_chunked = false;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, val)) = trimmed.split_once(':') {
            let key = name.trim().to_ascii_lowercase();
            let value = val.trim().to_owned();
            if key == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            }
            resp_headers.entry(key).or_default().push(value);
        }
    }

    let mut resp_body = Vec::new();
    if is_chunked {
        loop {
            let mut size_line = String::new();
            reader.read_line(&mut size_line).unwrap();
            let size_hex = size_line.trim().split(';').next().unwrap_or("0");
            let chunk_size = usize::from_str_radix(size_hex, 16).unwrap();
            if chunk_size == 0 {
                break;
            }
            let mut chunk = vec![0u8; chunk_size];
            reader.read_exact(&mut chunk).unwrap();
            resp_body.extend_from_slice(&chunk);
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf);
        }
    } else {
        reader.read_to_end(&mut resp_body).unwrap();
    }

    RawResponse {
        status,
        headers: resp_headers,
        body: resp_body,
    }
}

/// Asserts every invariant listed in SERVER section 10 for the server data directory.
pub fn assert_server_consistent(home: &ServerHome) {
    assert_server_consistent_opts(home, false);
}

/// Variant allowing orphan package files (only for pre-restart killed-process tests).
pub fn assert_server_consistent_opts(home: &ServerHome, allow_orphan_files: bool) {
    let db = ServerDb::open(home).expect("server db must open cleanly");
    let conn = db.connection();

    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok", "SQLite integrity_check failed");

    let fk_errors: i64 = {
        let mut stmt = conn.prepare("PRAGMA foreign_key_check").unwrap();
        let rows = stmt.query_map([], |_| Ok(())).unwrap();
        rows.count() as i64
    };
    assert_eq!(fk_errors, 0, "foreign_key_check reported violations");

    // Check every package row.
    let mut visible_files: BTreeSet<String> = BTreeSet::new();
    let mut stmt = conn
        .prepare(
            "SELECT seq, digest, size, manifest_size, part_count,
                    name, description, author, generator, withdrawn_at, withdrawn_by
               FROM packages",
        )
        .unwrap();
    let packages: Vec<(
        i64,
        String,
        i64,
        i64,
        i64,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
    )> = stmt
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get(10)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();

    for (
        seq,
        digest,
        size,
        manifest_size,
        part_count,
        name,
        description,
        author,
        generator,
        withdrawn_at,
        withdrawn_by,
    ) in packages
    {
        let file_path = home.package(&digest).unwrap();
        if withdrawn_at.is_some() {
            assert!(withdrawn_by.is_some());
            assert!(
                name.is_empty()
                    && description.is_empty()
                    && author.is_empty()
                    && generator.is_empty()
            );
            assert!(
                !file_path.exists(),
                "withdrawn package {digest} still has a file on disk"
            );
            let parts_left: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM parts WHERE package_seq = ?1",
                    [seq],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                parts_left, 0,
                "withdrawn package {digest} still has parts rows"
            );
        } else {
            assert!(withdrawn_by.is_none());
            assert!(
                file_path.is_file(),
                "visible package {digest} is missing its file at {}",
                file_path.display()
            );
            visible_files.insert(digest.clone());
            let actual_size = fs::metadata(&file_path).unwrap().len();
            assert_eq!(actual_size as i64, size, "package {digest} size mismatch");

            let opened = Package::open(File::open(&file_path).unwrap()).unwrap();
            assert_eq!(opened.digest, digest, "package file digest mismatch");
            assert_eq!(
                opened.manifest_size as i64, manifest_size,
                "package {digest} manifest_size mismatch"
            );
            assert_eq!(
                opened.manifest.parts.len() as i64,
                part_count,
                "package {digest} part_count mismatch"
            );

            // Compare indexed parts, part_params, and parts_fts against manifest listings.
            let mut part_stmt = conn
                .prepare(
                    "SELECT seq, part_id, category, mfr_key, mpn_key, tag_keys, summary
                       FROM parts
                      WHERE package_seq = ?1
                      ORDER BY seq",
                )
                .unwrap();
            let stored_parts: Vec<(i64, String, String, String, Option<String>, String, String)> =
                part_stmt
                    .query_map([seq], |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                        ))
                    })
                    .unwrap()
                    .map(Result::unwrap)
                    .collect();
            assert_eq!(stored_parts.len(), opened.manifest.parts.len());

            for (idx, (manifest_part, stored)) in
                opened.manifest.parts.iter().zip(stored_parts).enumerate()
            {
                let listed = listing(manifest_part, &format!("/parts/{idx}")).unwrap();
                let (part_seq, part_id, category, mfr_key, mpn_key, tag_keys_json, summary_json) =
                    stored;
                assert_eq!(part_id, manifest_part.id.to_string());
                assert_eq!(category, manifest_part.category);
                assert_eq!(
                    mfr_key,
                    manifest_part
                        .manufacturer
                        .as_deref()
                        .map(normalize::mfr_key)
                        .unwrap_or_default()
                );
                assert_eq!(
                    mpn_key,
                    manifest_part.mpn.as_deref().and_then(normalize::mpn_key)
                );
                let expected_tags: Vec<String> = manifest_part
                    .tags
                    .iter()
                    .map(|t| normalize::name_key(t))
                    .collect();
                let stored_tags: Vec<String> = serde_json::from_str(&tag_keys_json).unwrap();
                assert_eq!(stored_tags, expected_tags);
                let stored_summary: buhin_core::model::PartSummary =
                    serde_json::from_str(&summary_json).unwrap();
                assert_eq!(stored_summary, listed.summary);

                let fts_body: String = conn
                    .query_row(
                        "SELECT body FROM parts_fts WHERE rowid = ?1",
                        [part_seq],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(fts_body, listed.text);

                let mut param_stmt = conn
                    .prepare(
                        "SELECT key, text, num FROM part_params WHERE part_seq = ?1 ORDER BY key",
                    )
                    .unwrap();
                let stored_params: Vec<(String, String, Option<f64>)> = param_stmt
                    .query_map([part_seq], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })
                    .unwrap()
                    .map(Result::unwrap)
                    .collect();
                let expected_params: Vec<(String, String, Option<f64>)> = listed
                    .params
                    .iter()
                    .map(|(k, v)| (k.clone(), v.text.clone(), v.num))
                    .collect();
                assert_eq!(stored_params, expected_params);
            }
        }
    }

    // No orphan part_params or parts_fts rows.
    let orphan_params: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM part_params WHERE part_seq NOT IN (SELECT seq FROM parts)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphan_params, 0, "orphan part_params rows found");

    let orphan_fts: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM parts_fts WHERE rowid NOT IN (SELECT seq FROM parts)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphan_fts, 0, "orphan parts_fts rows found");

    let total_parts: i64 = conn
        .query_row("SELECT COUNT(*) FROM parts", [], |r| r.get(0))
        .unwrap();
    let total_fts: i64 = conn
        .query_row("SELECT COUNT(*) FROM parts_fts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(total_parts, total_fts, "parts_fts count != parts count");

    // No orphan package files on disk unless allowed.
    if !allow_orphan_files {
        let mut disk_files = Vec::new();
        collect_files(&home.packages(), &mut disk_files);
        for path in disk_files {
            let name = path.file_name().unwrap().to_str().unwrap();
            let digest = name.strip_suffix(".buhin").unwrap_or("");
            assert!(
                visible_files.contains(digest),
                "orphan file in packages/: {}",
                path.display()
            );
        }
    }
}

fn collect_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

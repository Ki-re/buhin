//! `POST /api/v1/packages` and `DELETE /api/v1/packages/{digest}` (SERVER sections 4.5, 4.6, 5.5, 5.8).

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{ConnectInfo, Path as AxumPath, Request, State};
use axum::http::header::{CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, EXPECT};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use buhin_core::error::{self, ConflictReason, Error, Result};
use buhin_core::normalize;
use buhin_core::package::{Package, ReadLimits, listing};
use buhin_core::registry::Published;
use buhin_core::retry_transient;
use buhin_core::time::Timestamp;
use buhin_core::validate;
use tokio::io::AsyncWriteExt;
use tokio::time::{Instant, timeout};
use uuid::Uuid;

use crate::auth::{Authenticated, require_publish, unauthorized_token};
use crate::db::ServerDb;
use crate::db::accounts::{account_usage, is_token_active};
use crate::db::packages::{
    IndexedPart, NewPackage, WithdrawActor, insert_package, load_package_by_digest,
    withdraw_package,
};
use crate::home::ServerHome;
use crate::http::{
    AppState, HttpError, LogMeta, PeerAddr, authenticate_request, blocking, json_response,
};
use crate::settings::Settings;

const PACKAGE_MEDIA_TYPE: &str = "application/vnd.buhin.package+zip";
const MAX_SUMMARY_BYTES: usize = 64 * 1024;
const MAX_WARNINGS: usize = 100;
/// How far past the package limit a refused upload is still read, so that a client with a
/// package a little too large gets the answer.
const DISCARD_OVER_LIMIT: u64 = 8 * 1024 * 1024;

/// RAII guard that removes a temporary upload file unless disarmed after a successful rename.
struct TempUpload {
    path: PathBuf,
    armed: bool,
}

impl TempUpload {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempUpload {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// `POST /api/v1/packages` — validates and publishes a `.buhin` package.
pub async fn publish(
    State(state): State<AppState>,
    ConnectInfo(PeerAddr(peer)): ConnectInfo<PeerAddr>,
    request: Request,
) -> Response {
    let log_meta = request
        .extensions()
        .get::<LogMeta>()
        .cloned()
        .unwrap_or_default();
    log_meta.set_route("/api/v1/packages");

    let (parts, mut body) = request.into_parts();
    let mut body_read = false;
    let result = publish_inner(
        &state,
        &parts.headers,
        peer,
        &mut body,
        &mut body_read,
        &log_meta,
    );
    match result.await {
        Ok((status, published)) => json_response(status, &published),
        // Every refused upload is answered at once and closes the connection.
        Err(error) => {
            // A client that waits for `100 Continue` has sent nothing, and reading could ask for it.
            if body_read || !parts.headers.contains_key(EXPECT) {
                let max_bytes = state
                    .settings
                    .max_package_bytes
                    .saturating_add(DISCARD_OVER_LIMIT);
                // In a task of its own, so that the answer does not wait for it.
                tokio::spawn(discard(body, max_bytes, state.settings.upload_pause));
            }
            error.closing().into_response_with_log(&state)
        }
    }
}

/// Reads and drops what the client of a refused upload still sends: closing with unread
/// bytes resets the connection, and the client can lose the answer.
async fn discard(mut body: Body, mut max_bytes: u64, max_time: Duration) {
    let read = async {
        while let Some(Ok(chunk)) = next_data_chunk(&mut body).await {
            let Some(left) = max_bytes.checked_sub(chunk.len() as u64) else {
                break;
            };
            max_bytes = left;
        }
    };
    // Reaching the time limit is a normal end: the connection closes either way.
    let _ = timeout(max_time, read).await;
}

async fn publish_inner(
    state: &AppState,
    headers: &HeaderMap,
    peer: std::net::SocketAddr,
    body: &mut Body,
    body_read: &mut bool,
    log_meta: &LogMeta,
) -> std::result::Result<(StatusCode, Published), HttpError> {
    // Pre-body checks in SERVER section 4.5 order:
    // address limit -> token -> token limit -> scope -> Content-Encoding/Content-Type -> Content-Length -> permit.
    let auth = authenticate_request(state, headers, peer, false, log_meta)
        .await?
        .ok_or_else(|| HttpError::from_error(unauthorized_token()))?;
    require_publish(&auth)?;
    check_upload_headers(headers, state.settings.max_package_bytes)?;
    let permit = state
        .permits
        .try_upload()
        .map_err(|retry| HttpError::permits_busy(retry, "upload"))?;

    // Step 1: stream request body into tmp/<uuid> with size cap and idle/total timeouts.
    let temp_path = state.home.tmp().join(Uuid::now_v7().to_string());
    let temp_guard = TempUpload::new(temp_path.clone());
    *body_read = true;
    let file_size = receive_upload(body, &temp_path, &state.settings).await?;

    // Steps 2-6: validate and commit on blocking pool. Move `permit` into the blocking task so
    // a client disconnect cannot release the permit early (SERVER section 4.5).
    let home = state.home.clone();
    let settings = state.settings.clone();
    blocking(move || {
        let _permit = permit;
        validate_and_commit(&home, &settings, &auth, temp_guard, file_size)
    })
    .await
}

fn check_upload_headers(
    headers: &HeaderMap,
    max_package_bytes: u64,
) -> std::result::Result<(), HttpError> {
    if headers.contains_key(CONTENT_ENCODING) {
        return Err(HttpError::with_status(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Error::invalid_input(
                "content-encoding",
                "compressed request bodies are not accepted",
            )
            .with_hint("Send the `.buhin` file directly without Content-Encoding."),
        ));
    }
    let mut ct_iter = headers.get_all(CONTENT_TYPE).iter();
    let ct_ok = match (ct_iter.next(), ct_iter.next()) {
        (Some(value), None) => value
            .to_str()
            .ok()
            .and_then(|s| s.split(';').next())
            .is_some_and(|media| media.trim().eq_ignore_ascii_case(PACKAGE_MEDIA_TYPE)),
        _ => false,
    };
    if !ct_ok {
        return Err(HttpError::with_status(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Error::invalid_input(
                "content-type",
                format!("`Content-Type` must be `{PACKAGE_MEDIA_TYPE}`"),
            )
            .with_hint(format!("Send `Content-Type: {PACKAGE_MEDIA_TYPE}`.")),
        ));
    }

    let mut cl_iter = headers.get_all(CONTENT_LENGTH).iter();
    if let Some(first) = cl_iter.next() {
        if cl_iter.next().is_some() {
            return Err(HttpError::from_error(Error::invalid_input(
                "content-length",
                "duplicate `Content-Length` header",
            )));
        }
        let len: u64 = first
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(|| {
                HttpError::from_error(Error::invalid_input(
                    "content-length",
                    "invalid `Content-Length` header",
                ))
            })?;
        if len > max_package_bytes {
            return Err(HttpError::from_error(package_too_large(max_package_bytes)));
        }
    }
    Ok(())
}

async fn receive_upload(
    body: &mut Body,
    temp_path: &Path,
    settings: &Settings,
) -> std::result::Result<u64, HttpError> {
    let mut file = tokio::fs::File::create(temp_path).await.map_err(|error| {
        HttpError::from_error(Error::io(format!("cannot stage upload: {error}")))
    })?;
    let total_deadline = Instant::now() + settings.upload_total;
    let mut total_bytes: u64 = 0;

    loop {
        let now = Instant::now();
        if now >= total_deadline {
            return Err(HttpError::upload_timeout());
        }
        let remaining = total_deadline.saturating_duration_since(now);
        let step_limit = settings.upload_pause.min(remaining);

        let next = match timeout(step_limit, next_data_chunk(body)).await {
            Ok(chunk) => chunk,
            Err(_) => return Err(HttpError::upload_timeout()),
        };

        let Some(chunk_res) = next else {
            break;
        };
        let chunk = chunk_res.map_err(|_| {
            HttpError::with_status(
                StatusCode::BAD_REQUEST,
                Error::invalid_input("body", "the upload body ended before it was complete"),
            )
        })?;
        total_bytes = total_bytes.saturating_add(chunk.len() as u64);
        if total_bytes > settings.max_package_bytes {
            return Err(HttpError::from_error(package_too_large(
                settings.max_package_bytes,
            )));
        }
        file.write_all(&chunk).await.map_err(|error| {
            HttpError::from_error(Error::io(format!("cannot write upload: {error}")))
        })?;
    }

    file.sync_all().await.map_err(|error| {
        HttpError::from_error(Error::io(format!("cannot sync upload: {error}")))
    })?;
    Ok(total_bytes)
}

async fn next_data_chunk(body: &mut Body) -> Option<std::result::Result<Bytes, axum::Error>> {
    loop {
        match std::future::poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).await {
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data()
                    && !data.is_empty()
                {
                    return Some(Ok(data));
                }
            }
            Some(Err(err)) => return Some(Err(err)),
            None => return None,
        }
    }
}

fn validate_and_commit(
    home: &ServerHome,
    settings: &Settings,
    auth: &Authenticated,
    mut temp: TempUpload,
    file_size: u64,
) -> Result<(StatusCode, Published)> {
    // Step 2: open archive with server's lower manifest and part limits.
    let file = File::open(temp.path())
        .map_err(|error| Error::io(format!("cannot open staged upload: {error}")))?;
    let limits = ReadLimits {
        max_manifest_bytes: settings.max_manifest_bytes,
        max_package_parts: usize::try_from(settings.max_package_parts).unwrap_or(usize::MAX),
    };
    let mut package = Package::open_with(file, limits).map_err(|error| {
        if error.details().contains_key("limit") {
            error.with_hint("Publish fewer parts per package.")
        } else {
            error
        }
    })?;

    // Steps 3 & 4: build listings and enforce registry-only rules.
    let mut warnings = package.warnings;
    let mut indexed_parts = Vec::with_capacity(package.manifest.parts.len());
    let mut distinct_hashes = BTreeSet::new();

    for (index, part) in package.manifest.parts.iter().enumerate() {
        let pointer = format!("/parts/{index}");
        if part.stock.is_some() {
            return Err(error::package_invalid(
                &format!("{pointer}/stock"),
                "a published package must not contain stock or location",
            )
            .with_hint("Export or push without stock."));
        }
        let listed = listing(part, &pointer)?;
        if let Some(warning) = listed.warning
            && warnings.len() < MAX_WARNINGS
        {
            warnings.push(warning);
        }
        let summary_json = serde_json::to_string(&listed.summary)
            .map_err(|error| Error::internal(format!("cannot encode part summary: {error}")))?;
        if summary_json.len() > MAX_SUMMARY_BYTES {
            return Err(error::package_invalid(
                &pointer,
                "a part summary must be at most 64 KiB of JSON",
            )
            .with_hint("Shorten the part's tags, parameters, or attachment list."));
        }
        let tag_keys: Vec<String> = part.tags.iter().map(|t| normalize::name_key(t)).collect();
        let tag_keys_json = serde_json::to_string(&tag_keys)
            .map_err(|error| Error::internal(format!("cannot encode tag keys: {error}")))?;
        for attachment in &part.attachments {
            distinct_hashes.insert(attachment.sha256.clone());
        }
        indexed_parts.push(IndexedPart {
            part_id: part.id,
            category: part.category.clone(),
            mfr_key: part
                .manufacturer
                .as_deref()
                .map(normalize::mfr_key)
                .unwrap_or_default(),
            mpn_key: part.mpn.as_deref().and_then(normalize::mpn_key),
            tag_keys_json,
            summary_json,
            params: listed
                .params
                .into_iter()
                .map(|(k, v)| (k, v.text, v.num))
                .collect(),
            fts_body: listed.text,
        });
    }
    warnings.truncate(MAX_WARNINGS);

    // Step 5: verify every distinct referenced blob into a sink.
    for sha256 in &distinct_hashes {
        package.blobs.copy(sha256, &mut io::sink())?;
    }

    let digest = package.digest;
    let manifest_size = package.manifest_size;
    let pkg_info = package.manifest.package;
    let part_count = indexed_parts.len() as u64;
    // Close archive file handle before renaming on Windows.
    drop(package.blobs);

    // Step 6: commit inside one BEGIN IMMEDIATE transaction.
    let db = ServerDb::open(home)?;
    let tx = db.begin_write()?;

    // 6.1 Re-check token is not revoked and account is not removed under the write lock.
    if !is_token_active(&tx, auth.token_id)? {
        return Err(unauthorized_token());
    }

    // 6.2 Look up digest.
    if let Some(existing) = load_package_by_digest(&tx, &digest)? {
        if existing.withdrawn_at.is_some() {
            return Err(Error::conflict(
                ConflictReason::Archived.as_str(),
                "this package digest was withdrawn and cannot be published again",
            )
            .with_hint("Change the name, description, or parts to publish a new package."));
        }
        return Ok((
            StatusCode::OK,
            Published {
                digest: existing.digest,
                created: false,
                publisher: existing.publisher,
                owned: existing.account_id == auth.account_id,
                published_at: existing.published_at,
                size: existing.size,
                part_count: existing.part_count,
                warnings,
            },
        ));
    }

    // 6.3 Check both account quotas (visible packages and file + unpacked manifest bytes).
    let (cur_packages, cur_bytes) = account_usage(&tx, auth.account_id)?;
    if cur_packages.saturating_add(1) > settings.max_account_packages {
        return Err(Error::conflict(
            ConflictReason::Quota.as_str(),
            "this account has reached the maximum number of visible packages",
        )
        .with_detail("limit", "max_account_packages")
        .with_detail("max", settings.max_account_packages)
        .with_hint("Withdraw older packages or ask the registry operator to raise the limit."));
    }
    let added_bytes = file_size.saturating_add(manifest_size);
    if cur_bytes.saturating_add(added_bytes) > settings.max_account_bytes {
        return Err(Error::conflict(
            ConflictReason::Quota.as_str(),
            "this account has reached the maximum storage limit",
        )
        .with_detail("limit", "max_account_bytes")
        .with_detail("max", settings.max_account_bytes)
        .with_hint("Withdraw older packages or ask the registry operator to raise the limit."));
    }

    // 6.4 Insert rows with timestamp taken under the write lock.
    let published_at = Timestamp::now();
    let new_pkg = NewPackage {
        digest: digest.clone(),
        account_id: auth.account_id,
        size: file_size,
        manifest_size,
        name: pkg_info.name,
        description: pkg_info.description,
        author: pkg_info.author,
        generator: pkg_info.generator,
        created_at: pkg_info.created_at,
        parts: indexed_parts,
    };
    insert_package(&tx, &new_pkg, published_at)?;

    // 6.5 Rename temp file into packages/<aa>/<digest>.buhin inside the write lock.
    let dest = home.package(&digest)?;
    place_package_file(temp.path(), &dest, &home.packages())?;
    temp.disarm();

    // 6.6 Commit.
    tx.commit()?;

    Ok((
        StatusCode::CREATED,
        Published {
            digest,
            created: true,
            publisher: auth.account_name.clone(),
            owned: true,
            published_at,
            size: file_size,
            part_count,
            warnings,
        },
    ))
}

fn place_package_file(temp: &Path, dest: &Path, packages_dir: &Path) -> Result<()> {
    let fan_out = dest
        .parent()
        .ok_or_else(|| Error::internal("package destination has no parent directory"))?;
    let fan_out_created = !fan_out.exists();
    if fan_out_created {
        fs::create_dir_all(fan_out).map_err(|error| {
            Error::io(format!(
                "cannot create package directory `{}`: {error}",
                fan_out.display()
            ))
        })?;
    }
    retry_transient(|| fs::rename(temp, dest))
        .map_err(|error| Error::io(format!("cannot store package file: {error}")))?;
    #[cfg(unix)]
    {
        sync_dir(fan_out)?;
        if fan_out_created {
            sync_dir(packages_dir)?;
        }
    }
    #[cfg(not(unix))]
    let _ = (fan_out_created, packages_dir);
    Ok(())
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> Result<()> {
    let handle = File::open(dir).map_err(|error| {
        Error::io(format!(
            "cannot open directory `{}`: {error}",
            dir.display()
        ))
    })?;
    handle.sync_all().map_err(|error| {
        Error::io(format!(
            "cannot sync directory `{}`: {error}",
            dir.display()
        ))
    })
}

fn package_too_large(max_package_bytes: u64) -> Error {
    error::package_invalid(
        "",
        format!("the package file must be at most {max_package_bytes} bytes"),
    )
    .with_detail("limit", "max_package_bytes")
    .with_detail("max", max_package_bytes)
}

/// `DELETE /api/v1/packages/{digest}` — withdraws a publisher's own package.
pub async fn withdraw(
    State(state): State<AppState>,
    ConnectInfo(PeerAddr(peer)): ConnectInfo<PeerAddr>,
    AxumPath(digest): AxumPath<String>,
    request: Request,
) -> Response {
    let log_meta = request
        .extensions()
        .get::<LogMeta>()
        .cloned()
        .unwrap_or_default();
    if validate::sha256("digest", &digest).is_ok() {
        log_meta.set_route(format!("/api/v1/packages/{digest}"));
    } else {
        log_meta.set_route("/api/v1/packages/(invalid)");
    }

    match withdraw_inner(&state, request.headers(), peer, &digest, &log_meta).await {
        Ok(withdrawn) => json_response(StatusCode::OK, &withdrawn),
        Err(error) => error.into_response_with_log(&state),
    }
}

async fn withdraw_inner(
    state: &AppState,
    headers: &HeaderMap,
    peer: std::net::SocketAddr,
    digest: &str,
    log_meta: &LogMeta,
) -> std::result::Result<buhin_core::registry::Withdrawn, HttpError> {
    let auth = authenticate_request(state, headers, peer, false, log_meta)
        .await?
        .ok_or_else(|| HttpError::from_error(unauthorized_token()))?;
    require_publish(&auth)?;
    validate::sha256("digest", digest)?;

    let home = state.home.clone();
    let digest = digest.to_owned();
    let account_id = auth.account_id;
    blocking(move || {
        let db = ServerDb::open(&home)?;
        withdraw_package(&db, &home, &digest, WithdrawActor::Publisher { account_id })
    })
    .await
}

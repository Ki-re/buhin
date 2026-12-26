//! Read routes for packages and publishers (SERVER sections 5.6, 5.7, 5.10).

use std::io;

use axum::body::Body;
use axum::extract::{ConnectInfo, Path as AxumPath, Request, State};
use axum::http::header::{
    CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use buhin_core::error::{Error, StoreReason};
use buhin_core::registry::{DEFAULT_PAGE_SIZE, NOTICE, PackageSummary, check_limit};
use buhin_core::validate;
use tokio_util::io::ReaderStream;

use crate::db::ServerDb;
use crate::db::accounts::validate_account_name;
use crate::db::packages::{
    list_publisher_packages, load_package_by_digest, load_package_parts_page,
};
use crate::http::{
    AppState, HttpError, LogMeta, PeerAddr, authenticate_request, blocking, json_response,
};

const PACKAGE_MEDIA_TYPE: HeaderValue =
    HeaderValue::from_static("application/vnd.buhin.package+zip");
const SANDBOX_CSP: HeaderValue = HeaderValue::from_static("sandbox; default-src 'none'");

/// `GET /api/v1/packages/{digest}` — returns package metadata and a page of its parts.
pub async fn package_summary(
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

    let (parts, _) = request.into_parts();
    match package_summary_inner(
        &state,
        &parts.headers,
        parts.uri.query(),
        peer,
        &digest,
        &log_meta,
    )
    .await
    {
        Ok(summary) => json_response(StatusCode::OK, &summary),
        Err(error) => error.into_response_with_log(&state),
    }
}

async fn package_summary_inner(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    query: Option<&str>,
    peer: std::net::SocketAddr,
    digest: &str,
    log_meta: &LogMeta,
) -> std::result::Result<PackageSummary, HttpError> {
    authenticate_request(
        state,
        headers,
        peer,
        state.settings.anonymous_read,
        log_meta,
    )
    .await?;
    validate::sha256("digest", digest)?;
    let (limit, offset) = parse_page_query(query, state.settings.max_page_size)?;

    let home = state.home.clone();
    let digest = digest.to_owned();
    blocking(move || {
        let db = ServerDb::open(&home)?;
        let tx = db.begin_read()?;
        let Some(pkg) = load_package_by_digest(&tx, &digest)? else {
            return Err(Error::not_found("package", &digest));
        };
        if pkg.withdrawn_at.is_some() {
            return Err(Error::not_found("package", &digest));
        }
        let parts = load_package_parts_page(&tx, pkg.seq, limit, offset)?;
        Ok(PackageSummary {
            notice: NOTICE.to_owned(),
            package: pkg.as_ref(),
            description: pkg.description,
            author: pkg.author,
            generator: pkg.generator,
            created_at: pkg.created_at,
            size: pkg.size,
            parts,
        })
    })
    .await
}

/// `GET /api/v1/packages/{digest}/file` — streams the stored `.buhin` file verbatim.
pub async fn package_file(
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
        log_meta.set_route(format!("/api/v1/packages/{digest}/file"));
    } else {
        log_meta.set_route("/api/v1/packages/(invalid)/file");
    }

    let (parts, _) = request.into_parts();
    match package_file_inner(&state, &parts.headers, peer, &digest, &log_meta).await {
        Ok(response) => response,
        Err(error) => error.into_response_with_log(&state),
    }
}

async fn package_file_inner(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    peer: std::net::SocketAddr,
    digest: &str,
    log_meta: &LogMeta,
) -> std::result::Result<Response, HttpError> {
    authenticate_request(
        state,
        headers,
        peer,
        state.settings.anonymous_read,
        log_meta,
    )
    .await?;
    validate::sha256("digest", digest)?;

    let home = state.home.clone();
    let digest_owned = digest.to_owned();
    let path = blocking(move || {
        let db = ServerDb::open(&home)?;
        let tx = db.begin_read()?;
        let Some(pkg) = load_package_by_digest(&tx, &digest_owned)? else {
            return Err(Error::not_found("package", &digest_owned));
        };
        if pkg.withdrawn_at.is_some() {
            return Err(Error::not_found("package", &digest_owned));
        }
        home.package(&digest_owned)
    })
    .await?;

    let file = match tokio::fs::File::open(&path).await {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // Re-check row: withdrawn -> 404, still visible -> 500 store/corrupt (SERVER 4.6).
            let home = state.home.clone();
            let digest_owned = digest.to_owned();
            let still_visible = blocking(move || {
                let db = ServerDb::open(&home)?;
                let tx = db.begin_read()?;
                Ok(load_package_by_digest(&tx, &digest_owned)?
                    .is_some_and(|pkg| pkg.withdrawn_at.is_none()))
            })
            .await?;
            if still_visible {
                return Err(HttpError::from_error(Error::store(
                    StoreReason::Corrupt,
                    format!("visible package {digest} is missing its file on disk"),
                )));
            }
            return Err(HttpError::from_error(Error::not_found("package", digest)));
        }
        Err(error) => {
            return Err(HttpError::from_error(Error::io(format!(
                "cannot open package file for {digest}: {error}"
            ))));
        }
    };

    let metadata = file.metadata().await.map_err(|error| {
        HttpError::from_error(Error::io(format!("cannot stat package: {error}")))
    })?;
    let content_length = HeaderValue::from_str(&metadata.len().to_string()).map_err(|error| {
        HttpError::from_error(Error::internal(format!("bad length header: {error}")))
    })?;
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{digest}.buhin\""))
        .map_err(|error| {
            HttpError::from_error(Error::internal(format!("bad disposition header: {error}")))
        })?;

    let stream = ReaderStream::new(file);
    let mut response = (StatusCode::OK, Body::from_stream(stream)).into_response();
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, PACKAGE_MEDIA_TYPE);
    headers.insert(CONTENT_LENGTH, content_length);
    headers.insert(CONTENT_DISPOSITION, disposition);
    headers.insert(CONTENT_SECURITY_POLICY, SANDBOX_CSP);
    Ok(response)
}

/// `GET /api/v1/publishers/{name}/packages` — lists visible packages of an active publisher.
pub async fn publisher_packages(
    State(state): State<AppState>,
    ConnectInfo(PeerAddr(peer)): ConnectInfo<PeerAddr>,
    AxumPath(name): AxumPath<String>,
    request: Request,
) -> Response {
    let log_meta = request
        .extensions()
        .get::<LogMeta>()
        .cloned()
        .unwrap_or_default();
    if validate_account_name(&name).is_ok() {
        log_meta.set_route(format!("/api/v1/publishers/{name}/packages"));
    } else {
        log_meta.set_route("/api/v1/publishers/(invalid)/packages");
    }

    let (parts, _) = request.into_parts();
    match publisher_packages_inner(
        &state,
        &parts.headers,
        parts.uri.query(),
        peer,
        &name,
        &log_meta,
    )
    .await
    {
        Ok(list) => json_response(StatusCode::OK, &list),
        Err(error) => error.into_response_with_log(&state),
    }
}

async fn publisher_packages_inner(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    query: Option<&str>,
    peer: std::net::SocketAddr,
    name: &str,
    log_meta: &LogMeta,
) -> std::result::Result<buhin_core::registry::PublisherPackages, HttpError> {
    authenticate_request(
        state,
        headers,
        peer,
        state.settings.anonymous_read,
        log_meta,
    )
    .await?;
    let (limit, offset) = parse_page_query(query, state.settings.max_page_size)?;
    if validate_account_name(name).is_err() {
        return Err(HttpError::from_error(Error::not_found("publisher", name)));
    }

    let home = state.home.clone();
    let name = name.to_owned();
    blocking(move || {
        let db = ServerDb::open(&home)?;
        let tx = db.begin_read()?;
        list_publisher_packages(&tx, &name, limit, offset)
    })
    .await
}

/// Parses optional `limit` and `offset` query parameters strictly.
fn parse_page_query(
    raw_query: Option<&str>,
    max_page_size: u32,
) -> std::result::Result<(u32, u32), HttpError> {
    let mut limit = DEFAULT_PAGE_SIZE;
    let mut offset = 0u32;
    let mut seen_limit = false;
    let mut seen_offset = false;

    if let Some(query) = raw_query
        && !query.is_empty()
    {
        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let Some((key, val)) = pair.split_once('=') else {
                return Err(HttpError::from_error(Error::invalid_input(
                    "query",
                    "malformed query parameter",
                )));
            };
            match key {
                "limit" => {
                    if seen_limit {
                        return Err(HttpError::from_error(Error::invalid_input(
                            "limit",
                            "duplicate `limit` parameter",
                        )));
                    }
                    seen_limit = true;
                    limit = val.parse::<u32>().map_err(|_| {
                        HttpError::from_error(Error::invalid_input(
                            "limit",
                            "`limit` must be an integer",
                        ))
                    })?;
                }
                "offset" => {
                    if seen_offset {
                        return Err(HttpError::from_error(Error::invalid_input(
                            "offset",
                            "duplicate `offset` parameter",
                        )));
                    }
                    seen_offset = true;
                    offset = val.parse::<u32>().map_err(|_| {
                        HttpError::from_error(Error::invalid_input(
                            "offset",
                            "`offset` must be a non-negative integer",
                        ))
                    })?;
                }
                _ => {
                    return Err(HttpError::from_error(Error::invalid_input(
                        "query",
                        "unknown query parameter; only `limit` and `offset` are supported",
                    )));
                }
            }
        }
    }
    check_limit(limit, max_page_size)?;
    Ok((limit, offset))
}

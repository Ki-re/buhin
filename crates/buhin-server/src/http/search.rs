//! `POST /api/v1/search` handler (SERVER sections 4.4 and 5.9).

use std::time::{Duration, Instant};

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{CONTENT_ENCODING, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use buhin_core::error::Error;
use buhin_core::registry::SearchRequest;

use crate::db::ServerDb;
use crate::db::search::search_parts;
use crate::http::{
    AppState, HttpError, LogMeta, PeerAddr, authenticate_request, blocking, json_response,
};

const MAX_JSON_BODY: usize = 64 * 1024;

/// `POST /api/v1/search` — searches visible packages with free text and structured filters.
pub async fn search(
    State(state): State<AppState>,
    ConnectInfo(PeerAddr(peer)): ConnectInfo<PeerAddr>,
    request: Request,
) -> Response {
    let log_meta = request
        .extensions()
        .get::<LogMeta>()
        .cloned()
        .unwrap_or_default();
    log_meta.set_route("/api/v1/search");

    let (parts, body) = request.into_parts();
    match search_inner(&state, &parts.headers, peer, body, &log_meta).await {
        Ok(results) => json_response(StatusCode::OK, &results),
        Err(error) => error.into_response_with_log(&state),
    }
}

async fn search_inner(
    state: &AppState,
    headers: &HeaderMap,
    peer: std::net::SocketAddr,
    body: axum::body::Body,
    log_meta: &LogMeta,
) -> std::result::Result<buhin_core::registry::SearchResults, HttpError> {
    authenticate_request(
        state,
        headers,
        peer,
        state.settings.anonymous_read,
        log_meta,
    )
    .await?;
    check_json_headers(headers)?;

    let bytes = to_bytes(body, MAX_JSON_BODY).await.map_err(|_| {
        HttpError::with_status(
            StatusCode::PAYLOAD_TOO_LARGE,
            Error::invalid_input("body", "JSON request body must be at most 64 KiB"),
        )
    })?;

    let req: SearchRequest = serde_json::from_slice(&bytes).map_err(|error| {
        HttpError::from_error(Error::invalid_input(
            "body",
            format!("invalid search request JSON: {error}"),
        ))
    })?;

    // Validate request BEFORE taking a search permit (SERVER section 4.4).
    let keys = req.check(state.settings.max_page_size)?;

    // Acquire search permit without queueing; move into blocking task so client disconnect
    // cannot free the permit before the SQLite query ends.
    let permit = state
        .permits
        .try_search()
        .map_err(|retry| HttpError::permits_busy(retry, "search"))?;

    let home = state.home.clone();
    let search_seconds = state.settings.search_seconds;
    blocking(move || {
        let _permit = permit;
        let mut db = ServerDb::open(&home)?;
        let deadline = Instant::now() + Duration::from_secs(search_seconds);
        search_parts(&mut db, &req, &keys, deadline)
    })
    .await
}

fn check_json_headers(headers: &HeaderMap) -> std::result::Result<(), HttpError> {
    if headers.contains_key(CONTENT_ENCODING) {
        return Err(HttpError::with_status(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Error::invalid_input(
                "content-encoding",
                "compressed request bodies are not accepted",
            ),
        ));
    }
    let mut ct_iter = headers.get_all(CONTENT_TYPE).iter();
    let ok = match (ct_iter.next(), ct_iter.next()) {
        (Some(value), None) => value
            .to_str()
            .ok()
            .and_then(|s| s.split(';').next())
            .is_some_and(|ct| ct.trim().eq_ignore_ascii_case("application/json")),
        _ => false,
    };
    if !ok {
        return Err(HttpError::with_status(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Error::invalid_input("content-type", "`Content-Type` must be `application/json`")
                .with_hint("Send `Content-Type: application/json`."),
        ));
    }
    Ok(())
}

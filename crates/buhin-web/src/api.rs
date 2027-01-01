//! The JSON API: the operation registry over HTTP.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, FromRequest, Json, Request, State};
use axum::http::header::{CONTENT_TYPE, RETRY_AFTER, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use buhin_core::op::{CallMeta, Idempotency, OpKind, Operation, Paths};
use buhin_core::{Buhin, Error, ErrorCode, Result, validate};

use serde_json::{Value, json};

use crate::app::{App, blocking};
use crate::guard::only;

const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");
const ACTOR: HeaderName = HeaderName::from_static("x-buhin-actor");
/// The largest body of a call. It is held in memory before it is parsed.
const MAX_CALL: usize = 1024 * 1024;

const MEDIA_TYPE: HeaderValue = HeaderValue::from_static("application/json; charset=utf-8");

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/ops", get(list))
        .route("/api/v1/ops/{op}", post(call))
        .layer(DefaultBodyLimit::max(MAX_CALL))
}

/// Whether an address belongs to the API, whose errors are JSON.
pub(crate) fn is_api(path: &str) -> bool {
    path.starts_with("/api/")
}

/// An operation with a path would give a client the files of this machine, and one that uses the
/// network would let a page make requests to other machines.
pub(crate) fn served(operation: &Operation) -> bool {
    match operation.paths {
        Paths::None => !operation.network,
        Paths::Reads | Paths::Writes => false,
    }
}

async fn list() -> Response {
    let operations = Buhin::registry().iter();
    let items: Vec<_> = operations
        .filter(|operation| served(operation))
        .map(describe)
        .collect();
    let total = items.len();
    respond(StatusCode::OK, json!({ "items": items, "total": total }))
}

fn describe(operation: &Operation) -> Value {
    let (kind, key_required) = match operation.kind {
        OpKind::Read => ("read", false),
        OpKind::Write { idempotency } => ("write", idempotency == Idempotency::Required),
    };
    json!({
        "name": operation.name,
        "description": operation.description,
        "kind": kind,
        "idempotency_key_required": key_required,
        "input_schema": operation.input_schema,
    })
}

async fn call(State(app): State<App>, request: Request) -> Response {
    if !has_type(request.headers(), "application/json") {
        let error = Error::invalid_input("content-type", "the body must be application/json")
            .with_hint("Send the header Content-Type: application/json.");
        return error_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &error);
    }
    // Operation names need no percent-encoding, so an encoded one is no operation.
    let op = request.uri().path().rsplit('/').next().unwrap_or_default();
    let operation = Buhin::registry().get(op).filter(|op| served(op));
    let Some(operation) = operation else {
        return failure(&Error::unknown_op(op));
    };
    let meta = match meta(request.headers()) {
        Ok(meta) => meta,
        Err(error) => return failure(&error),
    };
    let body = match Bytes::from_request(request, &()).await {
        Ok(body) => body,
        Err(rejection) => return unreadable(rejection.status(), MAX_CALL),
    };
    let name = operation.name;
    answer(move || {
        // A large body takes long to parse, and all requests share the thread of the runtime.
        let Json(input) = Json::from_bytes(&body).map_err(|rejection| {
            Error::invalid_input("input", rejection.body_text())
                .with_hint("Send a JSON object; `{}` when the operation needs no input.")
        })?;
        Buhin::open(app.home())?.call(name, input, &meta)
    })
    .await
}

/// Runs `work` where it may block and answers with its outcome.
async fn answer(work: impl FnOnce() -> Result<Value> + Send + 'static) -> Response {
    match blocking(work).await {
        Ok(output) => respond(StatusCode::OK, output),
        Err(error) => failure(&error),
    }
}

/// Another content type is one that a page of another site can send without asking first.
pub(crate) fn has_type(headers: &HeaderMap, expected: &str) -> bool {
    only(headers, &CONTENT_TYPE)
        .and_then(|value| value.split(';').next())
        .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case(expected))
}

fn meta(headers: &HeaderMap) -> Result<CallMeta> {
    let idempotency_key = match only(headers, &IDEMPOTENCY_KEY) {
        None if headers.contains_key(IDEMPOTENCY_KEY) => {
            return Err(Error::invalid_input(
                "idempotency_key",
                "the header Idempotency-Key must occur once and be printable ASCII",
            ));
        }
        key => key.map(str::to_owned),
    };
    let actor = only(headers, &ACTOR)
        .filter(|actor| !actor.trim().is_empty() && validate::line("actor", actor).is_ok())
        .unwrap_or("http");
    Ok(CallMeta {
        actor: actor.to_owned(),
        idempotency_key,
        stand_in: None,
    })
}

pub(crate) fn unreadable(status: StatusCode, limit: usize) -> Response {
    let message = if status == StatusCode::PAYLOAD_TOO_LARGE {
        format!("the body is larger than {} MiB", limit / (1024 * 1024))
    } else {
        "the body could not be read".to_owned()
    };
    error_response(status, &Error::invalid_input("input", message))
}

pub(crate) fn status(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::InvalidInput | ErrorCode::IdempotencyKeyRequired => StatusCode::BAD_REQUEST,
        ErrorCode::UnknownOp | ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::Conflict
        | ErrorCode::PossibleDuplicate
        | ErrorCode::RevisionConflict
        | ErrorCode::IdempotencyConflict
        | ErrorCode::InsufficientStock => StatusCode::CONFLICT,
        ErrorCode::Busy => StatusCode::SERVICE_UNAVAILABLE,
        // No served operation reaches a registry.
        ErrorCode::Unavailable
        | ErrorCode::Unauthorized
        | ErrorCode::Store
        | ErrorCode::Io
        | ErrorCode::PackageInvalid
        | ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// The answer to a call that failed, with the status of its code.
fn failure(error: &Error) -> Response {
    error_response(status(error.code()), error)
}

pub(crate) fn error_response(status: StatusCode, error: &Error) -> Response {
    let mut response = respond(status, error);
    if error.code() == ErrorCode::Busy {
        let seconds = HeaderValue::from_static("1");
        response.headers_mut().insert(RETRY_AFTER, seconds);
    }
    response
}

/// The answer to a request without the right token.
pub(crate) fn unauthorized() -> Response {
    let error = Error::invalid_input("authorization", "the access token is missing or wrong")
        .with_hint(
            "Send the header Authorization: Bearer, followed by the token of `buhin serve`.",
        );
    let mut response = error_response(StatusCode::UNAUTHORIZED, &error);
    let scheme = HeaderValue::from_static("Bearer");
    response.headers_mut().insert(WWW_AUTHENTICATE, scheme);
    response
}

fn respond<T>(status: StatusCode, body: T) -> Response
where
    Json<T>: IntoResponse,
{
    (status, [(CONTENT_TYPE, MEDIA_TYPE)], Json(body)).into_response()
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use buhin_core::error::UnavailableReason;
    use buhin_core::testkit::{TestHome, assert_store_consistent};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;
    use crate::app::{Config, protect};

    #[test]
    fn a_panic_in_an_operation_is_an_error_object_and_the_server_goes_on() {
        let home = TestHome::new();
        let config = Config {
            home: home.home().clone(),
            bind: Config::DEFAULT_BIND,
            public_origin: None,
            token: None,
        };
        let app = App::new(&config, config.bind).unwrap();
        // No operation panics, so this one stands in for one that does.
        let bug = post(|| answer(|| panic!("a bug")));
        let router = protect(routes().route("/api/v1/ops/bug", bug), app);
        let send = async |op: &str| {
            let request = Request::post(format!("/api/v1/ops/{op}"))
                .header("host", "127.0.0.1:7341")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            let status = response.status();
            let body = response.into_body().collect().await.unwrap().to_bytes();
            (status, serde_json::from_slice::<Value>(&body).unwrap())
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (status, error) = send("bug").await;
            assert_eq!(status, 500);
            assert_eq!(error["code"], "internal");
            assert_eq!(error["message"], "the request stopped because of a bug");
            let (status, info) = send("store_info").await;
            assert_eq!(status, 200);
            assert_eq!(info["counts"]["parts"], 0);
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn every_code_has_its_status() {
        for code in ErrorCode::ALL {
            let expected = match code.as_str() {
                "invalid_input" | "idempotency_key_required" => 400,
                "unknown_op" | "not_found" => 404,
                "conflict"
                | "possible_duplicate"
                | "revision_conflict"
                | "idempotency_conflict"
                | "insufficient_stock" => 409,
                "busy" => 503,
                "store" | "io" | "package_invalid" | "internal" | "unavailable"
                | "unauthorized" => 500,
                other => panic!("no status for {other}"),
            };
            assert_eq!(status(*code), expected, "{code:?}");
        }
    }

    #[test]
    fn only_a_busy_store_is_worth_a_retry() {
        let busy = failure(&Error::busy());
        assert_eq!(busy.status(), 503);
        assert_eq!(busy.headers()[RETRY_AFTER], "1");
        for error in [
            Error::io("x"),
            Error::unavailable(UnavailableReason::Busy, "x"),
        ] {
            assert!(!failure(&error).headers().contains_key(RETRY_AFTER));
        }
    }

    #[test]
    fn an_operation_with_a_path_or_the_network_is_not_served() {
        let mut operation = Buhin::registry().get("part_get").unwrap().clone();
        for (paths, network, expected) in [
            (Paths::None, false, true),
            (Paths::None, true, false),
            (Paths::Reads, false, false),
            (Paths::Writes, false, false),
        ] {
            operation.paths = paths;
            operation.network = network;
            assert_eq!(served(&operation), expected, "{paths:?} {network}");
        }
    }
}

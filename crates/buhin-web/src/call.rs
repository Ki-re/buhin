//! The calls of a remote store: the server side of `buhin_core::remote`.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, FromRequest, Request, State};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use buhin_core::error;
use buhin_core::op::{CallMeta, Operation};
use buhin_core::remote::{CALL_MEDIA_TYPE, CALL_PATH, MAX_CALL_LINE, PROTOCOL};
use buhin_core::{Env, Error, Result};
use serde_json::{Map, Value};

use crate::api::{error_response, has_type, served, status, unreadable};
use crate::app::{App, blocking};

/// The line and its line feed.
const MAX_BODY: usize = MAX_CALL_LINE + 1;

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route(CALL_PATH, post(call))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

async fn call(State(app): State<App>, request: Request) -> Response {
    let headers = request.headers();
    if !has_type(headers, CALL_MEDIA_TYPE) {
        let error = Error::invalid_input(
            "content-type",
            format!("the body must be {CALL_MEDIA_TYPE}"),
        )
        .with_hint(
            "This address is for `buhin` with BUHIN_URL. Other programs call \
                     POST /api/v1/ops/NAME.",
        );
        return error_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &error);
    }
    if !headers.contains_key(CONTENT_LENGTH) {
        // Without it nobody notices that a call was cut.
        let error = Error::invalid_input("content-length", "the header Content-Length is missing")
            .with_hint("Send the length of the whole body. A proxy in between must keep it.");
        return failure(&error);
    }
    let body = match Bytes::from_request(request, &()).await {
        Ok(body) => body,
        Err(rejection) => return unreadable(rejection.status(), MAX_CALL_LINE),
    };
    let work = move || {
        let call = Call::read(&body)?;
        buhin_core::open(app.home())?.call(call.operation.name, call.input, &call.meta)
    };
    match blocking(work).await {
        Ok(output) => ([(CONTENT_TYPE, CALL_MEDIA_TYPE)], format!("{output}\n")).into_response(),
        Err(error) => failure(&error),
    }
}

fn failure(error: &Error) -> Response {
    let status = match error.code() {
        // Here the caller sent the package.
        error::PACKAGE_INVALID => StatusCode::UNPROCESSABLE_ENTITY,
        code => status(code),
    };
    error_response(status, error)
}

#[derive(Debug)]
struct Call {
    operation: &'static Operation<Env>,
    input: Value,
    meta: CallMeta,
}

impl Call {
    fn read(body: &[u8]) -> Result<Self> {
        let invalid = |message: String| Error::invalid_input("line", message);
        let end = body.iter().position(|byte| *byte == b'\n');
        let (line, file) = end
            .and_then(|end| body.split_at_checked(end + 1))
            .ok_or_else(|| invalid("the line of the call does not end".to_owned()))?;
        let mut fields: Map<String, Value> = serde_json::from_slice(line)
            .map_err(|error| invalid(format!("the line is not a JSON object: {error}")))?;

        // Judged first, because another version may have other fields.
        if fields.remove("protocol") != Some(PROTOCOL.into()) {
            return Err(Error::invalid_input(
                "protocol",
                format!("this server takes calls of protocol {PROTOCOL} only"),
            )
            .with_hint(update_hint()));
        }
        let op = text(&mut fields, "op")?
            .ok_or_else(|| Error::invalid_input("op", "the call names no operation"))?;
        let input = fields
            .remove("input")
            .ok_or_else(|| Error::invalid_input("input", "the call has no input"))?;
        let meta = CallMeta {
            actor: text(&mut fields, "actor")?.unwrap_or_default(),
            idempotency_key: text(&mut fields, "idempotency_key")?,
        };
        if let Some(name) = fields.keys().next() {
            let message = format!("a call has no field `{name}`");
            return Err(Error::invalid_input(name, message).with_hint(update_hint()));
        }

        let operation = buhin_core::ops::registry().get(&op).filter(|op| served(op));
        let operation = operation.ok_or_else(Error::unknown_op)?;
        if !file.is_empty() {
            return Err(Error::invalid_input(
                "file",
                format!("`{op}` takes no file, but bytes follow the line of the call"),
            ));
        }
        Ok(Self {
            operation,
            input,
            meta,
        })
    }
}

fn update_hint() -> String {
    format!(
        "The server is Buhin {}. Update Buhin on the older of the two machines.",
        env!("CARGO_PKG_VERSION")
    )
}

fn text(fields: &mut Map<String, Value>, name: &str) -> Result<Option<String>> {
    match fields.remove(name) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(Error::invalid_input(
            name,
            format!("`{name}` of the call must be text"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_broken_package_has_a_status_of_its_own() {
        for code in error::CODES {
            let wire =
                serde_json::json!({"code": code.as_str(), "message": "m", "retryable": false});
            let error = error::from_wire(&wire).unwrap();
            let expected = match *code {
                error::PACKAGE_INVALID => StatusCode::UNPROCESSABLE_ENTITY,
                code => status(code),
            };
            assert_eq!(failure(&error).status(), expected, "{code:?}");
        }
    }
}

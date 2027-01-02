//! The calls of a remote store: the server side of `buhin_core::remote`.

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use buhin_core::op::{CallMeta, Operation, Paths};
use buhin_core::remote::{CALL_MEDIA_TYPE, CALL_PATH, MAX_CALL_LINE, PROTOCOL};
use buhin_core::{Env, Error, Result, call_with_stand_in, error, validate};
use http_body_util::BodyExt;
use serde_json::{Map, Value};

use crate::api::{error_response, has_type, status, unreadable};
use crate::app::{App, blocking};
use crate::download::stream;
use crate::guard::only;
use crate::page::in_time;
use crate::temp::{Arriving, TempFile};

pub(crate) fn routes() -> Router<App> {
    Router::new().route(CALL_PATH, post(call))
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
    let length = only(headers, &CONTENT_LENGTH).and_then(|length| length.parse::<u64>().ok());
    let Some(length) = length else {
        // Without it nobody notices that a call was cut.
        let error = Error::invalid_input("content-length", "the header Content-Length is missing")
            .with_hint("Send the length of the whole body. A proxy in between must keep it.");
        return failure(&error);
    };
    let mut body = request.into_body();
    let (line, start) = match read_line(&mut body).await {
        Ok(read) => read,
        Err(status) => return unreadable(status, MAX_CALL_LINE),
    };
    let size = length.saturating_sub(line.len() as u64);
    if let Err(error) = validate::file_size("file", size) {
        return error_response(StatusCode::PAYLOAD_TOO_LARGE, &error);
    }
    // A large line takes long to parse, and all requests share the thread of the runtime.
    let call = match blocking(move || Call::read(&line, size)).await {
        Ok(call) => call,
        Err(error) => {
            discard(&mut body).await;
            return failure(&error);
        }
    };
    let file = match receive(&app, &call, start, &mut body).await {
        Ok(Ok(file)) => file,
        Ok(Err(error)) => {
            discard(&mut body).await;
            return failure(&error);
        }
        Err(status) => return unreadable(status, MAX_CALL_LINE),
    };
    let work = move || {
        let Call {
            operation,
            input,
            meta,
            ..
        } = call;
        let buhin = buhin_core::open(app.home())?;
        let stand_in = file.as_ref().map(|file| file.path().to_owned());
        let output = call_with_stand_in(&buhin, operation.name, input, &meta, stand_in)?;
        let line = Bytes::from(format!("{output}\n"));
        match file {
            Some(file) if operation.paths == Paths::Writes => stream(line, file),
            _ => Ok((Body::from(line.clone()), line.len() as u64)),
        }
    };
    match blocking(work).await {
        Ok((body, length)) => {
            let headers = [
                (CONTENT_TYPE, CALL_MEDIA_TYPE.to_owned()),
                (CONTENT_LENGTH, length.to_string()),
            ];
            (headers, body).into_response()
        }
        Err(error) => failure(&error),
    }
}

/// The next piece of the body, or the status for a client that stopped sending.
async fn piece(body: &mut Body) -> Result<Option<Bytes>, StatusCode> {
    while let Some(frame) = in_time(body.frame()).await? {
        let frame = frame.map_err(|_| StatusCode::BAD_REQUEST)?;
        if let Ok(data) = frame.into_data() {
            return Ok(Some(data));
        }
    }
    Ok(None)
}

/// The line of a call with its line feed, unless the body ends before, and what came with it.
async fn read_line(body: &mut Body) -> Result<(Vec<u8>, Bytes), StatusCode> {
    let mut line = Vec::new();
    while let Some(mut piece) = piece(body).await? {
        let end = piece.iter().position(|byte| *byte == b'\n');
        let rest = piece.split_off(end.map_or(piece.len(), |end| end + 1));
        line.extend_from_slice(&piece);
        if line.len() > MAX_CALL_LINE + usize::from(end.is_some()) {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        if end.is_some() {
            return Ok((line, rest));
        }
    }
    Ok((line, Bytes::new()))
}

/// Reads what the client still sends, because it may see the answer only after that.
async fn discard(body: &mut Body) {
    while let Ok(Some(_)) = piece(body).await {}
}

/// The stand-in of an operation with a path, which has the file of the call, if one came. There is
/// one in any case: without it the operation would open the path of the caller on this machine.
async fn receive(
    app: &App,
    call: &Call,
    start: Bytes,
    body: &mut Body,
) -> Result<Result<Option<TempFile>>, StatusCode> {
    if !call.has_file {
        let path = match call.operation.paths {
            Paths::None => Ok(None),
            Paths::Reads | Paths::Writes => TempFile::new(app.home()).map(Some),
        };
        return Ok(path);
    }
    let mut file = match Arriving::new(app.home()).await {
        Ok(file) => file,
        Err(error) => return Ok(Err(error)),
    };
    let mut next = Some(start);
    while let Some(data) = next {
        file = match file.write(data).await {
            Ok(file) => file,
            Err(error) => return Ok(Err(error)),
        };
        next = piece(body).await?;
    }
    Ok(Ok(Some(file.finish())))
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
    has_file: bool,
}

impl Call {
    /// Reads the line of a call that `size` bytes follow.
    fn read(line: &[u8], size: u64) -> Result<Self> {
        let invalid = |message: String| Error::invalid_input("line", message);
        if !line.ends_with(b"\n") {
            return Err(invalid("the line of the call does not end".to_owned()));
        }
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
        let has_file = match fields.remove("file") {
            None => false,
            Some(Value::Bool(has_file)) => has_file,
            Some(_) => {
                let message = "`file` of the call must be true or false";
                return Err(Error::invalid_input("file", message));
            }
        };
        if let Some(name) = fields.keys().next() {
            let message = format!("a call has no field `{name}`");
            return Err(Error::invalid_input(name, message).with_hint(update_hint()));
        }

        let operation = buhin_core::ops::registry()
            .get(&op)
            .filter(|op| !op.network);
        let operation = operation.ok_or_else(Error::unknown_op)?;
        if has_file && operation.paths != Paths::Reads {
            let message = format!("`{op}` takes no file, but the call has one");
            return Err(Error::invalid_input("file", message));
        }
        if !has_file && size > 0 {
            let message = "bytes follow the line of the call, which does not announce a file";
            return Err(Error::invalid_input("file", message));
        }
        Ok(Self {
            operation,
            input,
            meta,
            has_file,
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

//! The client: it sends a call at most once and says what is known about its effect.

use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use dodai::files::Files;
use dodai::text::hex;
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use ureq::{Agent, SendBody};

use super::{CALL_MEDIA_TYPE, CALL_PATH, MAX_CALL_LINE, PROTOCOL};
use crate::error::{self, Error, ErrorCode, Result, UnauthorizedReason, UnavailableReason};
use crate::home::{Home, PLACE};
use crate::http::{self, BaseUrlError, Timeouts};
use crate::normalize::safe_filename;
use crate::op::{CallMeta, OpKind, Operation, Paths};
use crate::{Env, validate};

const TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    total: Some(Duration::from_secs(120)),
    answer: None,
    per_read: None,
    per_write: None,
};
/// For a call with a file, which a slow line may take long to transfer.
const FILE_TIMEOUTS: Timeouts = Timeouts {
    total: None,
    answer: Some(Duration::from_secs(10 * 60)),
    per_read: Some(Duration::from_secs(30)),
    per_write: Some(Duration::from_secs(30)),
    ..TIMEOUTS
};
/// The largest answer without its file. A broken server must not fill the memory.
const MAX_ANSWER: u64 = 64 * 1024 * 1024;
/// The largest file of an answer, which must not fill the disk either. A package has at most 2 GiB
/// of attachments.
const MAX_ANSWER_FILE: u64 = 3 * 1024 * 1024 * 1024;

const CHECK_ADDRESS: &str = "Check that BUHIN_URL is the address of a running `buhin serve`.";
const MAY_HAVE_HAPPENED: &str = "The call may have taken effect. Repeat it with the same \
    idempotency_key; without one, read the current state before you call again.";

/// The store of a `buhin serve`.
pub struct Remote {
    agent: Agent,
    file_agent: Agent,
    url: String,
    token: Option<String>,
    home: Option<PathBuf>,
    max_answer: u64,
}

// Written by hand, because the token must not be in it.
impl fmt::Debug for Remote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Remote")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// The line of a call.
#[derive(Serialize)]
struct Line<'a> {
    protocol: u32,
    op: &'a str,
    input: &'a Value,
    #[serde(skip_serializing_if = "str::is_empty")]
    actor: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    idempotency_key: Option<&'a str>,
    /// Whether the bytes of a file follow, which can be none.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    file: bool,
}

/// The body of a request, which knows whether the HTTP library took any of it.
///
/// The library does so after the connection, the TLS handshake and the head of the request, and
/// before it sends what it took. So a body that was not used did not arrive; one that was used may
/// have.
struct Body<'a> {
    line: &'a [u8],
    /// As much of the file as was announced.
    file: Option<io::Take<File>>,
    is_used: bool,
    /// Why the file could not be read to its end. The server does not run a call that is cut.
    broken: Option<Error>,
}

impl Read for Body<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.is_used = true;
        let Some(file) = &mut self.file else {
            return self.line.read(buffer);
        };
        let read = if self.line.is_empty() {
            file.read(buffer)
        } else {
            self.line.read(buffer)
        };
        let read = match read {
            // The library would ask again for ever.
            Ok(0) if file.limit() > 0 => Err(ErrorKind::UnexpectedEof.into()),
            // Before the last piece is handed over, because the server runs a call that is whole.
            Ok(count) if count > 0 && self.line.is_empty() && file.limit() == 0 => {
                match file.get_mut().read(&mut [0]) {
                    Ok(0) => Ok(count),
                    Ok(_) => Err(io::Error::other("it became longer")),
                    Err(error) => Err(error),
                }
            }
            read => read,
        };
        if let Err(error) = &read {
            self.broken = Some(unreadable(error));
        }
        read
    }
}

/// Why a call has no output.
struct Failure {
    error: Error,
    /// Whether the server may have run the operation all the same.
    may_have_happened: bool,
}

impl Remote {
    /// A client for the values of `BUHIN_URL` and `BUHIN_TOKEN`. It contacts nobody yet.
    ///
    /// `home` is the directory of the local store, else the usual one. That store is not used, but
    /// its files are neither sent nor replaced.
    pub fn new(url: &str, token: Option<&str>, home: Option<PathBuf>) -> Result<Self> {
        let field = "BUHIN_URL";
        let base_url = http::check_base_url(field, url).map_err(|error| match error {
            BaseUrlError::Url(error) => {
                error.with_hint("Set it to the address of `buhin serve`, such as https://buhin.example.com.")
            }
            BaseUrlError::QueryOrFragment => {
                Error::invalid_input(field, "`BUHIN_URL` must not have a query string or fragment")
                    .with_hint("Set it to the address of `buhin serve`, such as https://buhin.example.com.")
            }
            BaseUrlError::PlainHttp => Error::invalid_input(
                field,
                "`BUHIN_URL` must be https, because the token is sent to it; http is for localhost, 127.0.0.1 and [::1] only",
            )
            .with_hint("Put a TLS proxy in front of `buhin serve` and use its https address."),
        })?;
        if let Some(token) = token {
            validate::access_token("token", token).map_err(|error| {
                error.with_hint("Set BUHIN_TOKEN to the token that `buhin serve` uses.")
            })?;
        }
        Ok(Self {
            agent: http::agent(&base_url, TIMEOUTS, true),
            file_agent: http::agent(&base_url, FILE_TIMEOUTS, true),
            url: base_url + CALL_PATH,
            token: token.map(str::to_owned),
            home,
            max_answer: MAX_ANSWER,
        })
    }

    /// Whether a remote store has this operation.
    pub fn offers(operation: &Operation<Env>) -> bool {
        why_not(operation).is_none()
    }

    /// Calls an operation of the server. The request is sent at most once. A path in the input is
    /// one of this machine: its file is sent or written, and the path stays here.
    pub fn call(
        &self,
        operation: &Operation<Env>,
        input: &Value,
        meta: &CallMeta,
    ) -> Result<Value> {
        if let Some(hint) = why_not(operation) {
            return Err(Error::unknown_op().with_hint(hint));
        }
        let has_key = operation.kind != OpKind::Read
            && (meta.idempotency_key.is_some() || input.get("idempotency_key").is_some());
        let mut sent = input.clone();
        let mut file = None;
        let mut missing = None;
        match operation.paths {
            Paths::None => {}
            Paths::Reads => {
                // Without a path the server says what is wrong with the input.
                if let Some(path) = input.get("path").and_then(Value::as_str) {
                    replace(&mut sent, "path", stand_for(path));
                    let opened = self.files()?;
                    match opened.open_source("path", path, validate::file_size) {
                        Ok(opened) => file = Some(opened),
                        // The server may remember the call, which needs no file then.
                        Err(error) if has_key => missing = Some(error),
                        Err(error) => return Err(error),
                    }
                }
            }
            Paths::Writes => {
                if input.get("dest").is_some_and(Value::is_string) {
                    replace(&mut sent, "dest", String::new());
                }
            }
        }
        let mut line = serde_json::to_vec(&Line {
            protocol: PROTOCOL,
            op: operation.name,
            input: &sent,
            actor: &meta.actor,
            idempotency_key: meta.idempotency_key.as_deref(),
            file: file.is_some(),
        })
        .map_err(|error| Error::internal(format!("cannot write the call as JSON: {error}")))?;
        if line.len() > MAX_CALL_LINE {
            return Err(Error::invalid_input(
                "input",
                "the call is larger than 8 MiB, the limit of a remote store",
            )
            .with_hint("Split it into smaller calls, or run it on the machine with the store."));
        }
        line.push(b'\n');
        self.send(operation, &line, file, input)
            .map_err(|failure| match missing {
                // What the server misses is the file that could not be sent.
                Some(missing) if failure.error.code() == ErrorCode::IO => missing,
                _ if failure.may_have_happened && operation.kind != OpKind::Read => {
                    failure.error.with_hint(MAY_HAVE_HAPPENED)
                }
                _ => failure.error,
            })
    }

    /// The rules for the paths of this machine.
    fn files(&self) -> Result<Files> {
        Ok(crate::files(Home::resolve(self.home.clone(), PLACE)?))
    }

    fn send(
        &self,
        operation: &Operation<Env>,
        line: &[u8],
        file: Option<File>,
        input: &Value,
    ) -> Result<Value, Failure> {
        let nothing_sent = |error| Failure {
            error,
            may_have_happened: false,
        };
        let size = match &file {
            None => 0,
            Some(file) => file
                .metadata()
                .map_err(|error| nothing_sent(unreadable(&error)))?
                .len(),
        };
        let agent = match operation.paths {
            Paths::None => &self.agent,
            Paths::Reads | Paths::Writes => &self.file_agent,
        };
        let mut request = agent
            .post(&self.url)
            .header("Content-Type", CALL_MEDIA_TYPE)
            .header("Content-Length", line.len() as u64 + size)
            // A server that refuses the token, or is too old, answers without reading the body and
            // closes the connection, which can destroy its answer while the body is on its way.
            .header("Expect", "100-continue");
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut body = Body {
            line,
            file: file.map(|file| file.take(size)),
            is_used: false,
            broken: None,
        };
        let sent = request.send(SendBody::from_reader(&mut body));
        if let Some(error) = body.broken {
            return Err(nothing_sent(error));
        }
        let response = sent.map_err(|error| Failure {
            error: no_answer(http::transport_reason(&error)),
            may_have_happened: body.is_used,
        })?;

        let status = response.status().as_u16();
        // With any other status somebody refused the call, or sent it elsewhere.
        let may_have_happened = body.is_used && matches!(status, 200..=299 | 500..=599);
        let fail = |error| Failure {
            error,
            may_have_happened,
        };
        if status == 401 {
            return Err(fail(
                error::unauthorized(
                    UnauthorizedReason::Token,
                    "the server of the remote store needs a token, or refuses this one",
                )
                .with_hint("Set BUHIN_TOKEN to the token that `buhin serve` uses."),
            ));
        }
        // Only a proxy answers so, never `buhin serve`. What it says is not the server's error.
        if matches!(status, 502 | 504) {
            return Err(fail(no_answer(UnavailableReason::Network)));
        }
        let header = |name| response.headers().get(name)?.to_str().ok();
        let length = header("content-length").and_then(|length| length.parse::<u64>().ok());
        let is_output = status == 200 && header("content-type") == Some(CALL_MEDIA_TYPE);
        if operation.paths == Paths::Writes
            && is_output
            && let Some(length) = length
        {
            let answer = response.into_body().into_reader();
            return self.receive(answer, length, input).map_err(fail);
        }
        if length.is_some_and(|length| length > self.max_answer) {
            return Err(fail(unusable(status)));
        }
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(self.max_answer + 1)
            .read_to_end(&mut body)
            .map_err(|error| fail(no_answer(http::read_reason(&error))))?;
        let received = body.len() as u64;
        if received > self.max_answer {
            return Err(fail(unusable(status)));
        }
        if length.is_some_and(|length| received < length) {
            return Err(fail(no_answer(UnavailableReason::Network)));
        }

        // Without a length nobody could tell that the answer was cut.
        if is_output && length.is_some() {
            return output(&body).ok_or_else(|| fail(unusable(status)));
        }
        if status >= 400
            && let Ok(body) = serde_json::from_slice(&body)
            && let Some(error) = error::from_wire(&body)
        {
            // A token with a `"` or `\` is escaped in the text, so the decoded error is searched.
            if self
                .token
                .as_deref()
                .is_some_and(|token| contains(&body, token))
            {
                return Err(fail(unusable(status)));
            }
            let is_address = error
                .details()
                .get("kind")
                .is_some_and(|kind| kind == "address");
            return Err(Failure {
                error: if status == 404 && error.code() == ErrorCode::NOT_FOUND && is_address {
                    unusable(status).with_hint(
                        "Check the address in BUHIN_URL. If it is right, update Buhin on the server: \
                         versions before 0.4 cannot be used as a remote store.",
                    )
                } else {
                    error
                },
                // The server says what happened.
                may_have_happened: false,
            });
        }
        Err(fail(match status {
            503 => no_answer(UnavailableReason::Network),
            413 => unusable(status).with_hint(
                "A proxy in front of `buhin serve` refuses a call of this size. Raise its limit for \
                 the body of a request to 300 MiB, or send less at once.",
            ),
            _ => unusable(status),
        }))
    }

    /// Writes the file that follows the output of an operation to the `dest` of its input.
    fn receive(&self, answer: impl Read, length: u64, input: &Value) -> Result<Value> {
        let broken = |error: io::Error| no_answer(http::read_reason(&error));
        let unusable = || unusable(200);
        let mut answer = BufReader::with_capacity(64 * 1024, answer.take(length));
        let mut line = Vec::new();
        let most = length.min(self.max_answer);
        answer
            .by_ref()
            .take(most)
            .read_until(b'\n', &mut line)
            .map_err(broken)?;
        let size = length.saturating_sub(line.len() as u64);
        if !line.ends_with(b"\n") && (line.len() as u64) < most {
            return Err(no_answer(UnavailableReason::Network));
        }
        let mut output = output(&line).ok_or_else(unusable)?;
        // Another name could lead out of the directory, or mean something else on this system.
        let name = output.get("path").and_then(Value::as_str);
        let name = name.filter(|name| safe_filename(name) == *name);
        let name = name.ok_or_else(unusable)?;
        if output.get("size") != Some(&size.into()) || size > MAX_ANSWER_FILE {
            return Err(unusable());
        }

        let dest = input.get("dest").and_then(Value::as_str);
        let overwrite = input.get("overwrite").and_then(Value::as_bool);
        let files = self.files()?;
        let path = files.write_dest(
            "dest",
            dest.unwrap_or_default(),
            name,
            overwrite.unwrap_or_default(),
            |file| {
                let mut left = size;
                while left > 0 {
                    let piece = answer.fill_buf().map_err(broken)?;
                    if piece.is_empty() {
                        return Err(no_answer(UnavailableReason::Network));
                    }
                    file.write_all(piece)
                        .map_err(|error| files.write_failed("dest", &error))?;
                    let count = piece.len();
                    answer.consume(count);
                    left = left.saturating_sub(count as u64);
                }
                Ok(())
            },
        )?;
        replace(&mut output, "path", path.display().to_string());
        Ok(output)
    }
}

/// Gives a member that the object has another text.
fn replace(object: &mut Value, name: &str, text: String) {
    if let Some(member) = object.get_mut(name) {
        *member = text.into();
    }
}

/// What the server gets in place of the path of a source: the name of the file, which can become
/// that of an attachment, and a hash, so that the same key with another path stays a conflict.
fn stand_for(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    format!("{}/{name}", hex(&Sha256::digest(path)))
}

fn unreadable(error: &io::Error) -> Error {
    Error::io(format!("cannot read the file of `path`: {error}"))
        .with_hint("Check that nothing changes the file while it is sent, then repeat the call.")
}

/// What to do instead of calling an operation that a remote store does not have.
fn why_not(operation: &Operation<Env>) -> Option<&'static str> {
    operation.network.then_some(
        "Registries and their tokens belong to the machine that has the store. Run this \
         operation there.",
    )
}

/// Whether the decoded JSON has `text` in a string or a key.
fn contains(json: &Value, text: &str) -> bool {
    match json {
        Value::String(string) => string.contains(text),
        Value::Array(items) => items.iter().any(|item| contains(item, text)),
        Value::Object(members) => members
            .iter()
            .any(|(key, value)| key.contains(text) || contains(value, text)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

/// The object in a line of JSON that ends with the only line feed.
fn output(body: &[u8]) -> Option<Value> {
    let line = body.strip_suffix(b"\n")?;
    if line.contains(&b'\n') {
        return None;
    }
    let output: Map<String, Value> = serde_json::from_slice(line).ok()?;
    Some(Value::Object(output))
}

fn no_answer(reason: UnavailableReason) -> Error {
    let (message, hint) = match reason {
        UnavailableReason::Timeout => (
            "the server of the remote store did not answer in time",
            "Send the call again.",
        ),
        UnavailableReason::Network => (
            "the server of the remote store cannot be reached, or the connection broke",
            CHECK_ADDRESS,
        ),
        _ => (
            "the server of the remote store gave an unusable answer",
            CHECK_ADDRESS,
        ),
    };
    error::unavailable(reason, message).with_hint(hint)
}

fn unusable(status: u16) -> Error {
    no_answer(UnavailableReason::Response).with_detail("status", status)
}

#[cfg(test)]
mod tests;

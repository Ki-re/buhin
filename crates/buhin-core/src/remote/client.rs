//! The client: it sends a call at most once and says what is known about its effect.

use std::fmt;
use std::io::Read;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Map, Value};
use ureq::Agent;

use super::{CALL_MEDIA_TYPE, CALL_PATH, MAX_CALL_LINE, PROTOCOL};
use crate::error::{Error, ErrorCode, Result, UnauthorizedReason, UnavailableReason};
use crate::http::{self, BaseUrlError, Timeouts};
use crate::op::{CallMeta, OpKind, Operation, Paths};
use crate::validate;

const TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    total: Duration::from_secs(120),
    per_read: None,
    per_write: None,
};
/// The largest answer. A broken server must not fill the memory.
const MAX_ANSWER: u64 = 64 * 1024 * 1024;

const CHECK_ADDRESS: &str = "Check that BUHIN_URL is the address of a running `buhin serve`.";
const MAY_HAVE_HAPPENED: &str = "The call may have taken effect. Repeat it with the same \
    idempotency_key; without one, read the current state before you call again.";

/// The store of a `buhin serve`.
pub struct Remote {
    agent: Agent,
    url: String,
    authorization: Option<String>,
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
}

/// Why a call has no output.
struct Failure {
    error: Error,
    /// Whether the server may have run the operation all the same.
    may_have_happened: bool,
}

impl Remote {
    /// A client for the values of `BUHIN_URL` and `BUHIN_TOKEN`. It contacts nobody yet.
    pub fn new(url: &str, token: Option<&str>) -> Result<Self> {
        Self::with_timeouts(url, token, TIMEOUTS)
    }

    fn with_timeouts(url: &str, token: Option<&str>, timeouts: Timeouts) -> Result<Self> {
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
            agent: http::agent(&base_url, timeouts, true),
            url: base_url + CALL_PATH,
            authorization: token.map(|token| format!("Bearer {token}")),
            max_answer: MAX_ANSWER,
        })
    }

    /// Whether a remote store has this operation.
    pub fn offers(operation: &Operation) -> bool {
        why_not(operation).is_none()
    }

    /// Calls an operation of the server. The request is sent at most once.
    pub fn call(&self, operation: &Operation, input: &Value, meta: &CallMeta) -> Result<Value> {
        if let Some(hint) = why_not(operation) {
            return Err(Error::unknown_op(operation.name).with_hint(hint));
        }
        let mut line = serde_json::to_vec(&Line {
            protocol: PROTOCOL,
            op: operation.name,
            input,
            actor: &meta.actor,
            idempotency_key: meta.idempotency_key.as_deref(),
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
        self.send(&line).map_err(|failure| {
            if failure.may_have_happened && operation.kind != OpKind::Read {
                failure.error.with_hint(MAY_HAVE_HAPPENED)
            } else {
                failure.error
            }
        })
    }

    fn send(&self, line: &[u8]) -> Result<Value, Failure> {
        let mut request = self
            .agent
            .post(&self.url)
            .header("Content-Type", CALL_MEDIA_TYPE)
            // A server that refuses the token, or is too old, answers without reading the body and
            // closes the connection, which can destroy its answer while the body is on its way.
            .header("Expect", "100-continue");
        if let Some(authorization) = &self.authorization {
            request = request.header("Authorization", authorization);
        }
        let response = request.send(line).map_err(|error| Failure {
            error: no_answer(http::transport_reason(&error)),
            may_have_happened: !is_before_sending(&error),
        })?;

        let status = response.status().as_u16();
        // With any other status somebody refused the call, or sent it elsewhere.
        let may_have_happened = matches!(status, 200..=299 | 500..=599);
        let fail = |error| Failure {
            error,
            may_have_happened,
        };
        if status == 401 {
            return Err(fail(
                Error::unauthorized(
                    UnauthorizedReason::Token,
                    "the server of the remote store needs a token, or refuses this one",
                )
                .with_hint("Set BUHIN_TOKEN to the token that `buhin serve` uses."),
            ));
        }
        let header = |name| response.headers().get(name)?.to_str().ok();
        let length = header("content-length").and_then(|length| length.parse::<u64>().ok());
        let is_output = status == 200 && header("content-type") == Some(CALL_MEDIA_TYPE);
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
            && let Some(error) = Error::from_wire(&body)
        {
            let is_address = error
                .details()
                .get("kind")
                .is_some_and(|kind| kind == "address");
            return Err(Failure {
                error: if status == 404 && error.code() == ErrorCode::NotFound && is_address {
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
        Err(fail(if matches!(status, 502..=504) {
            no_answer(UnavailableReason::Network)
        } else {
            unusable(status)
        }))
    }
}

/// What to do instead of calling an operation that a remote store does not have.
fn why_not(operation: &Operation) -> Option<&'static str> {
    if operation.network {
        return Some(
            "Registries and their tokens belong to the machine that has the store. Run this \
             operation there.",
        );
    }
    match operation.paths {
        Paths::None => None,
        Paths::Reads | Paths::Writes => Some(
            "Operations with a local file do not work with a remote store yet. Use the web view \
             of the server to upload or download the file, or run this operation on the machine \
             that has the store.",
        ),
    }
}

/// Whether the error came before any byte of the request was sent.
fn is_before_sending(error: &ureq::Error) -> bool {
    use ureq::{Error, Timeout};

    match error {
        Error::HostNotFound
        | Error::ConnectionFailed
        | Error::ConnectProxyFailed(_)
        | Error::BadUri(_)
        | Error::Timeout(Timeout::Resolve | Timeout::Connect) => true,
        Error::Io(error) => error.kind() == std::io::ErrorKind::ConnectionRefused,
        _ => false,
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
    Error::unavailable(reason, message).with_hint(hint)
}

fn unusable(status: u16) -> Error {
    no_answer(UnavailableReason::Response).with_detail("status", status)
}

#[cfg(test)]
mod tests;

//! The errors of Buhin: the codes that the engine does not have, and the reasons (ARCHITECTURE
//! section 6).

use dodai::text_enum;
use serde::Serialize;
use serde_json::{Map, Value};

pub use dodai::error::{Error, ErrorCode, Result};

/// An existing part looks like the new one.
pub const POSSIBLE_DUPLICATE: ErrorCode = ErrorCode::new("possible_duplicate", 4);
/// The record changed since it was read.
pub const REVISION_CONFLICT: ErrorCode = ErrorCode::new("revision_conflict", 4);
/// There is less stock than requested.
pub const INSUFFICIENT_STOCK: ErrorCode = ErrorCode::new("insufficient_stock", 4);
/// A registry cannot be reached, gives no usable answer or limits requests.
pub const UNAVAILABLE: ErrorCode = ErrorCode::new("unavailable", 5);
/// A registry needs a token, or refuses this one.
pub const UNAUTHORIZED: ErrorCode = ErrorCode::new("unauthorized", 1);
/// The `.buhin` file is malformed or oversized.
pub const PACKAGE_INVALID: ErrorCode = ErrorCode::new("package_invalid", 1);

/// Every code that Buhin returns. What has to cover them all is tested with this list.
pub const CODES: &[ErrorCode] = &[
    ErrorCode::INVALID_INPUT,
    ErrorCode::UNKNOWN_OP,
    ErrorCode::IDEMPOTENCY_KEY_REQUIRED,
    ErrorCode::NOT_FOUND,
    ErrorCode::CONFLICT,
    POSSIBLE_DUPLICATE,
    REVISION_CONFLICT,
    ErrorCode::IDEMPOTENCY_CONFLICT,
    INSUFFICIENT_STOCK,
    ErrorCode::BUSY,
    UNAVAILABLE,
    UNAUTHORIZED,
    PACKAGE_INVALID,
    ErrorCode::IO,
    ErrorCode::STORE,
    ErrorCode::INTERNAL,
];

text_enum! {
    /// Why a request conflicts with the current state (`details.reason`).
    ConflictReason {
        /// Another record has this unique key.
        UniqueKey = "unique_key",
        /// The part or project is archived.
        Archived = "archived",
        /// The project would return more than it used.
        ReturnExceedsUse = "return_exceeds_use",
        /// The destination file exists.
        FileExists = "file_exists",
        /// The account at the registry is full.
        Quota = "quota",
    }
}

text_enum! {
    /// Why a registry refuses a request (`details.reason`).
    UnauthorizedReason {
        /// There is no token where one is needed, or it is not valid.
        Token = "token",
        /// The token does not allow to publish.
        Scope = "scope",
        /// The package belongs to another account.
        Owner = "owner",
    }
}

text_enum! {
    /// Why a registry is of no use now (`details.reason`).
    UnavailableReason {
        /// It cannot be reached.
        Network = "network",
        /// Its answer is not one of a registry. Asking again does not help.
        Response = "response",
        /// It took too long.
        Timeout = "timeout",
        /// It got too many requests.
        Rate = "rate",
        /// It has no room for this request now.
        Busy = "busy",
    }
}

/// Reads the error object that another Buhin wrote. `None` when it is not one of a known code.
///
/// `retryable` has to be there, but follows from the code and the details as for any error.
pub fn from_wire(wire: &Value) -> Option<Error> {
    let wire = wire.as_object()?;
    wire.get("retryable")?.as_bool()?;
    let name = wire.get("code")?.as_str()?;
    let code = *CODES.iter().find(|code| code.as_str() == name)?;
    let mut error = Error::new(code, wire.get("message")?.as_str()?);
    if let Some(hint) = wire.get("hint") {
        error = error.with_hint(hint.as_str()?);
    }
    let none = Map::new();
    let details = match wire.get("details") {
        Some(details) => details.as_object()?,
        None => &none,
    };
    for (key, value) in details {
        error = error.with_detail(key, value);
    }
    let is_retryable = match code {
        ErrorCode::BUSY => true,
        UNAVAILABLE => details
            .get("reason")
            .is_none_or(|reason| *reason != UnavailableReason::Response.as_str()),
        _ => false,
    };
    Some(error.with_retryable(is_retryable))
}

/// Existing parts look like the one to be created.
pub fn possible_duplicate(candidates: impl Serialize) -> Error {
    Error::new(
        POSSIBLE_DUPLICATE,
        "the inventory already has a part that looks like this one",
    )
    .with_hint(
        "Use the id of the existing part, or send allow_duplicate: true only if this is a different component.",
    )
    .with_detail("candidates", candidates)
}

/// The record changed since the caller read it.
pub fn revision_conflict(expected: i64, actual: i64) -> Error {
    Error::new(
        REVISION_CONFLICT,
        format!("expected revision {expected}, but the current revision is {actual}"),
    )
    .with_hint("Read the record again, then repeat the update with its current revision.")
    .with_detail("expected", expected)
    .with_detail("actual", actual)
}

/// There is less stock than the request takes.
pub fn insufficient_stock(shortages: impl Serialize) -> Error {
    Error::new(
        INSUFFICIENT_STOCK,
        "there is not enough stock; nothing was changed",
    )
    .with_detail("shortages", shortages)
}

/// A registry cannot be reached, gives no usable answer or limits requests. Add `retry_after_s`
/// when it is known.
pub fn unavailable(reason: UnavailableReason, message: impl Into<String>) -> Error {
    Error::new(UNAVAILABLE, message)
        .with_detail("reason", reason)
        .with_retryable(reason != UnavailableReason::Response)
}

/// A registry needs a token, or refuses this one.
pub fn unauthorized(reason: UnauthorizedReason, message: impl Into<String>) -> Error {
    Error::new(UNAUTHORIZED, message).with_detail("reason", reason)
}

/// The value at the JSON pointer `pointer` makes a package unusable.
pub fn package_invalid(pointer: &str, message: impl Into<String>) -> Error {
    Error::new(PACKAGE_INVALID, message).with_detail("pointer", pointer)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn codes_match_the_architecture_table() {
        let expected = [
            ("invalid_input", 2),
            ("unknown_op", 2),
            ("idempotency_key_required", 2),
            ("not_found", 3),
            ("conflict", 4),
            ("possible_duplicate", 4),
            ("revision_conflict", 4),
            ("idempotency_conflict", 4),
            ("insufficient_stock", 4),
            ("busy", 5),
            ("unavailable", 5),
            ("unauthorized", 1),
            ("package_invalid", 1),
            ("io", 1),
            ("store", 1),
            ("internal", 1),
        ];
        let actual: Vec<_> = CODES
            .iter()
            .map(|code| (code.as_str(), code.exit_code()))
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn reasons_are_the_documented_sets() {
        let names: Vec<_> = ConflictReason::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(
            names,
            [
                "unique_key",
                "archived",
                "return_exceeds_use",
                "file_exists",
                "quota"
            ]
        );
        let names: Vec<_> = UnauthorizedReason::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(names, ["token", "scope", "owner"]);
        let names: Vec<_> = UnavailableReason::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(names, ["network", "response", "timeout", "rate", "busy"]);
    }

    #[test]
    fn only_what_can_pass_by_itself_is_retryable() {
        for reason in UnavailableReason::ALL {
            let error = unavailable(*reason, "m");
            let expected = *reason != UnavailableReason::Response;
            assert_eq!(error.retryable(), expected, "{reason:?}");
        }
        for code in CODES {
            for (reason, expected) in [
                // The reason counts for `unavailable` only.
                ("response", *code == ErrorCode::BUSY),
                ("network", matches!(*code, ErrorCode::BUSY | UNAVAILABLE)),
            ] {
                let wire = json!({
                    "code": code.as_str(), "message": "m", "details": {"reason": reason},
                    "retryable": false,
                });
                assert_eq!(from_wire(&wire).unwrap().retryable(), expected, "{code:?}");
            }
        }
    }

    #[test]
    fn each_constructor_sets_its_code_and_details() {
        let cases = [
            (
                Error::invalid_input("name", "m"),
                "invalid_input",
                json!({"field": "name"}),
            ),
            (Error::unknown_op(), "unknown_op", json!({})),
            (
                Error::idempotency_key_required("x"),
                "idempotency_key_required",
                json!({}),
            ),
            (
                Error::not_found("part", 7),
                "not_found",
                json!({"kind": "part", "id": "7"}),
            ),
            (
                Error::conflict(ConflictReason::UniqueKey.as_str(), "m")
                    .with_detail("existing", ["a"]),
                "conflict",
                json!({"reason": "unique_key", "existing": ["a"]}),
            ),
            (
                possible_duplicate(["a"]),
                "possible_duplicate",
                json!({"candidates": ["a"]}),
            ),
            (
                revision_conflict(1, 2),
                "revision_conflict",
                json!({"expected": 1, "actual": 2}),
            ),
            (
                Error::idempotency_conflict(),
                "idempotency_conflict",
                json!({}),
            ),
            (
                insufficient_stock(["a"]),
                "insufficient_stock",
                json!({"shortages": ["a"]}),
            ),
            (Error::busy(), "busy", json!({})),
            (
                unavailable(UnavailableReason::Timeout, "m"),
                "unavailable",
                json!({"reason": "timeout"}),
            ),
            (
                unauthorized(UnauthorizedReason::Owner, "m"),
                "unauthorized",
                json!({"reason": "owner"}),
            ),
            (
                package_invalid("/parts/0", "m"),
                "package_invalid",
                json!({"pointer": "/parts/0"}),
            ),
            (Error::io("m"), "io", json!({})),
            (
                Error::store("too_new", "m"),
                "store",
                json!({"reason": "too_new"}),
            ),
            (Error::internal("m"), "internal", json!({})),
        ];
        assert_eq!(cases.len(), CODES.len());
        for (error, code, details) in cases {
            assert_eq!(error.code().as_str(), code);
            assert_eq!(json!(error.details()), details, "{code}");
        }
    }

    #[test]
    fn serializes_to_the_error_object() {
        assert_eq!(
            json!(
                unavailable(UnavailableReason::Rate, "too many requests")
                    .with_detail("retry_after_s", 3)
            ),
            json!({
                "code": "unavailable",
                "message": "too many requests",
                "details": {"reason": "rate", "retry_after_s": 3},
                "retryable": true,
            })
        );
        assert_eq!(
            json!(unauthorized(
                UnauthorizedReason::Scope,
                "the token cannot publish"
            )),
            json!({
                "code": "unauthorized",
                "message": "the token cannot publish",
                "details": {"reason": "scope"},
                "retryable": false,
            })
        );
    }

    #[test]
    fn reads_back_every_error_it_writes() {
        for code in CODES {
            let bare = Error::new(*code, "m");
            let full = bare
                .clone()
                .with_hint("h")
                .with_detail("reason", "response")
                .with_detail("ids", ["a"]);
            let retryable = |error: Error, reason| {
                let is_retryable = match *code {
                    UNAVAILABLE => reason != Some("response"),
                    code => code == ErrorCode::BUSY,
                };
                error.with_retryable(is_retryable)
            };
            for error in [retryable(bare, None), retryable(full, Some("response"))] {
                assert_eq!(from_wire(&json!(error)), Some(error));
            }
        }
    }

    #[test]
    fn retryable_is_not_taken_from_the_wire() {
        for (code, expected) in [("busy", true), ("io", false)] {
            let wire = json!({"code": code, "message": "m", "retryable": !expected});
            assert_eq!(from_wire(&wire).unwrap().retryable(), expected);
        }
    }

    #[test]
    fn what_is_not_an_error_object_gives_no_error() {
        let valid = json!({
            "code": "io", "message": "m", "hint": "h", "details": {}, "retryable": false,
        });
        assert!(from_wire(&valid).is_some());
        for (field, wrong) in [
            ("code", json!("new_code")),
            ("code", json!("IO")),
            ("code", json!(1)),
            ("message", json!(null)),
            ("hint", json!(["h"])),
            ("details", json!([])),
            ("retryable", json!("no")),
        ] {
            let mut wire = valid.clone();
            wire[field] = wrong;
            assert_eq!(from_wire(&wire), None, "{wire}");
        }
        for field in ["code", "message", "retryable"] {
            let mut wire = valid.clone();
            wire.as_object_mut().unwrap().remove(field);
            assert_eq!(from_wire(&wire), None, "{wire}");
        }
        for wire in [json!(null), json!("io"), json!(["io", "m", "h", {}, false])] {
            assert_eq!(from_wire(&wire), None, "{wire}");
        }
    }
}

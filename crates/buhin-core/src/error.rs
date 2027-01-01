//! The error type every operation returns (ARCHITECTURE section 6).

use std::fmt::Display;

use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::text::text_enum;

/// The result of anything in this crate that can fail.
pub type Result<T, E = Error> = std::result::Result<T, E>;

text_enum! {
    /// The stable error codes.
    ErrorCode {
        /// The input breaks a rule.
        InvalidInput = "invalid_input",
        /// There is no such operation in this interface.
        UnknownOp = "unknown_op",
        /// The operation requires a key and got none.
        IdempotencyKeyRequired = "idempotency_key_required",
        /// Nothing has the given id.
        NotFound = "not_found",
        /// The request conflicts with the current state.
        Conflict = "conflict",
        /// An existing part looks like the new one.
        PossibleDuplicate = "possible_duplicate",
        /// The record changed since it was read.
        RevisionConflict = "revision_conflict",
        /// The key was used with a different input.
        IdempotencyConflict = "idempotency_conflict",
        /// There is less stock than requested.
        InsufficientStock = "insufficient_stock",
        /// The store was locked for too long.
        Busy = "busy",
        /// A registry cannot be reached, gives no usable answer or limits requests.
        Unavailable = "unavailable",
        /// A registry needs a token, or refuses this one.
        Unauthorized = "unauthorized",
        /// The `.buhin` file is malformed or oversized.
        PackageInvalid = "package_invalid",
        /// A path given by the caller, or a file of the store, could not be read or written.
        Io = "io",
        /// The store cannot be used.
        Store = "store",
        /// A bug.
        Internal = "internal",
    }
}

impl ErrorCode {
    /// The exit code of the command line for this error.
    pub fn exit_code(self) -> u8 {
        match self {
            Self::InvalidInput | Self::UnknownOp | Self::IdempotencyKeyRequired => 2,
            Self::NotFound => 3,
            Self::Conflict
            | Self::PossibleDuplicate
            | Self::RevisionConflict
            | Self::IdempotencyConflict
            | Self::InsufficientStock => 4,
            Self::Busy | Self::Unavailable => 5,
            Self::Unauthorized | Self::PackageInvalid | Self::Io | Self::Store | Self::Internal => {
                1
            }
        }
    }
}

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

text_enum! {
    /// Why the store cannot be used (`details.reason`).
    StoreReason {
        /// The database belongs to another program.
        NotABuhinStore = "not_a_buhin_store",
        /// A newer version of Buhin created the store.
        TooNew = "too_new",
        /// A newer version of Buhin upgraded the store while it was open.
        Upgraded = "upgraded",
        /// The stored data is damaged.
        Corrupt = "corrupt",
    }
}

/// An error with a stable code, a message and, where useful, a hint and details.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    code: ErrorCode,
    message: String,
    hint: Option<String>,
    details: Map<String, Value>,
}

impl Error {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            details: Map::new(),
        }
    }

    /// Reads the error object that another Buhin wrote. `None` when it is not one of a known code.
    ///
    /// `retryable` has to be there, but follows from the code and the details as for any error.
    pub fn from_wire(wire: &Value) -> Option<Self> {
        let wire = wire.as_object()?;
        wire.get("retryable")?.as_bool()?;
        Some(Self {
            code: ErrorCode::from_name(wire.get("code")?.as_str()?)?,
            message: wire.get("message")?.as_str()?.to_owned(),
            hint: match wire.get("hint") {
                Some(hint) => Some(hint.as_str()?.to_owned()),
                None => None,
            },
            details: match wire.get("details") {
                Some(details) => details.as_object()?.clone(),
                None => Map::new(),
            },
        })
    }

    /// The value of the input field `field` breaks a rule.
    pub fn invalid_input(field: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message).with_detail("field", field)
    }

    /// No operation has this name.
    pub fn unknown_op(op: &str) -> Self {
        Self::new(
            ErrorCode::UnknownOp,
            format!("there is no operation named `{op}` in this interface"),
        )
    }

    /// The operation was called without the idempotency key it requires.
    pub fn idempotency_key_required(op: &str) -> Self {
        Self::new(
            ErrorCode::IdempotencyKeyRequired,
            format!("`{op}` requires an idempotency_key"),
        )
        .with_hint("Send a new unique idempotency_key; reuse it only to retry the same call.")
    }

    /// Nothing of this kind (`part`, `project`, …) has this id.
    pub fn not_found(kind: &str, id: impl Display) -> Self {
        let id = id.to_string();
        Self::new(ErrorCode::NotFound, format!("there is no {kind} `{id}`"))
            .with_detail("kind", kind)
            .with_detail("id", id)
    }

    /// The request conflicts with the current state. Add `existing` to a `UniqueKey` conflict.
    pub fn conflict(reason: ConflictReason, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Conflict, message).with_detail("reason", reason)
    }

    /// Existing parts look like the one to be created.
    pub fn possible_duplicate(candidates: impl Serialize) -> Self {
        Self::new(
            ErrorCode::PossibleDuplicate,
            "the inventory already has a part that looks like this one",
        )
        .with_hint(
            "Use the id of the existing part, or send allow_duplicate: true only if this is a different component.",
        )
        .with_detail("candidates", candidates)
    }

    /// The record changed since the caller read it.
    pub fn revision_conflict(expected: i64, actual: i64) -> Self {
        Self::new(
            ErrorCode::RevisionConflict,
            format!("expected revision {expected}, but the current revision is {actual}"),
        )
        .with_hint("Read the record again, then repeat the update with its current revision.")
        .with_detail("expected", expected)
        .with_detail("actual", actual)
    }

    /// The idempotency key was already used with a different input.
    pub fn idempotency_conflict() -> Self {
        Self::new(
            ErrorCode::IdempotencyConflict,
            "this idempotency_key was already used with a different input",
        )
        .with_hint("Use a new idempotency_key for a new request.")
    }

    /// There is less stock than the request takes.
    pub fn insufficient_stock(shortages: impl Serialize) -> Self {
        Self::new(
            ErrorCode::InsufficientStock,
            "there is not enough stock; nothing was changed",
        )
        .with_detail("shortages", shortages)
    }

    /// The store stayed locked for too long.
    pub fn busy() -> Self {
        Self::new(ErrorCode::Busy, "the store is locked by another process")
            .with_hint("Send the same call again.")
    }

    /// A registry cannot be reached, gives no usable answer or limits requests. Add
    /// `retry_after_s` when it is known.
    pub fn unavailable(reason: UnavailableReason, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unavailable, message).with_detail("reason", reason)
    }

    /// A registry needs a token, or refuses this one.
    pub fn unauthorized(reason: UnauthorizedReason, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unauthorized, message).with_detail("reason", reason)
    }

    /// The value at the JSON pointer `pointer` makes a package unusable.
    pub fn package_invalid(pointer: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::PackageInvalid, message).with_detail("pointer", pointer)
    }

    /// A path given by the caller, or a file of the store, could not be read or written.
    pub fn io(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Io, message)
    }

    /// The store cannot be used.
    pub fn store(reason: StoreReason, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Store, message).with_detail("reason", reason)
    }

    /// A bug in Buhin.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    /// Says what the caller should do next.
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Adds one entry to `details`.
    pub fn with_detail(mut self, key: &str, value: impl Serialize) -> Self {
        // An error must not fail to build, so an unserializable detail becomes its reason.
        let value =
            serde_json::to_value(value).unwrap_or_else(|error| Value::String(error.to_string()));
        self.details.insert(key.to_owned(), value);
        self
    }

    /// The stable code.
    pub fn code(&self) -> ErrorCode {
        self.code
    }

    /// What went wrong.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// What to do next.
    pub fn hint(&self) -> Option<&str> {
        self.hint.as_deref()
    }

    /// Structured facts about the error; empty when there are none.
    pub fn details(&self) -> &Map<String, Value> {
        &self.details
    }

    /// Whether the same call can succeed later without any change.
    pub fn retryable(&self) -> bool {
        match self.code {
            ErrorCode::Busy => true,
            ErrorCode::Unavailable => self
                .details
                .get("reason")
                .is_none_or(|reason| *reason != UnavailableReason::Response.as_str()),
            _ => false,
        }
    }
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct ErrorObject<'a> {
            code: ErrorCode,
            message: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            hint: Option<&'a str>,
            #[serde(skip_serializing_if = "Map::is_empty")]
            details: &'a Map<String, Value>,
            retryable: bool,
        }
        ErrorObject {
            code: self.code,
            message: &self.message,
            hint: self.hint(),
            details: &self.details,
            retryable: self.retryable(),
        }
        .serialize(serializer)
    }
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
        let actual: Vec<_> = ErrorCode::ALL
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
        let names: Vec<_> = StoreReason::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(
            names,
            ["not_a_buhin_store", "too_new", "upgraded", "corrupt"]
        );
    }

    #[test]
    fn enum_names_agree_with_serde() {
        for code in ErrorCode::ALL {
            assert_eq!(json!(code), json!(code.as_str()));
            assert_eq!(ErrorCode::from_name(code.as_str()), Some(*code));
        }
        assert_eq!(ErrorCode::from_name("BUSY"), None);
    }

    #[test]
    fn only_what_can_pass_by_itself_is_retryable() {
        for reason in UnavailableReason::ALL {
            let error = Error::unavailable(*reason, "m");
            let expected = *reason != UnavailableReason::Response;
            assert_eq!(error.retryable(), expected, "{reason:?}");
        }
        for code in ErrorCode::ALL {
            // The reason counts for `unavailable` only.
            let error = Error::new(*code, "m").with_detail("reason", "response");
            assert_eq!(error.retryable(), *code == ErrorCode::Busy, "{code:?}");
            let error = Error::new(*code, "m").with_detail("reason", "network");
            let expected = matches!(code, ErrorCode::Busy | ErrorCode::Unavailable);
            assert_eq!(error.retryable(), expected, "{code:?}");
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
            (Error::unknown_op("x"), "unknown_op", json!({})),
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
                Error::conflict(ConflictReason::UniqueKey, "m").with_detail("existing", ["a"]),
                "conflict",
                json!({"reason": "unique_key", "existing": ["a"]}),
            ),
            (
                Error::possible_duplicate(["a"]),
                "possible_duplicate",
                json!({"candidates": ["a"]}),
            ),
            (
                Error::revision_conflict(1, 2),
                "revision_conflict",
                json!({"expected": 1, "actual": 2}),
            ),
            (
                Error::idempotency_conflict(),
                "idempotency_conflict",
                json!({}),
            ),
            (
                Error::insufficient_stock(["a"]),
                "insufficient_stock",
                json!({"shortages": ["a"]}),
            ),
            (Error::busy(), "busy", json!({})),
            (
                Error::unavailable(UnavailableReason::Timeout, "m"),
                "unavailable",
                json!({"reason": "timeout"}),
            ),
            (
                Error::unauthorized(UnauthorizedReason::Owner, "m"),
                "unauthorized",
                json!({"reason": "owner"}),
            ),
            (
                Error::package_invalid("/parts/0", "m"),
                "package_invalid",
                json!({"pointer": "/parts/0"}),
            ),
            (Error::io("m"), "io", json!({})),
            (
                Error::store(StoreReason::TooNew, "m"),
                "store",
                json!({"reason": "too_new"}),
            ),
            (Error::internal("m"), "internal", json!({})),
        ];
        assert_eq!(cases.len(), ErrorCode::ALL.len());
        for (error, code, details) in cases {
            assert_eq!(error.code().as_str(), code);
            assert_eq!(json!(error.details()), details, "{code}");
        }
    }

    #[test]
    fn serializes_to_the_error_object() {
        assert_eq!(
            json!(Error::io("cannot read the file")),
            json!({"code": "io", "message": "cannot read the file", "retryable": false})
        );
        assert_eq!(
            json!(Error::invalid_input("name", "too long").with_hint("Shorten it.")),
            json!({
                "code": "invalid_input",
                "message": "too long",
                "hint": "Shorten it.",
                "details": {"field": "name"},
                "retryable": false,
            })
        );
        assert_eq!(json!(Error::busy())["retryable"], json!(true));
        assert_eq!(
            json!(
                Error::unavailable(UnavailableReason::Rate, "too many requests")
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
            json!(Error::unauthorized(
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
        for code in ErrorCode::ALL {
            let bare = Error::new(*code, "m");
            let full = bare
                .clone()
                .with_hint("h")
                .with_detail("reason", "response")
                .with_detail("ids", ["a"]);
            for error in [bare, full] {
                assert_eq!(Error::from_wire(&json!(error)), Some(error));
            }
        }
    }

    #[test]
    fn retryable_is_not_taken_from_the_wire() {
        for (code, expected) in [("busy", true), ("io", false)] {
            let wire = json!({"code": code, "message": "m", "retryable": !expected});
            assert_eq!(Error::from_wire(&wire).unwrap().retryable(), expected);
        }
    }

    #[test]
    fn what_is_not_an_error_object_gives_no_error() {
        let valid = json!({
            "code": "io", "message": "m", "hint": "h", "details": {}, "retryable": false,
        });
        assert!(Error::from_wire(&valid).is_some());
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
            assert_eq!(Error::from_wire(&wire), None, "{wire}");
        }
        for field in ["code", "message", "retryable"] {
            let mut wire = valid.clone();
            wire.as_object_mut().unwrap().remove(field);
            assert_eq!(Error::from_wire(&wire), None, "{wire}");
        }
        for wire in [json!(null), json!("io"), json!(["io", "m", "h", {}, false])] {
            assert_eq!(Error::from_wire(&wire), None, "{wire}");
        }
    }

    #[test]
    fn displays_its_message() {
        let error: Box<dyn std::error::Error> = Box::new(Error::io("cannot read the file"));
        assert_eq!(error.to_string(), "cannot read the file");
    }
}

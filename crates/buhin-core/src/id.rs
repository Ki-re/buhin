//! Typed ids. Each is a UUID, version 7 when Buhin creates it.

use std::fmt;
use std::str::FromStr;

use uuid::{NoContext, Uuid};

use crate::error::{Error, Result};
use crate::text::string_serde;
use crate::time::Timestamp;

/// Any of the typed ids, for code that creates one without naming which.
pub trait Id: Sized {
    /// A new id with this time.
    fn generate(at: Timestamp) -> Self;
}

fn new_uuid(at: Timestamp) -> Uuid {
    // A clock set before 1970 must not stop a write: the random bits keep the id unique.
    let millis = u64::try_from(at.unix_millis()).unwrap_or(0);
    let nanos = u32::try_from(millis % 1000 * 1_000_000).unwrap_or(0);
    Uuid::new_v7(uuid::Timestamp::from_unix(NoContext, millis / 1000, nanos))
}

fn parse_uuid(field: &str, text: &str) -> Result<Uuid> {
    Uuid::try_parse(text)
        .ok()
        // The parser also takes braces, URNs, capitals and text without hyphens.
        .filter(|uuid| uuid.to_string() == text)
        .ok_or_else(|| {
            Error::invalid_input(
                field,
                format!("`{field}` must be a UUID in lowercase with hyphens"),
            )
        })
}

macro_rules! ids {
    ($($(#[$meta:meta])* $name:ident = $field:literal;)+) => {$(
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Uuid);

        impl $name {
            /// A new id. Inside an operation the time comes from the transaction.
            pub fn new(at: Timestamp) -> Self {
                Self(new_uuid(at))
            }
        }

        impl Id for $name {
            fn generate(at: Timestamp) -> Self {
                Self::new(at)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = Error;

            fn from_str(text: &str) -> Result<Self> {
                parse_uuid($field, text).map(Self)
            }
        }

        string_serde!($name, { "type": "string", "format": "uuid" });
    )+};
}

ids! {
    /// Identifies a part.
    PartId = "part_id";
    /// Identifies an offer.
    OfferId = "offer_id";
    /// Identifies a supplier.
    SupplierId = "supplier_id";
    /// Identifies a project.
    ProjectId = "project_id";
    /// Identifies an attachment.
    AttachmentId = "attachment_id";
    /// Identifies a stock movement.
    MovementId = "movement_id";
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;

    const TEXT: &str = "0193f1c0-0000-7000-8000-000000000001";

    #[test]
    fn new_ids_are_version_7_with_the_given_time() {
        let at: Timestamp = "2026-12-24T10:00:00.123Z".parse().unwrap();
        let id = PartId::new(at);
        assert_eq!(id.0.get_version_num(), 7);
        let (secs, nanos) = id.0.get_timestamp().unwrap().to_unix();
        assert_eq!(
            secs * 1000 + u64::from(nanos / 1_000_000),
            u64::try_from(at.unix_millis()).unwrap()
        );
        assert_ne!(id, PartId::new(at));
    }

    #[test]
    fn a_time_before_1970_still_gives_an_id() {
        let at = "1960-01-01T00:00:00Z".parse().unwrap();
        assert_ne!(PartId::new(at), PartId::new(at));
    }

    #[test]
    fn text_and_json_round_trip() {
        let id: PartId = TEXT.parse().unwrap();
        assert_eq!(id.to_string(), TEXT);
        assert_eq!(json!(id), json!(TEXT));
        assert_eq!(serde_json::from_value::<PartId>(json!(TEXT)).unwrap(), id);
    }

    #[test]
    fn malformed_ids_are_invalid_input() {
        for text in [
            "",
            "42",
            "0193f1c0-0000-7000-8000-00000000000",
            "0193f1c0000070008000000000000001",
            "{0193f1c0-0000-7000-8000-000000000001}",
            "urn:uuid:0193f1c0-0000-7000-8000-000000000001",
            "0193F1C0-0000-7000-8000-000000000001",
            " 0193f1c0-0000-7000-8000-000000000001",
        ] {
            let error = text.parse::<OfferId>().unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput, "{text}");
            assert_eq!(error.details()["field"], "offer_id");
            assert!(serde_json::from_value::<OfferId>(json!(text)).is_err());
        }
    }

    #[test]
    fn schema_is_a_uuid_string() {
        let schema = schemars::SchemaGenerator::default().subschema_for::<MovementId>();
        assert_eq!(json!(schema), json!({"type": "string", "format": "uuid"}));
    }
}

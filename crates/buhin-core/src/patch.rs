//! Fields of an update: absent keeps the value, `null` clears it, anything else sets it.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::Visitor;
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser};

/// A clearable field of an update.
///
/// Declare every field of this type with
/// `#[serde(default, skip_serializing_if = "Patch::is_keep")]`. Without `default` an absent
/// field is a "missing field" error, and without `skip_serializing_if` serializing `Keep` is an
/// error, so a forgotten attribute never clears a value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Patch<T> {
    /// The field was absent.
    #[default]
    Keep,
    /// The field was `null`.
    Clear,
    /// The field had a value.
    Set(T),
}

impl<T> Patch<T> {
    /// Whether the field was absent.
    pub fn is_keep(&self) -> bool {
        matches!(self, Self::Keep)
    }

    /// Changes `target` as the patch says.
    pub fn apply_to(self, target: &mut Option<T>) {
        match self {
            Self::Keep => {}
            Self::Clear => *target = None,
            Self::Set(value) => *target = Some(value),
        }
    }
}

impl<T: Serialize> Serialize for Patch<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Keep => Err(ser::Error::custom(
                "a Patch field needs skip_serializing_if = \"Patch::is_keep\"",
            )),
            Self::Clear => serializer.serialize_none(),
            Self::Set(value) => serializer.serialize_some(value),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Patch<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PatchVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for PatchVisitor<T> {
            type Value = Patch<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a value or null")
            }

            fn visit_newtype_struct<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Patch<T>, D::Error> {
                Ok(Option::deserialize(deserializer)?.map_or(Patch::Clear, Patch::Set))
            }
        }

        // Serde turns an absent field into `None` for a type that asks for an option. Asking
        // for a newtype first makes it report the field as missing instead.
        deserializer.deserialize_newtype_struct("Patch", PatchVisitor(PhantomData))
    }
}

impl<T: JsonSchema> JsonSchema for Patch<T> {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Option::<T>::schema_name()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Option::<T>::json_schema(generator)
    }
}

/// Deserializes an update field that cannot be cleared: absent keeps, `null` is an error.
///
/// Declare the field as `Option<T>` with
/// `#[serde(default, deserialize_with = "non_null", skip_serializing_if = "Option::is_none")]`
/// and `#[schemars(with = "T")]`.
pub fn non_null<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[cfg(test)]
mod tests {
    use schemars::generate::SchemaSettings;
    use serde_json::{Value, json};

    use super::*;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct Update {
        #[serde(default, skip_serializing_if = "Patch::is_keep")]
        mpn: Patch<String>,
        #[serde(
            default,
            deserialize_with = "non_null",
            skip_serializing_if = "Option::is_none"
        )]
        #[schemars(with = "String")]
        name: Option<String>,
    }

    #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    struct Input {
        patch: Update,
    }

    #[test]
    fn absent_null_and_value_differ_and_round_trip() {
        for (json, mpn) in [
            (json!({}), Patch::Keep),
            (json!({"mpn": null}), Patch::Clear),
            (json!({"mpn": "NE555"}), Patch::Set("NE555".to_owned())),
        ] {
            let update: Update = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(update.mpn, mpn);
            assert_eq!(json!(update), json);
            // The text deserializer is a different implementation from the one for `Value`.
            let update: Update = serde_json::from_str(&json.to_string()).unwrap();
            assert_eq!(update.mpn, mpn);
        }
    }

    #[test]
    fn a_forgotten_attribute_is_an_error_not_a_clear() {
        #[derive(Debug, Serialize, Deserialize)]
        struct Forgot {
            mpn: Patch<String>,
        }
        let error = serde_json::from_value::<Forgot>(json!({})).unwrap_err();
        assert_eq!(error.to_string(), "missing field `mpn`");
        assert!(serde_json::to_value(Forgot { mpn: Patch::Keep }).is_err());
    }

    #[test]
    fn applies_to_an_option() {
        for (patch, expected) in [
            (Patch::Keep, Some(1)),
            (Patch::Clear, None),
            (Patch::Set(2), Some(2)),
        ] {
            let mut target = Some(1);
            patch.apply_to(&mut target);
            assert_eq!(target, expected);
        }
    }

    #[test]
    fn errors_name_the_path_of_the_field() {
        for field in ["name", "mpn"] {
            let input = json!({"patch": {field: 5}});
            let error = serde_path_to_error::deserialize::<_, Input>(input).unwrap_err();
            assert_eq!(error.path().to_string(), format!("patch.{field}"));
        }
        let input = json!({"patch": {"name": null}});
        let error = serde_path_to_error::deserialize::<_, Input>(input).unwrap_err();
        assert_eq!(error.path().to_string(), "patch.name");
        assert!(error.to_string().contains("null"), "{error}");
    }

    #[test]
    fn non_null_keeps_or_sets() {
        let update: Update = serde_json::from_value(json!({})).unwrap();
        assert_eq!(update.name, None);
        let update: Update = serde_json::from_value(json!({"name": "Timer"})).unwrap();
        assert_eq!(update.name.as_deref(), Some("Timer"));
    }

    #[test]
    fn schema_is_optional_without_default() {
        for inline in [false, true] {
            let generator = SchemaSettings::draft2020_12()
                .with(|settings| settings.inline_subschemas = inline)
                .into_generator();
            let schema: Value = json!(generator.into_root_schema_for::<Update>());
            assert_eq!(schema.get("required"), None);
            assert_eq!(
                schema["properties"],
                json!({"mpn": {"type": ["string", "null"]}, "name": {"type": "string"}})
            );
        }
    }
}

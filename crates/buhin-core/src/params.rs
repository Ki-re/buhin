//! Parameter resolution (SPEC R3): what an agent types for a parameter to what the store keeps.

use std::collections::BTreeMap;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::{Bound, PARAMS, UnitKind, resolve_param};
use crate::error::{Error, Result};
use crate::model::ParamValue;
use crate::units::Quantity;
use crate::validate;

const MAX_SUGGESTIONS: usize = 3;
/// Shorter names are part of too many words to mean anything.
const MIN_CONTAINED: usize = 3;

/// A parameter as it is stored and shown.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredParam {
    /// The canonical key.
    pub key: String,
    /// The canonical text, number and unit symbol.
    pub value: ParamValue,
    /// What to tell the caller, for a key that is not in the dictionary.
    pub warning: Option<String>,
}

/// The parameters of one input.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoredParams {
    /// Values by canonical key.
    pub values: BTreeMap<String, ParamValue>,
    /// What to tell the caller.
    pub warnings: Vec<String>,
}

/// What the value of one parameter has to be: `eq` alone, or a range from `min` to `max` with
/// both ends included.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParamFilter {
    /// The value itself. Texts are compared in any letter case.
    #[serde(default)]
    #[schemars(schema_with = "value_schema")]
    pub eq: Option<Value>,
    /// The lowest value of a range.
    #[serde(default)]
    #[schemars(schema_with = "value_schema")]
    pub min: Option<Value>,
    /// The highest value of a range.
    #[serde(default)]
    #[schemars(schema_with = "value_schema")]
    pub max: Option<Value>,
}

fn value_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "number", "boolean", "null"]})
}

/// What a stored parameter has to be to match a [`ParamFilter`].
#[derive(Debug, Clone, PartialEq)]
pub enum ParamMatch {
    /// Its text is this one, compared by `normalize::name_key`.
    Text(String),
    /// Its number is in this range, ends included.
    Number {
        /// The lowest number.
        min: Option<f64>,
        /// The highest number.
        max: Option<f64>,
    },
}

/// Resolves one parameter; `field` is what an error names in `details.field`.
pub fn resolve(field: &str, key: &str, value: &Value) -> Result<StoredParam> {
    let (known, value) = resolve_value(field, key, value)?;
    Ok(StoredParam {
        warning: known.is_none().then(|| unknown_key(key)),
        key: known.unwrap_or_else(|| key.to_owned()),
        value,
    })
}

/// The canonical key, `None` for one that is not in the dictionary, and the value to store.
fn resolve_value(field: &str, key: &str, value: &Value) -> Result<(Option<String>, ParamValue)> {
    if matches!(value, Value::Null | Value::Array(_) | Value::Object(_)) {
        return Err(
            Error::invalid_input(field, format!("`{key}` must have a single value"))
                .with_hint("Give a string, a number or true/false."),
        );
    }
    let given = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    validate::param_text(field, &given)?;

    let Some(param) = resolve_param(key) else {
        validate::param_key(field, key)?;
        let num = value.as_f64();
        let value = ParamValue {
            text: given,
            num,
            unit: num.map(|_| String::new()),
        };
        return Ok((None, value));
    };
    let key = param.key();
    let kind = param.def.kind;
    let value = if kind == UnitKind::Text {
        ParamValue {
            text: given,
            num: None,
            unit: None,
        }
    } else {
        let quantity = match value.as_f64() {
            Some(number) => Quantity::from_si(&key, kind, number),
            // A boolean ends here too: `true` is not a number.
            None => Quantity::parse(&key, kind, &given),
        }
        .map_err(|error| error.with_detail("field", field))?;
        let text = quantity.to_string();
        validate::param_text(field, &text)?;
        ParamValue {
            text,
            num: Some(quantity.si()),
            unit: Some(quantity.unit().to_owned()),
        }
    };
    Ok((Some(key), value))
}

/// Resolves the parameters of one part; an error names `<field>.<key>`.
pub fn resolve_all(field: &str, params: &BTreeMap<String, Value>) -> Result<StoredParams> {
    let (values, unknown) = resolve_values(field, params)?;
    let warnings = unknown.iter().map(|key| unknown_key(key)).collect();
    Ok(StoredParams { values, warnings })
}

/// Like [`resolve_all`], with the keys that are not in the dictionary in place of the warnings.
/// Making those takes long for many keys.
pub(crate) fn resolve_values(
    field: &str,
    params: &BTreeMap<String, Value>,
) -> Result<(BTreeMap<String, ParamValue>, Vec<String>)> {
    validate::param_count(field, params.len())?;
    let mut values = BTreeMap::new();
    let mut unknown = Vec::new();
    for (key, value) in params {
        let field = format!("{field}.{key}");
        let (known, value) = resolve_value(&field, key, value)?;
        if known.is_none() {
            unknown.push(key.clone());
        }
        let stored_key = known.unwrap_or_else(|| key.clone());
        if values.contains_key(&stored_key) {
            return Err(Error::invalid_input(
                &field,
                format!("`{key}` stands for `{stored_key}`, which the same input already gives"),
            )
            .with_hint("Give each parameter once, under its canonical key."));
        }
        values.insert(stored_key, value);
    }
    Ok((values, unknown))
}

/// Resolves a filter to the canonical key and what its value must be; `field` is what an error
/// names in `details.field`.
pub fn resolve_filter(
    field: &str,
    key: &str,
    filter: &ParamFilter,
) -> Result<(String, ParamMatch)> {
    let rejected = |rule: &str, hint: &str| {
        Error::invalid_input(field, format!("the filter for `{key}` {rule}")).with_hint(hint)
    };
    let resolved = |value: &Value| {
        resolve(field, key, value).map_err(|error| match error.hint() {
            // It names the keys that store a range, which is not how to search for one.
            Some(hint) => {
                let hint = format!("{hint} To search a range, send `min` and `max` in the filter.");
                error.with_hint(hint)
            }
            None => error,
        })
    };
    let bound = |value: &Option<Value>| -> Result<Option<(String, f64)>> {
        let Some(value) = value else { return Ok(None) };
        let param = resolved(value)?;
        let num = param.value.num.ok_or_else(|| {
            rejected(
                "has a `min` or `max` that is not a number",
                "Compare a text with `eq`. Under a key that is not in catalog_describe, give \
                 `min` and `max` as JSON numbers.",
            )
        })?;
        Ok(Some((param.key, num)))
    };
    match (&filter.eq, bound(&filter.min)?, bound(&filter.max)?) {
        (Some(value), None, None) => {
            let param = resolved(value)?;
            let matches = match param.value.num {
                Some(num) => ParamMatch::Number {
                    min: Some(num),
                    max: Some(num),
                },
                None => ParamMatch::Text(param.value.text),
            };
            Ok((param.key, matches))
        }
        (Some(_), ..) => Err(rejected(
            "has `eq` together with `min` or `max`",
            "Send `eq` for one value, or `min` and `max` for a range.",
        )),
        (None, Some((_, min)), Some((_, max))) if min > max => Err(rejected(
            "has a `min` above its `max`",
            "Swap the two values.",
        )),
        (None, min, max) => {
            let nums = ParamMatch::Number {
                min: min.as_ref().map(|(_, num)| *num),
                max: max.as_ref().map(|(_, num)| *num),
            };
            let (key, _) = min.or(max).ok_or_else(|| {
                rejected(
                    "is empty",
                    "Send `eq` for one value, or `min`, `max` or both for a range.",
                )
            })?;
            Ok((key, nums))
        }
    }
}

/// Resolves the filters of one search; an error names `<field>.<key>`.
pub(crate) fn resolve_filters(
    field: &str,
    filters: &BTreeMap<String, ParamFilter>,
) -> Result<Vec<(String, ParamMatch)>> {
    validate::param_count(field, filters.len())?;
    filters
        .iter()
        .map(|(key, filter)| resolve_filter(&format!("{field}.{key}"), key, filter))
        .collect()
}

fn unknown_key(key: &str) -> String {
    let known = closest_keys(key);
    let advice = if known.is_empty() {
        "`catalog_describe` lists the known keys".to_owned()
    } else {
        format!("the closest known keys are {}", known.join(", "))
    };
    format!("parameter `{key}` is not in the dictionary and is stored as given; {advice}")
}

/// Known keys that look like a misspelling, a part or an extension of `key`, best first.
fn closest_keys(key: &str) -> Vec<String> {
    let bounded = key
        .rsplit_once('_')
        .and_then(|(base, suffix)| Some((base, Bound::from_name(suffix)?)));
    let base = bounded.map_or(key, |(base, _)| base);
    let mut found: Vec<_> = PARAMS
        .iter()
        .filter_map(|def| {
            let distance = std::iter::once(&def.key)
                .chain(def.aliases)
                .filter_map(|name| {
                    let distance = edit_distance(base, name);
                    let contained = base.len().min(name.len()) >= MIN_CONTAINED
                        && (base.contains(name) || name.contains(base));
                    (contained || distance * 3 <= base.len()).then_some(distance)
                })
                .min()?;
            Some((distance, def))
        })
        .collect();
    found.sort_by_key(|(distance, _)| *distance);
    found
        .iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, def)| match bounded {
            Some((_, bound)) if def.kind.is_quantity() => {
                format!("`{}_{}`", def.key, bound.as_str())
            }
            _ => format!("`{}`", def.key),
        })
        .collect()
}

/// The number of letters to insert, delete or replace to turn one text into the other.
fn edit_distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (1..=b.chars().count()).collect();
    for (i, from) in a.chars().enumerate() {
        let mut diagonal = i;
        let mut left = i + 1;
        for (cell, to) in row.iter_mut().zip(b.chars()) {
            let replaced = diagonal + usize::from(from != to);
            diagonal = *cell;
            left = replaced.min(left + 1).min(diagonal + 1);
            *cell = left;
        }
    }
    row.last().copied().unwrap_or_else(|| a.chars().count())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;

    fn stored(key: &str, value: Value) -> StoredParam {
        resolve("params.x", key, &value).unwrap()
    }

    fn rejected(key: &str, value: Value) -> Error {
        let error = resolve("params.x", key, &value).unwrap_err();
        assert_eq!(error.code(), ErrorCode::INVALID_INPUT);
        assert_eq!(error.details()["field"], "params.x", "{key}: {value}");
        error
    }

    fn value(text: &str, num: Option<f64>, unit: Option<&str>) -> ParamValue {
        ParamValue {
            text: text.to_owned(),
            num,
            unit: unit.map(str::to_owned),
        }
    }

    #[test]
    fn known_keys_are_stored_canonically() {
        for (key, given, canonical, text, num, unit) in [
            (
                "R",
                json!("4k7"),
                "resistance",
                "4.7 kΩ",
                Some(4700.0),
                Some("Ω"),
            ),
            (
                "resistance",
                json!(4700),
                "resistance",
                "4.7 kΩ",
                Some(4700.0),
                Some("Ω"),
            ),
            (
                "cap",
                json!("0.1uF"),
                "capacitance",
                "100 nF",
                Some(1e-7),
                Some("F"),
            ),
            (
                "c",
                json!(1e-7),
                "capacitance",
                "100 nF",
                Some(1e-7),
                Some("F"),
            ),
            (
                "vcc_max",
                json!("5V"),
                "supply_voltage_max",
                "5 V",
                Some(5.0),
                Some("V"),
            ),
            (
                "VDD_MIN",
                json!(1.8),
                "supply_voltage_min",
                "1.8 V",
                Some(1.8),
                Some("V"),
            ),
            (
                "iq_typ",
                json!("20uA"),
                "quiescent_current_typ",
                "20 µA",
                Some(2e-5),
                Some("A"),
            ),
            (
                "temperature_min",
                json!(-40),
                "temperature_min",
                "-40 °C",
                Some(-40.0),
                Some("°C"),
            ),
            (
                "tol",
                json!("±5%"),
                "tolerance",
                "5 %",
                Some(5.0),
                Some("%"),
            ),
            ("hfe", json!("100"), "gain", "100", Some(100.0), Some("")),
            ("gain", json!(100.0), "gain", "100", Some(100.0), Some("")),
            ("colour", json!("Red "), "color", "Red ", None, None),
            ("flash", json!(512), "flash_size", "512", None, None),
            ("material", json!(true), "material", "true", None, None),
        ] {
            let param = stored(key, given);
            assert_eq!(param.key, canonical);
            assert_eq!(param.value, value(text, num, unit), "{key}");
            assert_eq!(param.warning, None);
        }
    }

    #[test]
    fn unknown_keys_are_stored_as_given_with_a_warning() {
        for (given, expected) in [
            (json!(" 4k7 "), value(" 4k7 ", None, None)),
            (json!(1.5), value("1.5", Some(1.5), Some(""))),
            (json!(7), value("7", Some(7.0), Some(""))),
            (json!(false), value("false", None, None)),
        ] {
            let param = stored("flavour", given);
            assert_eq!(param.key, "flavour");
            assert_eq!(param.value, expected);
            assert_eq!(
                param.warning.unwrap(),
                "parameter `flavour` is not in the dictionary and is stored as given; \
                 `catalog_describe` lists the known keys"
            );
        }
        let warning = stored("resistence", json!("4k7")).warning.unwrap();
        assert!(warning.contains("`resistence`"));
        assert!(warning.contains("closest known keys are `resistance`"));
    }

    #[test]
    fn suggests_the_closest_keys() {
        for (key, first) in [
            ("resistence", Some("`resistance`")),
            ("resistence_max", Some("`resistance_max`")),
            ("gain_max", Some("`gain`")),
            ("forward_volts", Some("`forward_voltage`")),
            ("rated_max_voltage", Some("`voltage_rating`")),
            ("vceo_v", Some("`collector_emitter_voltage`")),
            ("zz", None),
        ] {
            assert_eq!(
                closest_keys(key).first().map(String::as_str),
                first,
                "{key}"
            );
        }
        assert_eq!(closest_keys("voltage").len(), MAX_SUGGESTIONS);
    }

    #[test]
    fn edit_distances() {
        for (a, b, distance) in [
            ("", "", 0),
            ("abc", "", 3),
            ("", "abc", 3),
            ("kitten", "sitting", 3),
            ("flaw", "lawn", 2),
            ("abc", "abc", 0),
        ] {
            assert_eq!(edit_distance(a, b), distance, "{a} {b}");
        }
    }

    #[test]
    fn rejects_what_is_not_one_value() {
        for key in ["resistance", "gain", "color", "flavour"] {
            for given in [json!(null), json!([1]), json!({"text": "1"})] {
                assert!(rejected(key, given).hint().is_some());
            }
            rejected(key, json!("a".repeat(201)));
        }
        for given in [json!("abc"), json!(true), json!(-1), json!("")] {
            assert!(rejected("r", given).hint().unwrap().contains("4k7"));
        }
        for given in [json!("many"), json!(true), json!("")] {
            rejected("gain", given);
        }
        // The canonical text would be too long.
        rejected("resistance", json!(1e300));
        for key in ["", "Flavour", "a b", "1a", &"a".repeat(65)] {
            rejected(key, json!("x"));
        }
    }

    #[test]
    fn a_range_points_to_the_bound_keys() {
        let error = rejected("vcc_max", json!("3.3-5V"));
        let hint = error.hint().unwrap();
        for key in [
            "supply_voltage_min",
            "supply_voltage_max",
            "supply_voltage_typ",
        ] {
            assert!(hint.contains(&format!("`{key}`")), "{hint}");
        }
    }

    fn filter(value: Value) -> ParamFilter {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn filters_resolve_like_values() {
        let range = |min, max| ParamMatch::Number { min, max };
        for (key, given, canonical, expected) in [
            (
                "R",
                json!({"min": "1k"}),
                "resistance",
                range(Some(1e3), None),
            ),
            (
                "cap",
                json!({"max": "0.1uF", "eq": null}),
                "capacitance",
                range(None, Some(1e-7)),
            ),
            (
                "vcc_max",
                json!({"min": 3.3, "max": "5V"}),
                "supply_voltage_max",
                range(Some(3.3), Some(5.0)),
            ),
            (
                "resistance",
                json!({"min": "1k", "max": 1000}),
                "resistance",
                range(Some(1e3), Some(1e3)),
            ),
            (
                "ohms",
                json!({"eq": "4k7"}),
                "resistance",
                range(Some(4700.0), Some(4700.0)),
            ),
            (
                "colour",
                json!({"eq": "Red"}),
                "color",
                ParamMatch::Text("Red".to_owned()),
            ),
            (
                "flavour",
                json!({"eq": "4k7"}),
                "flavour",
                ParamMatch::Text("4k7".to_owned()),
            ),
            (
                "flavour",
                json!({"eq": 7}),
                "flavour",
                range(Some(7.0), Some(7.0)),
            ),
            (
                "flavour",
                json!({"max": 7}),
                "flavour",
                range(None, Some(7.0)),
            ),
        ] {
            let resolved = resolve_filter("params.x", key, &filter(given.clone())).unwrap();
            assert_eq!(resolved, (canonical.to_owned(), expected), "{key}: {given}");
        }
    }

    #[test]
    fn filters_that_say_nothing_clear_are_rejected() {
        for (key, given, hint) in [
            ("r", json!({}), "Send `eq`"),
            ("r", json!({"min": null}), "Send `eq`"),
            ("r", json!({"eq": "1k", "min": "1k"}), "Send `eq`"),
            ("r", json!({"eq": "1k", "max": "1k"}), "Send `eq`"),
            ("r", json!({"min": "2k", "max": "1k"}), "Swap"),
            ("color", json!({"min": "red"}), "`eq`"),
            ("color", json!({"max": 5}), "`eq`"),
            ("flavour", json!({"min": "4k7"}), "JSON numbers"),
            ("r", json!({"eq": "many"}), "4k7"),
            ("r", json!({"eq": "1k-2k"}), "send `min` and `max`"),
            ("r", json!({"min": "many"}), "4k7"),
            ("r", json!({"max": [1]}), "a string"),
        ] {
            let error = resolve_filter("params.x", key, &filter(given.clone())).unwrap_err();
            assert_eq!(error.code(), ErrorCode::INVALID_INPUT, "{given}");
            assert_eq!(error.details()["field"], "params.x", "{given}");
            assert!(error.hint().unwrap().contains(hint), "{given}: {error}");
        }
        let error = resolve_filter("params.x", "No Key", &filter(json!({"eq": 1}))).unwrap_err();
        assert_eq!(error.details()["field"], "params.x");
        assert!(serde_json::from_value::<ParamFilter>(json!({"equals": 1})).is_err());
    }

    fn map(value: Value) -> BTreeMap<String, Value> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn resolves_a_whole_map() {
        let params = map(json!({"r": "10k", "vcc_min": 3, "vcc_max": "5V", "flavour": "sweet"}));
        let stored = resolve_all("params", &params).unwrap();
        let keys: Vec<_> = stored.values.keys().collect();
        assert_eq!(
            keys,
            [
                "flavour",
                "resistance",
                "supply_voltage_max",
                "supply_voltage_min"
            ]
        );
        assert_eq!(stored.values["resistance"].text, "10 kΩ");
        assert_eq!(stored.warnings.len(), 1);
        assert_eq!(
            resolve_all("params", &BTreeMap::new()).unwrap(),
            StoredParams::default()
        );
    }

    #[test]
    fn values_alone_are_those_of_the_whole_result() {
        let params =
            map(json!({"zest": 2, "r": "10k", "vcc_min": 3, "flavour": "sweet", "mpq": true}));
        let stored = resolve_all("params", &params).unwrap();
        let (values, unknown) = resolve_values("params", &params).unwrap();
        assert_eq!(values, stored.values);
        assert_eq!(unknown, ["flavour", "mpq", "zest"]);
        let warnings: Vec<_> = unknown.iter().map(|key| unknown_key(key)).collect();
        assert_eq!(stored.warnings, warnings);
        for (key, value) in &params {
            let one = resolve("params", key, value).unwrap();
            assert_eq!(values[&one.key], one.value);
            assert_eq!(one.warning.is_some(), unknown.contains(key), "{key}");
        }
    }

    #[test]
    fn a_map_error_names_the_parameter() {
        for (params, field) in [
            (
                json!({"r": "10k", "resistance": "10k"}),
                "params.resistance",
            ),
            (json!({"R": "10k", "r": "10k"}), "params.r"),
            (json!({"vcc_max": 5, "vdd_max": 5}), "params.vdd_max"),
            (json!({"c": "x"}), "params.c"),
        ] {
            let error = resolve_all("params", &map(params)).unwrap_err();
            assert_eq!(error.code(), ErrorCode::INVALID_INPUT);
            assert_eq!(error.details()["field"], field);
        }
        let of = |count| (0..count).map(|i| (format!("k{i}"), json!(i))).collect();
        assert!(resolve_all("params", &of(100)).is_ok());
        let error = resolve_all("params", &of(101)).unwrap_err();
        assert_eq!(error.details()["field"], "params");
    }

    proptest! {
        /// A package carries the canonical text, so importing it must give the same row.
        #[test]
        fn canonical_text_resolves_to_itself(
            index in 0..PARAMS.len(),
            number in 0.0..1e12_f64,
        ) {
            let first = stored(PARAMS[index].key, json!(number));
            prop_assert_eq!(stored(&first.key, json!(first.value.text)), first);
        }
    }
}

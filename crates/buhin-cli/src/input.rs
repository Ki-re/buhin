//! The input of an operation from `--json`, `--json-file`, stdin and `key=value`.

use std::collections::BTreeSet;
use std::io::{self, Read};

use buhin_core::op::Operation;
use buhin_core::{Error, Result};
use serde_json::{Map, Value};

use crate::args::OpArgs;

/// The JSON input with the `key=value` arguments merged over it.
pub fn read(args: &OpArgs, operation: &Operation) -> Result<Value> {
    let mut input = json_input(args)?;
    let mut given = BTreeSet::new();
    for argument in &args.fields {
        let Some((key, text)) = argument.split_once('=') else {
            return Err(Error::invalid_input(
                "arguments",
                format!("`{argument}` is not a key=value argument"),
            )
            .with_hint(format!(
                "Write key=value. Run `buhin schema {}` for the fields.",
                operation.name
            )));
        };
        if !given.insert(key) {
            return Err(Error::invalid_input(
                key,
                format!("`{key}` is given more than once"),
            ));
        }
        input.insert(key.to_owned(), value(operation, key, text)?);
    }
    Ok(Value::Object(input))
}

fn json_input(args: &OpArgs) -> Result<Map<String, Value>> {
    let text = match (&args.json, &args.json_file) {
        (None, None) => return Ok(Map::new()),
        (Some(text), _) if text != "-" => text.clone(),
        (Some(_), _) => {
            let mut text = String::new();
            io::stdin()
                .read_to_string(&mut text)
                .map_err(|error| Error::io(format!("cannot read stdin: {error}")))?;
            text
        }
        (None, Some(path)) => std::fs::read_to_string(path).map_err(|error| {
            Error::io(format!("cannot read `{}`: {error}", path.display()))
                .with_hint("Pass --json-file a readable UTF-8 file.")
        })?,
    };
    // Some editors and shells start UTF-8 text with a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(text).map_err(|error| {
        Error::invalid_input("json", format!("the input is not a JSON object: {error}")).with_hint(
            "Some shells strip the quotes from an argument. Send the JSON on stdin with \
             `--json -`, or from a file with `--json-file`.",
        )
    })
}

/// The text itself where the schema accepts a string, else the JSON value it spells.
fn value(operation: &Operation, key: &str, text: &str) -> Result<Value> {
    let schema = operation
        .input_schema
        .get("properties")
        .and_then(|properties| properties.get(key));
    // The registry reports a field it does not know better than a JSON error would.
    if schema.is_none_or(accepts_string) {
        return Ok(text.into());
    }
    serde_json::from_str(text).map_err(|error| {
        Error::invalid_input(key, format!("`{key}` is not a JSON value: {error}")).with_hint(
            format!(
                "Run `buhin schema {}` for the type of `{key}`. If the shell changes the quotes, \
                 send the input on stdin with `--json -`.",
                operation.name
            ),
        )
    })
}

/// Whether a string can be valid for this schema.
fn accepts_string(schema: &Value) -> bool {
    let branches = schema.get("anyOf").or_else(|| schema.get("oneOf"));
    if let Some(Value::Array(branches)) = branches {
        return branches.iter().any(accepts_string);
    }
    match schema.get("type") {
        Some(Value::Array(types)) => types.iter().any(|name| name == "string"),
        Some(name) => name == "string",
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use buhin_core::Buhin;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_string_is_accepted_wherever_the_schema_lists_it() {
        for (schema, expected) in [
            (json!({"type": "string"}), true),
            (json!({"type": ["string", "null"]}), true),
            (
                json!({"anyOf": [{"type": "integer"}, {"type": "string"}]}),
                true,
            ),
            (
                json!({"oneOf": [{"type": "string", "const": "a"}, {"type": "null"}]}),
                true,
            ),
            (json!({"description": "anything"}), true),
            (json!({"type": "integer"}), false),
            (json!({"type": ["integer", "null"]}), false),
            (json!({"type": "boolean"}), false),
            (json!({"type": "object", "properties": {}}), false),
            (
                json!({"anyOf": [{"type": "object"}, {"type": "null"}]}),
                false,
            ),
        ] {
            assert_eq!(accepts_string(&schema), expected, "{schema}");
        }
    }

    #[test]
    fn every_input_field_of_the_registry_is_a_string_or_json() {
        for operation in Buhin::registry().iter() {
            let properties = operation
                .input_schema
                .get("properties")
                .and_then(Value::as_object);
            for (key, schema) in properties.into_iter().flatten() {
                let expected = if accepts_string(schema) {
                    json!("7805")
                } else {
                    json!(7805)
                };
                assert_eq!(value(operation, key, "7805").unwrap(), expected, "{key}");
            }
        }
        let create = Buhin::registry().get("part_create").unwrap();
        assert_eq!(value(create, "mpn", "7805").unwrap(), json!("7805"));
        assert_eq!(value(create, "initial_stock", "5").unwrap(), json!(5));
        assert_eq!(value(create, "tags", "[\"a\"]").unwrap(), json!(["a"]));
        assert_eq!(value(create, "dimensions", "{}").unwrap(), json!({}));
        let error = value(create, "tags", "[a]").unwrap_err();
        assert!(error.hint().unwrap().contains("`--json -`"));
        let add = Buhin::registry().get("stock_add").unwrap();
        assert_eq!(value(add, "unit_cost", "1.20").unwrap(), json!("1.20"));
    }
}

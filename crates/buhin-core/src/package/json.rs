//! A value of the manifest that has not been read yet, together with its JSON pointer.
//!
//! The manifest is read one level at a time, so every error can name the offending value, and
//! what a hostile file repeats or adds is counted or skipped without being kept in memory.
//!
//! No error repeats text of the file, because agents read errors: a message is a fixed text, and a
//! pointer has only names this crate knows and list indices.

use serde::de::{DeserializeOwned, IgnoredAny};

use crate::error::{self, Error, Result};

/// The text between two values. The syntax has been checked, so nothing else needs telling apart.
const BETWEEN: [char; 6] = [' ', '\t', '\n', '\r', ',', ':'];

/// The JSON text of one value; empty when the value is absent.
pub(super) struct Json<'a> {
    text: &'a str,
    pointer: String,
}

impl<'a> Json<'a> {
    /// The whole document, once its syntax is known to be valid.
    pub(super) fn document(bytes: &'a [u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| error::package_invalid("", "manifest.json is not UTF-8 text"))?;
        serde_json::from_str::<IgnoredAny>(text).map_err(|error| {
            let (line, column) = (error.line(), error.column());
            let message = format!("manifest.json is not valid JSON at line {line} column {column}");
            error::package_invalid("", message)
        })?;
        Ok(Self {
            text: text.trim_start_matches(BETWEEN),
            pointer: String::new(),
        })
    }

    pub(super) fn text(&self) -> &'a str {
        self.text
    }

    pub(super) fn pointer(&self) -> &str {
        &self.pointer
    }

    /// The error that this value breaks a rule.
    pub(super) fn invalid(&self, rule: &str) -> Error {
        error::package_invalid(&self.pointer, format!("`{}` {rule}", self.pointer))
    }

    /// Applies a rule of `validate.rs`, or one of its form.
    pub(super) fn check(&self, rule: impl FnOnce(&str) -> Result<()>) -> Result<()> {
        rule(&self.pointer).map_err(|error| {
            // A rule for a list can name one of its entries.
            let field = error
                .details()
                .get("field")
                .and_then(|field| field.as_str());
            error::package_invalid(field.unwrap_or(&self.pointer), error.message())
        })
    }

    pub(super) fn is_null_or_absent(&self) -> bool {
        matches!(self.text, "" | "null")
    }

    pub(super) fn require(&self) -> Result<()> {
        if self.text.is_empty() {
            return Err(self.invalid("is missing"));
        }
        Ok(())
    }

    /// The value, which must be present. `rule` says what a `T` looks like.
    pub(super) fn parse<T: DeserializeOwned>(&self, rule: &str) -> Result<T> {
        self.require()?;
        // The reason of the parser quotes the value.
        serde_json::from_str(self.text).map_err(|_| self.invalid(rule))
    }

    /// The value, or the default when it is absent.
    pub(super) fn parse_or_default<T: DeserializeOwned + Default>(&self, rule: &str) -> Result<T> {
        if self.text.is_empty() {
            return Ok(T::default());
        }
        self.parse(rule)
    }

    /// The named fields of this object; the others are ignored.
    pub(super) fn fields<const N: usize>(&self, names: [&str; N]) -> Result<[Self; N]> {
        let mut fields = names.map(|name| Self {
            text: "",
            pointer: self.child(name),
        });
        self.entries(|name, value| {
            let known = names.iter().position(|known| *known == name);
            if let Some(field) = known.and_then(|index| fields.get_mut(index)) {
                if !field.text.is_empty() {
                    return Err(field.invalid("occurs more than once"));
                }
                field.text = value;
            }
            Ok(())
        })?;
        Ok(fields)
    }

    /// Visits every entry of this object; an absent object has none.
    pub(super) fn entries(
        &self,
        mut visit: impl FnMut(String, &'a str) -> Result<()>,
    ) -> Result<()> {
        if self.text.is_empty() {
            return Ok(());
        }
        let Some(mut rest) = self.text.strip_prefix('{') else {
            return Err(self.invalid("must be an object"));
        };
        loop {
            rest = rest.trim_start_matches(BETWEEN);
            if rest.starts_with('}') {
                return Ok(());
            }
            let (key, after_key) = self.split_value(rest)?;
            let key = serde_json::from_str(key)
                .map_err(|_| self.invalid("has a key that is not valid text"))?;
            let (value, after_value) = self.split_value(after_key.trim_start_matches(BETWEEN))?;
            visit(key, value)?;
            rest = after_value;
        }
    }

    /// Reads every element of this list; an absent list is empty. `limit` gets the count so far.
    pub(super) fn list<T>(
        &self,
        limit: impl Fn(&str, usize) -> Result<()>,
        mut read: impl FnMut(&Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut list = Vec::new();
        if self.text.is_empty() {
            return Ok(list);
        }
        let Some(mut rest) = self.text.strip_prefix('[') else {
            return Err(self.invalid("must be a list"));
        };
        loop {
            rest = rest.trim_start_matches(BETWEEN);
            if rest.starts_with(']') {
                return Ok(list);
            }
            self.check(|pointer| limit(pointer, list.len() + 1))?;
            let (text, after) = self.split_value(rest)?;
            let pointer = self.child(&list.len().to_string());
            list.push(read(&Self { text, pointer })?);
            rest = after;
        }
    }

    /// The value of the entry `name` of this object. Errors repeat the name, so it must be a known
    /// one, of letters, digits and underscores.
    pub(super) fn entry(&self, name: &str, text: &'a str) -> Self {
        Self {
            text,
            pointer: self.child(name),
        }
    }

    fn child(&self, name: &str) -> String {
        format!("{}/{name}", self.pointer)
    }

    /// Splits `text` behind the value it starts with.
    fn split_value(&self, text: &'a str) -> Result<(&'a str, &'a str)> {
        let mut values = serde_json::Deserializer::from_str(text).into_iter::<IgnoredAny>();
        let is_value = matches!(values.next(), Some(Ok(_)));
        text.split_at_checked(values.byte_offset())
            .filter(|_| is_value)
            .ok_or_else(|| self.invalid("cannot be read"))
    }
}

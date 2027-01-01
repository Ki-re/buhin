//! Field limits and the URL rule (ARCHITECTURE section 4), for operation input and package import.
//!
//! `field` is the field name or JSON pointer that the error reports.

use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::error::{Error, Result};
use crate::money::Money;
use crate::normalize::{split_authority, strip_http, term_key};

const MAX_LINE: usize = 200;
const MAX_LONG_TEXT: usize = 10_000;
const MAX_TAGS: usize = 50;
const MAX_TAG: usize = 50;
const MAX_PARAM_KEY: usize = 64;
/// The largest `extra` as JSON text.
pub(crate) const MAX_EXTRA_BYTES: usize = 64 * 1024;
const MAX_EXTRA_LEVELS: usize = 32;
const MAX_URL: usize = 2_000;
const MAX_QUANTITY: i64 = 1_000_000_000;
const MAX_IDEMPOTENCY_KEY: usize = 128;
/// A token of hexadecimal digits has 128 bits from this length on.
const MIN_ACCESS_TOKEN: usize = 32;
const MAX_QUERY: usize = 500;
const MAX_QUERY_TERMS: usize = 20;

/// The largest attachment file in bytes.
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// The largest `limit` of a list.
pub const MAX_LIMIT: u32 = 500;

/// The most BOM lines set or removed in one call.
pub const MAX_BOM_LINES: usize = 500;

/// A name: 1 to 200 characters on one line, not blank.
pub fn name(field: &str, text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(invalid(field, "must not be empty").with_hint("Send the name it is known by."));
    }
    line(field, text)
}

/// A short text: at most 200 characters on one line.
pub fn line(field: &str, text: &str) -> Result<()> {
    if text.chars().any(char::is_control) {
        return Err(
            invalid(field, "must be a single line without control characters")
                .with_hint("Send it on one line, without control characters such as tabs."),
        );
    }
    max_chars(field, text, MAX_LINE).map_err(|error| error.with_hint("Send a shorter text."))
}

/// A description or note: at most 10 000 characters.
pub fn long_text(field: &str, text: &str) -> Result<()> {
    max_chars(field, text, MAX_LONG_TEXT)
}

/// A measure: finite and zero or more.
pub fn measure(field: &str, value: f64) -> Result<()> {
    if value.is_finite() && value >= 0.0 {
        return Ok(());
    }
    Err(invalid(field, "must be a finite number, zero or more"))
}

/// At most 200 mounting holes.
pub fn mounting_hole_count(field: &str, count: usize) -> Result<()> {
    max_entries(field, count, 200)
}

/// At most 50 tags of at most 50 characters.
pub fn tags(field: &str, tags: &[String]) -> Result<()> {
    max_entries(field, tags.len(), MAX_TAGS)
        .map_err(|error| error.with_hint("Send only the tags that help to find the part."))?;
    tags.iter().enumerate().try_for_each(|(index, tag)| {
        max_chars(&entry(field, index), tag, MAX_TAG)
            .map_err(|error| error.with_hint("Send a word or two per tag."))
    })
}

/// At most 100 parameters per part.
pub fn param_count(field: &str, count: usize) -> Result<()> {
    max_entries(field, count, 100).map_err(|error| error.with_hint("Send fewer parameters."))
}

/// A parameter key: `[a-z][a-z0-9_]{0,63}`.
pub fn param_key(field: &str, key: &str) -> Result<()> {
    let valid = key.len() <= MAX_PARAM_KEY
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if valid {
        return Ok(());
    }
    Err(invalid(
        field,
        "must start with a lowercase letter and have at most 64 lowercase letters, digits and underscores",
    ))
}

/// A parameter text: at most 200 characters.
pub fn param_text(field: &str, text: &str) -> Result<()> {
    max_chars(field, text, MAX_LINE)
}

/// Free-form data: at most 64 KiB as JSON, nested at most 32 levels deep with itself as the first.
pub fn extra(field: &str, extra: &Map<String, Value>) -> Result<()> {
    // First, because measuring the size recurses through every level.
    if extra
        .values()
        .any(|value| is_deeper_than(value, MAX_EXTRA_LEVELS - 1))
    {
        return Err(invalid(field, "must be nested at most 32 levels deep"));
    }
    let fits = serde_json::to_vec(extra).is_ok_and(|json| json.len() <= MAX_EXTRA_BYTES);
    if fits {
        return Ok(());
    }
    Err(invalid(field, "must be at most 64 KiB of JSON"))
}

/// A listing URL: `http` or `https`, a host, a numeric port if any, no user information, at most 2 000 characters.
pub fn url(field: &str, url: &str) -> Result<()> {
    max_chars(field, url, MAX_URL)
        .map_err(|error| error.with_hint("Send the address without its tracking parameters."))?;
    // Browsers drop some of these and read `\` as `/`, so the URL would not mean what it shows.
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err(invalid(
            field,
            "must not contain spaces, control characters or backslashes",
        )
        .with_hint("Write a space as `%20`, a backslash as `%5C`, and send nothing around it."));
    }
    let Some(rest) = strip_http(url) else {
        return Err(invalid(field, "must start with http:// or https://")
            .with_hint("Send the whole address, such as `https://example.com/item/1`."));
    };
    let (authority, _) = split_authority(rest);
    if authority.contains('@') {
        return Err(invalid(field, "must not contain a user name or password")
            .with_hint("Remove everything between `//` and `@`, and the `@`."));
    }
    let host_end = if authority.starts_with('[') {
        authority.find(']').map_or(0, |bracket| bracket + 1)
    } else {
        authority.find(':').unwrap_or(authority.len())
    };
    let (host, port) = authority.split_at(host_end);
    if !host.contains(char::is_alphanumeric) {
        return Err(
            invalid(field, "must name a host such as example.com or [::1]")
                .with_hint("Send the whole address, such as `https://example.com/item/1`."),
        );
    }
    let valid_port = port.is_empty()
        || port.strip_prefix(':').is_some_and(|digits| {
            (1..=5).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
        });
    if !valid_port {
        return Err(invalid(
            field,
            "must have only a port of 1 to 5 digits after its host",
        )
        .with_hint("Leave the port out, or write it as in `https://example.com:8080/item/1`."));
    }
    Ok(())
}

/// The access token of `buhin serve`: at least 32 printable ASCII characters. The error does not
/// repeat it.
pub fn access_token(field: &str, token: &str) -> Result<()> {
    if token.len() >= MIN_ACCESS_TOKEN && token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Ok(());
    }
    Err(Error::invalid_input(
        field,
        format!(
            "the token must be at least {MIN_ACCESS_TOKEN} printable ASCII characters without spaces"
        ),
    )
    .with_hint("Generate a random one, for example with `openssl rand -hex 32`."))
}

/// At most 100 offers per part.
pub fn offer_count(field: &str, count: usize) -> Result<()> {
    max_entries(field, count, 100)
}

/// At most 50 price breaks per offer.
pub fn price_break_count(field: &str, count: usize) -> Result<()> {
    max_entries(field, count, 50)
}

/// At most 200 attachments per part.
pub fn attachment_count(field: &str, count: usize) -> Result<()> {
    max_entries(field, count, 200)
}

/// A quantity: 1 to 1 000 000 000.
pub fn quantity(field: &str, quantity: i64) -> Result<()> {
    if (1..=MAX_QUANTITY).contains(&quantity) {
        return Ok(());
    }
    Err(invalid(field, "must be from 1 to 1000000000"))
}

/// A counted stock: 0 to 1 000 000 000.
pub fn quantity_or_zero(field: &str, count: i64) -> Result<()> {
    if (0..=MAX_QUANTITY).contains(&count) {
        return Ok(());
    }
    Err(invalid(field, "must be from 0 to 1000000000"))
}

/// An amount: at most 1 000 000 000 units. For amounts computed from input, such as unit price × pack.
pub fn amount(field: &str, amount: Money) -> Result<()> {
    if amount <= Money::MAX_INPUT {
        return Ok(());
    }
    Err(invalid(field, "must be at most 1000000000"))
}

/// An idempotency key: 1 to 128 printable ASCII characters.
pub fn idempotency_key(field: &str, key: &str) -> Result<()> {
    let valid = (1..=MAX_IDEMPOTENCY_KEY).contains(&key.len())
        && key.bytes().all(|b| matches!(b, b' '..=b'~'));
    if valid {
        return Ok(());
    }
    Err(invalid(
        field,
        "must be 1 to 128 printable ASCII characters",
    ))
}

/// The distinct terms of a search query by `term_key`, as they are first written.
pub(crate) fn query_terms(query: &str) -> Vec<&str> {
    let mut seen = HashSet::new();
    query
        // SQLite ends a text at NUL, so it cannot be part of a term.
        .split(|c: char| c.is_whitespace() || c == '\0')
        .filter(|term| !term.is_empty() && seen.insert(term_key(term)))
        .collect()
}

/// A search query: at most 500 characters and 20 distinct terms.
pub fn search_query(field: &str, query: &str) -> Result<()> {
    max_chars(field, query, MAX_QUERY)?;
    if query_terms(query).len() <= MAX_QUERY_TERMS {
        return Ok(());
    }
    Err(invalid(field, "must have at most 20 distinct terms"))
}

/// The `limit` of a list: 1 to 500.
pub fn limit(field: &str, limit: u32) -> Result<()> {
    if (1..=MAX_LIMIT).contains(&limit) {
        return Ok(());
    }
    Err(invalid(field, "must be from 1 to 500").with_hint("Read further pages with `offset`."))
}

/// The BOM lines set or removed in one call: 1 to 500.
pub fn bom_line_count(field: &str, count: usize) -> Result<()> {
    if (1..=MAX_BOM_LINES).contains(&count) {
        return Ok(());
    }
    Err(invalid(field, "must have 1 to 500 entries").with_hint("Send the rest in a further call."))
}

/// The size of an attachment file: at most 256 MiB.
pub fn file_size(field: &str, bytes: u64) -> Result<()> {
    if bytes <= MAX_FILE_BYTES {
        return Ok(());
    }
    Err(invalid(field, "must be a file of at most 256 MiB"))
}

/// A SHA-256 hash: 64 lowercase hexadecimal digits.
pub fn sha256(field: &str, hash: &str) -> Result<()> {
    if hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Ok(());
    }
    Err(invalid(field, "must be 64 lowercase hexadecimal digits"))
}

/// Whether objects and lists nest in `value` beyond `levels`. Goes no deeper than that itself.
fn is_deeper_than(value: &Value, levels: usize) -> bool {
    let Some(below) = levels.checked_sub(1) else {
        return value.is_object() || value.is_array();
    };
    match value {
        Value::Object(entries) => entries.values().any(|value| is_deeper_than(value, below)),
        Value::Array(items) => items.iter().any(|value| is_deeper_than(value, below)),
        _ => false,
    }
}

fn invalid(field: &str, rule: &str) -> Error {
    Error::invalid_input(field, format!("`{field}` {rule}"))
}

/// The name of a list entry, in the notation of the list's own name.
fn entry(field: &str, index: usize) -> String {
    if field.starts_with('/') {
        format!("{field}/{index}")
    } else {
        format!("{field}[{index}]")
    }
}

fn max_chars(field: &str, text: &str, max: usize) -> Result<()> {
    if text.chars().count() <= max {
        return Ok(());
    }
    Err(invalid(field, &format!("must be at most {max} characters")))
}

fn max_entries(field: &str, count: usize, max: usize) -> Result<()> {
    if count <= max {
        return Ok(());
    }
    Err(invalid(field, &format!("must have at most {max} entries")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;

    /// Checks the outcome, and that a rejection names the field.
    #[track_caller]
    fn check(result: Result<()>, valid: bool) {
        match result {
            Ok(()) => assert!(valid, "accepted an invalid value"),
            Err(error) => {
                assert!(!valid, "{error}");
                assert_eq!(error.code(), ErrorCode::InvalidInput);
                assert_eq!(error.details()["field"], "f");
            }
        }
    }

    #[test]
    fn names_and_lines() {
        // Characters are counted, not bytes.
        for (text, is_line, is_name) in [
            ("部".repeat(200), true, true),
            ("部".repeat(201), false, false),
            (String::new(), true, false),
            ("  ".to_owned(), true, false),
            ("a\nb".to_owned(), false, false),
            ("a\tb".to_owned(), false, false),
            ("a\u{85}b".to_owned(), false, false),
        ] {
            check(line("f", &text), is_line);
            check(name("f", &text), is_name);
        }
    }

    /// These are the rules an agent breaks with text it copied from elsewhere.
    #[test]
    fn a_rejected_text_is_told_what_to_send() {
        let long = "a".repeat(201);
        let url_of = |rest: &str| url("f", &format!("https://{rest}"));
        for result in [
            name("f", " "),
            name("f", &long),
            line("f", "a\nb"),
            line("f", &long),
            tags("f", &vec!["a".to_owned(); 51]),
            tags("f", std::slice::from_ref(&long)),
            param_count("f", 101),
            url("f", "example.com"),
            url_of("example.com/a b"),
            url_of("user@example.com"),
            url_of("/a"),
            url_of("example.com:http"),
            url_of(&"a".repeat(2_000)),
        ] {
            let error = result.unwrap_err();
            assert!(error.hint().is_some(), "{error}");
        }
        for text in ["a\tb", "a\nb"] {
            assert_eq!(
                line("f", text).unwrap_err().hint(),
                Some("Send it on one line, without control characters such as tabs.")
            );
        }
        assert_eq!(
            url_of(&"a".repeat(2_000)).unwrap_err().hint(),
            Some("Send the address without its tracking parameters.")
        );
    }

    #[test]
    fn long_texts() {
        check(long_text("f", &"é\n".repeat(5_000)), true);
        check(long_text("f", &"a".repeat(10_001)), false);
        check(param_text("f", &"é".repeat(200)), true);
        check(param_text("f", &"a".repeat(201)), false);
    }

    #[test]
    fn measures() {
        for (value, valid) in [
            (0.0, true),
            (2.54, true),
            (f64::MAX, true),
            (-0.1, false),
            (f64::NAN, false),
            (f64::INFINITY, false),
            (f64::NEG_INFINITY, false),
        ] {
            check(measure("f", value), valid);
        }
    }

    #[test]
    fn counts() {
        type Count = fn(&str, usize) -> Result<()>;
        let limits: [(Count, usize); 5] = [
            (mounting_hole_count, 200),
            (param_count, 100),
            (offer_count, 100),
            (price_break_count, 50),
            (attachment_count, 200),
        ];
        for (validate, max) in limits {
            check(validate("f", 0), true);
            check(validate("f", max), true);
            check(validate("f", max + 1), false);
        }
    }

    #[test]
    fn tag_lists() {
        check(tags("f", &vec!["é".repeat(50); 50]), true);
        check(tags("f", &vec!["a".to_owned(); 51]), false);
        // A tag that is too long is named itself, in the notation of the list's name.
        let list = ["a".to_owned(), "a".repeat(51)];
        for (field, entry) in [("tags", "tags[1]"), ("/parts/0/tags", "/parts/0/tags/1")] {
            let error = tags(field, &list).unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput);
            assert_eq!(error.details()["field"], entry);
        }
    }

    #[test]
    fn param_keys() {
        for key in ["r", "vgs_th", "a1_", &"a".repeat(64)] {
            check(param_key("f", key), true);
        }
        for key in [
            "",
            "1a",
            "_a",
            "A",
            "aB",
            "a-b",
            "a b",
            "é",
            &"a".repeat(65),
        ] {
            check(param_key("f", key), false);
        }
    }

    #[test]
    fn extra_size() {
        let extra_of = |len: usize| Map::from_iter([("k".to_owned(), json!("a".repeat(len)))]);
        // {"k":""} is eight bytes.
        check(extra("f", &extra_of(64 * 1024 - 8)), true);
        check(extra("f", &extra_of(64 * 1024 - 7)), false);
    }

    type Wrap = fn(Value) -> Value;

    fn in_object(value: Value) -> Value {
        Value::Object(Map::from_iter([("k".to_owned(), value)]))
    }

    fn in_array(value: Value) -> Value {
        Value::Array(vec![value])
    }

    /// An `extra` with `levels` levels, itself included, around `core`.
    fn nested(levels: usize, core: Value, wrappers: &[Wrap]) -> Map<String, Value> {
        let value = wrappers
            .iter()
            .cycle()
            .take(levels - 1)
            .fold(core, |value, wrap| wrap(value));
        // The shallow neighbours must not hide the deep entry.
        Map::from_iter([
            ("a".to_owned(), json!(1)),
            ("k".to_owned(), value),
            ("z".to_owned(), json!([])),
        ])
    }

    #[test]
    fn extra_depth() {
        let shapes: [&[Wrap]; 3] = [&[in_object], &[in_array], &[in_object, in_array]];
        for wrappers in shapes {
            check(extra("f", &nested(32, json!(1), wrappers)), true);
            check(extra("f", &nested(33, json!(1), wrappers)), false);
        }
        // An empty object or list is a level too.
        for empty in [json!({}), json!([])] {
            check(extra("f", &nested(31, empty.clone(), &[in_array])), true);
            check(extra("f", &nested(32, empty, &[in_array])), false);
        }
    }

    #[test]
    fn extra_depth_is_checked_before_the_size() {
        let oversized = json!("a".repeat(64 * 1024));
        let error = extra("f", &nested(33, oversized, &[in_array])).unwrap_err();
        assert!(error.message().contains("32 levels"), "{error}");
    }

    #[test]
    fn extreme_depth_does_not_exhaust_the_stack() {
        let mut deep = nested(100_000, json!(1), &[in_array]);
        check(extra("f", &deep), false);
        // Dropping it whole would recurse through every level.
        let mut value = deep.remove("k").unwrap();
        while let Value::Array(mut items) = value {
            value = items.pop().unwrap();
        }
    }

    #[test]
    fn urls() {
        for text in [
            "https://example.com",
            "HTTP://example.com:8080/a?b=c#d",
            "https://example.com/@user",
            "https://example.com?mail=a@example.com",
            "https://[::1]/a",
            "https://[::1]:8080",
            "https://例え:1",
            "https://example.com:65535?a",
            "https://例え.example/部品",
        ] {
            check(url("f", text), true);
        }
        for text in [
            "",
            "example.com",
            "//example.com",
            "ftp://example.com",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https:/example.com",
            "https://",
            "https:///a",
            "https://?a",
            "https://:80/",
            "https://.",
            "https://-_-/a",
            "https://...:80/",
            "https://[]/",
            "https://[::1",
            "https://[::1/a]",
            "https://[::1]a/",
            "https://[::1]:/",
            "https://example.com:",
            "https://example.com:/a",
            "https://example.com:http/",
            "https://example.com:+80",
            "https://example.com:123456",
            "https://example.com:80:80",
            "https://user@example.com",
            "https://user:secret@example.com/",
            "https://example.com\\@example.org/",
            "https://example.com/a b",
            " https://example.com",
            "https://example.com/\n",
            "java\nscript:alert(1)",
        ] {
            check(url("f", text), false);
        }
        let longest = format!("https://example.com/{}", "a".repeat(1_980));
        check(url("f", &longest), true);
        check(url("f", &(longest + "a")), false);
    }

    #[test]
    fn quantities_and_amounts() {
        for (value, positive, or_zero) in [
            (-1, false, false),
            (0, false, true),
            (1, true, true),
            (1_000_000_000, true, true),
            (1_000_000_001, false, false),
        ] {
            check(quantity("f", value), positive);
            check(quantity_or_zero("f", value), or_zero);
        }
        check(amount("f", Money::default()), true);
        check(amount("f", Money::MAX_INPUT), true);
        let over = Money::from_micros(Money::MAX_INPUT.micros() + 1).unwrap();
        check(amount("f", over), false);
    }

    #[test]
    fn idempotency_keys() {
        for key in ["k", "import 42/~", &"a".repeat(128)] {
            check(idempotency_key("f", key), true);
        }
        for key in ["", "a\n", "é", "\u{7f}", &"a".repeat(129)] {
            check(idempotency_key("f", key), false);
        }
    }

    #[test]
    fn search_queries() {
        check(search_query("f", ""), true);
        check(search_query("f", &"é".repeat(500)), true);
        check(search_query("f", &"a".repeat(501)), false);

        let terms: Vec<String> = (1..=20).map(|n| format!("é{n}")).collect();
        let query = terms.join(" \t");
        check(search_query("f", &query), true);
        // Another letter case is the same term, but in a short one for ASCII letters only.
        check(search_query("f", &format!("{query}\nÉ20")), true);
        check(search_query("f", &format!("{query}\nÉ1")), false);
        check(search_query("f", &format!("{query} é21")), false);
        // NUL separates terms too.
        check(search_query("f", &terms.join("\0")), true);
        check(
            search_query("f", &format!("{}\0é21", terms.join("\0"))),
            false,
        );
    }

    #[test]
    fn list_limits() {
        for (value, valid) in [(0, false), (1, true), (500, true), (501, false)] {
            let result = limit("f", value);
            if let Err(error) = &result {
                assert_eq!(error.hint(), Some("Read further pages with `offset`."));
            }
            check(result, valid);
        }
    }

    #[test]
    fn bom_line_counts() {
        for (count, valid) in [(0, false), (1, true), (500, true), (501, false)] {
            let result = bom_line_count("f", count);
            if let Err(error) = &result {
                assert_eq!(error.hint(), Some("Send the rest in a further call."));
            }
            check(result, valid);
        }
    }

    #[test]
    fn files_and_hashes() {
        check(file_size("f", MAX_FILE_BYTES), true);
        check(file_size("f", MAX_FILE_BYTES + 1), false);
        check(sha256("f", &"0a".repeat(32)), true);
        for hash in ["", &"0A".repeat(32), &"0a".repeat(31), &"é".repeat(32)] {
            check(sha256("f", hash), false);
        }
    }
}

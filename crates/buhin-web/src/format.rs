//! Values as the pages show them and as a form field takes them: DESIGN sections 6.1 and 6.2.

use std::fmt::Display;

use buhin_core::catalog::{UnitKind, resolve_param};
use buhin_core::model::{AttachmentKind, MovementReason, Offer, Project, ProjectStatus};
use buhin_core::money::{Currency, Money};
use buhin_core::params::{self, StoredParam};
use buhin_core::time::Timestamp;
use buhin_core::{Error, Result, normalize, validate};

/// A stock quantity: `1250 pcs`.
pub fn quantity(quantity: i64, unit: &str) -> String {
    with_unit(quantity, unit)
}

/// A stock change: `+100 pcs`, `−5 pcs`.
pub fn change(quantity: i64, unit: &str) -> String {
    let sign = match quantity {
        ..0 => "−",
        0 => "",
        1.. => "+",
    };
    with_unit(format_args!("{sign}{}", quantity.unsigned_abs()), unit)
}

/// A measure: `1.25 mm`.
pub fn dimension(value: f64, unit: &str) -> String {
    with_unit(value, unit)
}

/// An amount exactly as it is stored: `0.0021 USD`.
pub fn money(amount: Money, currency: &Currency) -> String {
    with_unit(amount, currency.as_str())
}

/// One amount for each currency, never a sum: `3.1 USD, 2.4 EUR`.
pub fn amounts(amounts: &[(Money, Currency)]) -> String {
    let amounts: Vec<_> = amounts.iter().map(|(a, c)| money(*a, c)).collect();
    amounts.join(", ")
}

/// What identifies an offer among those of its part: the supplier with the SKU, or with the
/// listing URL without its scheme (DESIGN section 3.8).
pub fn supplier_text(supplier: &str, sku: Option<&str>, url: Option<&str>) -> String {
    // A SKU such as `n/a` stands for none and can be that of several offers.
    let sku = sku.filter(|sku| normalize::sku_key(sku).is_some());
    let url = url.map(|url| url.split_once("://").map_or(url, |(_, rest)| rest));
    match sku.or(url) {
        Some(detail) => format!("{supplier}, {detail}"),
        None => supplier.to_owned(),
    }
}

/// A no-break space keeps the unit on the line of the number.
fn with_unit(value: impl Display, unit: &str) -> String {
    format!("{value}\u{a0}{unit}")
}

/// A file size in powers of 1000: `999 B`, `18.2 kB`, `1.5 MB`.
pub fn file_size(bytes: u64) -> String {
    let (unit, name) = match bytes {
        0..1_000 => return format!("{bytes} B"),
        // From here on kB would round to 1000.0.
        1_000..999_950 => (1_000, "kB"),
        _ => (1_000_000, "MB"),
    };
    let tenth = unit / 10;
    let tenths = bytes / tenth + u64::from(bytes % tenth >= tenth / 2);
    format!("{}.{} {name}", tenths / 10, tenths % 10)
}

/// A number of things: `1 part`, `2 parts`.
pub fn counted(number: u64, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// The name of a kind of file, for the list and for the select of the form that adds a file.
pub fn kind_label(kind: AttachmentKind) -> &'static str {
    match kind {
        AttachmentKind::Model3d => "3D model",
        AttachmentKind::Source => "Model source",
        AttachmentKind::Datasheet => "Datasheet",
        AttachmentKind::Image => "Image",
        AttachmentKind::Footprint => "Footprint",
        AttachmentKind::Symbol => "Symbol",
        AttachmentKind::Other => "Other",
    }
}

/// The name of the reason of a stock movement.
pub fn reason_label(reason: MovementReason) -> &'static str {
    match reason {
        MovementReason::Purchase => "Bought",
        MovementReason::Return => "Returned",
        MovementReason::Import => "Imported",
        MovementReason::Use => "Used",
        MovementReason::Broken => "Broken",
        MovementReason::Lost => "Lost",
        MovementReason::Adjust => "Adjusted",
    }
}

/// What tells the offers of a part apart: `Example Parts, C17414`.
pub fn offer_text(offer: &Offer) -> String {
    let text = supplier_text(&offer.supplier, offer.sku.as_deref(), offer.url.as_deref());
    let retired = if offer.retired { " (retired)" } else { "" };
    text + retired
}

/// What tells the projects apart: `Desk lamp (lamp)`.
pub fn project_text(project: &Project) -> String {
    let archived = match project.status {
        ProjectStatus::Active => "",
        ProjectStatus::Archived => ", archived",
    };
    format!("{} ({}{archived})", project.name, project.slug)
}

/// Reads a date, such as `2026-12-24`, as midnight UTC.
pub fn parse_date(field: &str, text: &str) -> Result<Timestamp> {
    format!("{}T00:00:00.000Z", text.trim())
        .parse()
        .map_err(|_| Error::invalid_input(field, "enter a date, for example 2026-12-24."))
}

/// Reads a stock quantity, with or without the unit of the part: `1250`, `1250 pcs`.
pub fn parse_quantity(field: &str, text: &str, unit: &str) -> Result<i64> {
    let text = text.trim();
    let number = text.strip_suffix(unit).unwrap_or(text);
    parse_whole(field, number).map_err(|error| {
        if number.contains(',') || is_digits(number.trim()) {
            return error;
        }
        let message = format!("enter a whole number, for example 100 or 100 {unit}.");
        Error::invalid_input(field, message)
    })
}

/// Reads a whole number.
pub fn parse_whole(field: &str, text: &str) -> Result<i64> {
    let text = text.trim();
    if text.contains(',') {
        let message = "a number has no comma. Enter only digits.";
        return Err(Error::invalid_input(field, message));
    }
    if !is_digits(text) {
        let message = "enter a whole number, for example 100.";
        return Err(Error::invalid_input(field, message));
    }
    // Only digits are left, so the one way to fail is a number that is too large.
    text.parse()
        .map_err(|_| Error::invalid_input(field, "this number is too large."))
}

/// Reads a measure.
pub fn parse_decimal(field: &str, text: &str) -> Result<f64> {
    let text = text.trim();
    no_decimal_comma(field, text)?;
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let number = text.parse::<f64>().ok();
    number
        .filter(|number| is_digits(whole) && is_digits(fraction) && number.is_finite())
        .ok_or_else(|| Error::invalid_input(field, "enter a number, for example 2.5."))
}

/// Reads an amount of money, without its currency.
pub fn parse_money(field: &str, text: &str) -> Result<Money> {
    let text = text.trim();
    no_decimal_comma(field, text)?;
    text.parse()
        .map_err(|error: Error| Error::invalid_input(field, error.message()))
}

/// Reads the value of a parameter. The operation's own error has its advice in a hint for agents.
pub fn parse_param(field: &str, key: &str, text: &str) -> Result<StoredParam> {
    params::resolve(field, key, &text.into()).map_err(|_| {
        let message = if validate::param_text(field, text).is_err() {
            format!("the value of “{key}” is too long. Enter at most 200 characters.")
        } else if let Some(param) = resolve_param(key) {
            let (value, examples) = value_words(param.def.kind);
            match text.contains(',') {
                true => format!(
                    "“{text}” has a comma. Use a point for decimals, for example {examples}."
                ),
                false => format!("“{text}” is not {value}. Write {examples}."),
            }
        } else {
            format!(
                "“{key}” cannot be a key. Start with a lowercase letter and use at most 64 \
                 lowercase letters, digits and underscores."
            )
        };
        Error::invalid_input(field, message)
    })
}

/// What a value of this kind is called, and two that can be typed.
fn value_words(kind: UnitKind) -> (&'static str, &'static str) {
    match kind {
        UnitKind::Resistance => ("a resistance", "4.7k or 4k7"),
        UnitKind::Capacitance => ("a capacitance", "100nF or 4n7"),
        UnitKind::Inductance => ("an inductance", "10uH or 4u7"),
        UnitKind::Voltage => ("a voltage", "3.3V or 3V3"),
        UnitKind::Current => ("a current", "1.5A or 20mA"),
        UnitKind::Power => ("a power", "0.25W or 1/4W"),
        UnitKind::Frequency => ("a frequency", "32.768kHz or 16MHz"),
        UnitKind::Length => ("a length", "2.54mm or 0.1in"),
        UnitKind::Temperature => ("a temperature", "85C or -40C"),
        UnitKind::Ratio => ("a percentage", "1% or 0.5%"),
        UnitKind::Charge => ("a charge", "2.6Ah or 2000mAh"),
        UnitKind::LuminousIntensity => ("a luminous intensity", "1.2cd or 300mcd"),
        UnitKind::RotationalSpeed => ("a rotational speed", "1200rpm or 1200"),
        UnitKind::Angle => ("an angle", "1.8° or 1.8"),
        UnitKind::Number | UnitKind::Text => ("a number", "100 or 0.5"),
    }
}

/// The entries of a line list with the numbers of their lines, from 1.
pub fn entries(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let lines = text.lines().enumerate();
    lines
        .map(|(index, line)| (index + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty())
}

fn no_decimal_comma(field: &str, text: &str) -> Result<()> {
    if text.contains(',') {
        let message = "use a point for decimals, not a comma, for example 2.5.";
        return Err(Error::invalid_input(field, message));
    }
    Ok(())
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use buhin_core::ErrorCode;
    use buhin_core::units::Quantity;

    use super::*;

    fn usd(amount: &str) -> (Money, Currency) {
        (amount.parse().unwrap(), "USD".parse().unwrap())
    }

    #[track_caller]
    fn assert_refused<T: std::fmt::Debug>(result: Result<T>, says: &str) {
        let error = result.unwrap_err();
        assert_eq!(error.code(), ErrorCode::INVALID_INPUT);
        assert_eq!(error.details()["field"], "some.field");
        assert!(error.message().contains(says), "{}", error.message());
    }

    #[test]
    fn shows_the_examples_of_the_design() {
        for (shown, expected) in [
            (quantity(1250, "pcs"), "1250\u{a0}pcs"),
            (quantity(0, "m"), "0\u{a0}m"),
            (change(100, "pcs"), "+100\u{a0}pcs"),
            (change(-5, "pcs"), "\u{2212}5\u{a0}pcs"),
            (change(0, "pcs"), "0\u{a0}pcs"),
            (change(i64::MIN, "g"), "\u{2212}9223372036854775808\u{a0}g"),
            (dimension(1.25, "mm"), "1.25\u{a0}mm"),
            (dimension(2.0, "mm"), "2\u{a0}mm"),
        ] {
            assert_eq!(shown, expected);
        }
    }

    #[test]
    fn an_error_of_a_parameter_says_what_to_type() {
        for (key, text, says) in [
            (
                "resistance",
                "4k7k",
                "“4k7k” is not a resistance. Write 4.7k or 4k7.",
            ),
            (
                "ohms",
                "4,7k",
                "“4,7k” has a comma. Use a point for decimals, for example 4.7k or 4k7.",
            ),
            (
                "nope!",
                "3",
                "“nope!” cannot be a key. Start with a lowercase letter",
            ),
            (
                "finish",
                &"x".repeat(201),
                "the value of “finish” is too long.",
            ),
        ] {
            assert_refused(parse_param("some.field", key, text), says);
        }
        assert_eq!(parse_param("f", "ohms", "4k7").unwrap().key, "resistance");
        for kind in UnitKind::ALL {
            let (_, examples) = value_words(*kind);
            for example in examples.split(" or ") {
                Quantity::parse("k", *kind, example).unwrap();
            }
        }
    }

    #[test]
    fn money_is_never_rounded_padded_or_added() {
        let (amount, currency) = usd("0.0021");
        assert_eq!(money(amount, &currency), "0.0021\u{a0}USD");
        let euro = ("2.40".parse().unwrap(), "EUR".parse().unwrap());
        assert_eq!(amounts(&[usd("3.1"), euro]), "3.1\u{a0}USD, 2.4\u{a0}EUR");
        assert_eq!(amounts(&[]), "");
    }

    #[test]
    fn writes_sizes_with_one_decimal() {
        for (bytes, size) in [
            (0, "0 B"),
            (999, "999 B"),
            (1_000, "1.0 kB"),
            (18_249, "18.2 kB"),
            (18_250, "18.3 kB"),
            (999_949, "999.9 kB"),
            (999_950, "1.0 MB"),
            (268_435_456, "268.4 MB"),
        ] {
            assert_eq!(file_size(bytes), size);
        }
    }

    #[test]
    fn counts_with_the_right_form() {
        for (number, text) in [(0, "0 parts"), (1, "1 part"), (2, "2 parts")] {
            assert_eq!(counted(number, "part", "parts"), text);
        }
    }

    #[test]
    fn an_offer_is_its_supplier_and_the_first_detail_it_has() {
        let url = Some("https://example.com/item/7?a=http://b");
        for (sku, url, expected) in [
            (Some("C17414"), url, "Example Parts, C17414"),
            (None, url, "Example Parts, example.com/item/7?a=http://b"),
            (
                None,
                Some("HTTP://example.com"),
                "Example Parts, example.com",
            ),
            (None, None, "Example Parts"),
        ] {
            assert_eq!(supplier_text("Example Parts", sku, url), expected);
        }
    }

    #[test]
    fn names_every_kind_and_reason() {
        let kinds: Vec<_> = AttachmentKind::ALL.iter().map(|k| kind_label(*k)).collect();
        assert_eq!(
            kinds.join(", "),
            "3D model, Model source, Datasheet, Image, Footprint, Symbol, Other"
        );
        let reasons: Vec<_> = MovementReason::ALL
            .iter()
            .map(|reason| reason_label(*reason))
            .collect();
        assert_eq!(
            reasons.join(", "),
            "Bought, Returned, Imported, Used, Broken, Lost, Adjusted"
        );
    }

    #[test]
    fn a_shown_quantity_can_be_typed_back() {
        for text in ["1250", " 1250 ", "1250 pcs", "1250\u{a0}pcs", "1250pcs"] {
            assert_eq!(parse_quantity("some.field", text, "pcs").unwrap(), 1250);
        }
        assert_eq!(parse_quantity("some.field", "007", "pcs").unwrap(), 7);
    }

    #[test]
    fn refuses_what_is_no_quantity() {
        for (text, says) in [
            ("", "100 pcs"),
            ("pcs", "100 pcs"),
            ("5 m", "100 pcs"),
            ("5 pcs pcs", "100 pcs"),
            ("-5", "100 pcs"),
            ("+5", "100 pcs"),
            ("1.5", "100 pcs"),
            ("1k", "100 pcs"),
            ("٣", "100 pcs"),
            ("1,250", "no comma"),
            ("1,250 pcs", "no comma"),
            ("99999999999999999999", "too large"),
        ] {
            assert_refused(parse_quantity("some.field", text, "pcs"), says);
        }
        assert_refused(parse_whole("some.field", "x"), "for example 100.");
    }

    #[test]
    fn reads_decimals_with_a_point_only() {
        assert_eq!(parse_decimal("some.field", " 2.50 ").unwrap(), 2.5);
        assert_eq!(parse_decimal("some.field", "7").unwrap(), 7.0);
        assert_refused(parse_decimal("some.field", "2,5"), "not a comma");
        let huge = "9".repeat(400);
        for text in [
            "", ".", "2.", ".5", "1e3", "-1", "+1", "NaN", "inf", "1.2.3", &huge,
        ] {
            assert_refused(parse_decimal("some.field", text), "for example 2.5");
        }
    }

    #[test]
    fn reads_amounts_and_names_the_field() {
        let amount = parse_money("some.field", " 0.0021 ").unwrap();
        assert_eq!(amount.micros(), 2_100);
        assert_refused(parse_money("some.field", "0,21"), "not a comma");
        assert_refused(parse_money("some.field", "-1"), "negative");
        assert_refused(parse_money("some.field", "0.21 USD"), "decimal");
    }

    #[test]
    fn offers_and_projects_are_told_apart() {
        let id = "0193f1c0-0000-7000-8000-000000000001";
        let offer = Offer {
            id: id.parse().unwrap(),
            supplier: "Example Parts".to_owned(),
            sku: Some("C17414".to_owned()),
            url: Some("https://example.com/item/7".to_owned()),
            currency: "USD".parse().unwrap(),
            pack_qty: 1,
            moq: 1,
            prices: Vec::new(),
            notes: String::new(),
            checked_at: None,
            retired: false,
        };
        assert_eq!(offer_text(&offer), "Example Parts, C17414");
        let placeholder = Offer {
            sku: Some("n/a".to_owned()),
            retired: true,
            ..offer.clone()
        };
        assert_eq!(
            offer_text(&placeholder),
            "Example Parts, example.com/item/7 (retired)"
        );
        let bare = Offer {
            sku: None,
            url: None,
            ..offer
        };
        assert_eq!(offer_text(&bare), "Example Parts");

        let at = "2026-12-24T10:00:00.000Z".parse().unwrap();
        let mut project = Project {
            id: id.parse().unwrap(),
            slug: "lamp".to_owned(),
            name: "Desk lamp".to_owned(),
            description: String::new(),
            currency: None,
            status: ProjectStatus::Active,
            revision: 1,
            created_at: at,
            updated_at: at,
        };
        assert_eq!(project_text(&project), "Desk lamp (lamp)");
        project.status = ProjectStatus::Archived;
        assert_eq!(project_text(&project), "Desk lamp (lamp, archived)");
    }

    #[test]
    fn reads_a_date_as_midnight() {
        let date = parse_date("some.field", " 2026-12-24 ").unwrap();
        assert_eq!(date.to_string(), "2026-12-24T00:00:00.000Z");
        for text in ["", "24.12.2026", "2026-02-30", "2026-12-24T10:00:00Z"] {
            assert_refused(parse_date("some.field", text), "for example 2026-12-24");
        }
    }

    #[test]
    fn a_line_list_counts_its_blank_lines() {
        let entries: Vec<_> = entries("\n a: 1 \n\n \nb: 2\n").collect();
        assert_eq!(entries, [(2, "a: 1"), (5, "b: 2")]);
    }
}

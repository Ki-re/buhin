//! Exact amounts of money.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Error, Result};
use crate::text::string_serde;

const MICROS_PER_UNIT: i64 = 1_000_000;
const FRACTION_DIGITS: usize = 6;

/// A non-negative amount in millionths of a currency unit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Money(i64);

impl Money {
    /// The largest amount accepted as input. A computed total may be larger.
    pub const MAX_INPUT: Self = Self(1_000_000_000 * MICROS_PER_UNIT);

    /// The amount of this many millionths; `None` when negative.
    pub fn from_micros(micros: i64) -> Option<Self> {
        (micros >= 0).then_some(Self(micros))
    }

    /// The amount in millionths of a currency unit.
    pub fn micros(self) -> i64 {
        self.0
    }

    /// The sum; `None` on overflow.
    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self)
    }

    /// The amount times a quantity; `None` on overflow or when the quantity is negative.
    pub fn checked_mul(self, quantity: i64) -> Option<Self> {
        self.mul_div_half_up(quantity, 1)
    }

    /// `self × quantity ÷ divisor`, rounded half-up once, for derived per-unit values.
    ///
    /// The product is exact, so it may exceed the range as long as the result does not.
    /// `None` when the result is out of range, `quantity` is negative or `divisor` is not positive.
    pub fn mul_div_half_up(self, quantity: i64, divisor: i64) -> Option<Self> {
        if quantity < 0 || divisor <= 0 {
            return None;
        }
        let product = i128::from(self.0) * i128::from(quantity);
        let divisor = i128::from(divisor);
        let round_up = product % divisor * 2 >= divisor;
        i64::try_from(product / divisor + i128::from(round_up))
            .ok()
            .map(Self)
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let units = self.0 / MICROS_PER_UNIT;
        let micros = self.0 % MICROS_PER_UNIT;
        if micros == 0 {
            return write!(f, "{units}");
        }
        let fraction = format!("{micros:0FRACTION_DIGITS$}");
        write!(f, "{units}.{}", fraction.trim_end_matches('0'))
    }
}

impl FromStr for Money {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let invalid = |message: &str| Error::invalid_input("amount", message);
        if text.starts_with('-') {
            return Err(invalid("an amount must not be negative"));
        }
        let (units, fraction) = text.split_once('.').unwrap_or((text, "0"));
        let is_digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        if !is_digits(units) || !is_digits(fraction) {
            return Err(invalid(
                "an amount must be a plain decimal number such as \"0.0021\"",
            ));
        }
        if fraction.len() > FRACTION_DIGITS {
            return Err(invalid(
                "an amount must have at most six digits after the decimal point",
            ));
        }
        // Only digits are left, so the one way to fail is a number that is too large.
        format!("{units}{fraction:0<FRACTION_DIGITS$}")
            .parse()
            .ok()
            .map(Self)
            .filter(|amount| *amount <= Self::MAX_INPUT)
            .ok_or_else(|| invalid("an amount must be at most 1000000000"))
    }
}

impl Serialize for Money {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AmountVisitor;

        impl Visitor<'_> for AmountVisitor {
            type Value = Money;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an amount as a decimal string such as \"0.0021\"")
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<Money, E> {
                text.parse().map_err(E::custom)
            }

            fn visit_u64<E: de::Error>(self, number: u64) -> Result<Money, E> {
                self.visit_str(&number.to_string())
            }

            fn visit_i64<E: de::Error>(self, number: i64) -> Result<Money, E> {
                self.visit_str(&number.to_string())
            }

            // `Display` for `f64` writes the shortest decimal that reads back as the same
            // number, never with an exponent: the digits the caller typed.
            fn visit_f64<E: de::Error>(self, number: f64) -> Result<Money, E> {
                self.visit_str(&number.to_string())
            }
        }

        deserializer.deserialize_any(AmountVisitor)
    }
}

impl schemars::JsonSchema for Money {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Money".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        if generator.contract().is_serialize() {
            return schemars::json_schema!({ "type": "string" });
        }
        schemars::json_schema!({
            "type": ["string", "number"],
            "description": "Amount as a decimal string such as \"0.0021\", at most six digits after the point",
        })
    }
}

/// A currency code: three ASCII capitals such as `USD`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Currency(String);

impl Currency {
    /// The three letters.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Currency {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        if text.len() == 3 && text.bytes().all(|b| b.is_ascii_uppercase()) {
            return Ok(Self(text.to_owned()));
        }
        Err(Error::invalid_input(
            "currency",
            "a currency must be three capital letters such as USD",
        ))
    }
}

string_serde!(Currency, { "type": "string", "pattern": "^[A-Z]{3}$" });

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::{Value, json};

    use super::*;
    use crate::error::ErrorCode;

    fn micros(text: &str) -> i64 {
        text.parse::<Money>().unwrap().micros()
    }

    #[test]
    fn parses_and_formats_canonically() {
        for (text, value, canonical) in [
            ("0", 0, "0"),
            ("0.0021", 2_100, "0.0021"),
            ("1.20", 1_200_000, "1.2"),
            ("7", 7_000_000, "7"),
            ("7.000000", 7_000_000, "7"),
            ("0.000001", 1, "0.000001"),
            ("007.5", 7_500_000, "7.5"),
            ("1000000000", 1_000_000_000_000_000, "1000000000"),
        ] {
            assert_eq!(micros(text), value);
            assert_eq!(text.parse::<Money>().unwrap().to_string(), canonical);
        }
    }

    #[test]
    fn rejects_everything_else() {
        for text in [
            "",
            ".",
            ".5",
            "5.",
            "-1",
            "-0",
            "+1",
            "1e3",
            "1,5",
            "1.2.3",
            " 1",
            "1_000",
            "$1",
            "NaN",
            "inf",
            "٣",
            "0.0000001",
            "1.0000000",
            "1000000000.000001",
            "9223372036854775807",
            "99999999999999999999999999",
        ] {
            let error = text.parse::<Money>().unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput, "{text}");
        }
    }

    #[test]
    fn json_accepts_strings_and_numbers() {
        let parse = |json: &str| serde_json::from_str::<Money>(json).map(Money::micros);
        for (json, value) in [
            (r#""0.0021""#, 2_100),
            ("0.0021", 2_100),
            ("0.1", 100_000),
            ("1e-6", 1),
            ("2.50", 2_500_000),
            ("7", 7_000_000),
            ("1e9", 1_000_000_000_000_000),
        ] {
            assert_eq!(parse(json).unwrap(), value, "{json}");
        }
        for json in [
            "-1", "-0.5", "1e-7", "1e10", "1e300", "null", "true", "[]", r#""x""#,
        ] {
            assert!(parse(json).is_err(), "{json}");
        }
        assert_eq!(json!(Money(1_200_000)), json!("1.2"));
    }

    #[test]
    fn schema_takes_numbers_on_input_only() {
        let schema = |settings: schemars::generate::SchemaSettings| -> Value {
            json!(settings.into_generator().subschema_for::<Money>())
        };
        let settings = schemars::generate::SchemaSettings::draft2020_12;
        assert_eq!(schema(settings())["type"], json!(["string", "number"]));
        assert_eq!(schema(settings().for_serialize())["type"], json!("string"));
    }

    #[test]
    fn arithmetic_is_checked() {
        let max = Money(i64::MAX);
        assert_eq!(Money(2).checked_add(Money(3)), Some(Money(5)));
        assert_eq!(max.checked_add(Money(1)), None);
        assert_eq!(Money(2).checked_mul(3), Some(Money(6)));
        assert_eq!(Money(2).checked_mul(0), Some(Money(0)));
        assert_eq!(max.checked_mul(2), None);
        assert_eq!(Money(2).checked_mul(-1), None);
        assert_eq!(Money::from_micros(-1), None);
        assert_eq!(Money::from_micros(5), Some(Money(5)));
    }

    #[test]
    fn division_rounds_half_up() {
        assert_eq!(Money(10).mul_div_half_up(1, 4), Some(Money(3)));
        assert_eq!(Money(9).mul_div_half_up(1, 4), Some(Money(2)));
        assert_eq!(Money(10).mul_div_half_up(1, 3), Some(Money(3)));
        assert_eq!(Money(11).mul_div_half_up(1, 3), Some(Money(4)));
        assert_eq!(Money(1).mul_div_half_up(1, 0), None);
        assert_eq!(Money(1).mul_div_half_up(1, -2), None);
        // The product does not fit 64 bits; the result does.
        let max = Money(i64::MAX);
        assert_eq!(max.mul_div_half_up(i64::MAX, i64::MAX), Some(max));
        // Three of a pack of 3 cost the pack, although one costs a rounded amount.
        assert_eq!(
            Money(1_000_000).mul_div_half_up(3, 3),
            Some(Money(1_000_000))
        );
    }

    #[test]
    fn currency_is_three_capitals() {
        let usd: Currency = "USD".parse().unwrap();
        assert_eq!(usd.as_str(), "USD");
        assert_eq!(json!(usd), json!("USD"));
        for text in ["", "US", "usd", "USDT", "U D", "€"] {
            let error = text.parse::<Currency>().unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput, "{text}");
        }
    }

    proptest! {
        #[test]
        fn format_then_parse_is_identity(value in 0..=Money::MAX_INPUT.0) {
            prop_assert_eq!(micros(&Money(value).to_string()), value);
        }

        #[test]
        fn a_json_number_means_its_digits(value in 0..=Money::MAX_INPUT.0) {
            let number = Money(value).to_string();
            prop_assert_eq!(serde_json::from_str::<Money>(&number).unwrap(), Money(value));
        }

        #[test]
        fn parsing_never_panics(text in any::<String>()) {
            let _ = text.parse::<Money>();
        }

        #[test]
        fn rounding_is_off_by_at_most_half(value in 0..=i64::MAX, divisor in 1..=i64::MAX) {
            let rounded = Money(value).mul_div_half_up(1, divisor).unwrap();
            let twice_error =
                2 * (i128::from(rounded.0) * i128::from(divisor) - i128::from(value));
            prop_assert!(-i128::from(divisor) < twice_error && twice_error <= i128::from(divisor));
        }
    }
}

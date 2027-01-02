//! Electronics notation: the text of a parameter value to an SI number and back.
//!
//! Every number goes through one decimal conversion, never through a float multiplication, so
//! equal quantities are equal numbers and the canonical text reads back as the same number.

use std::fmt;

use crate::catalog::{UnitKind, resolve_param};
use crate::error::{Error, Result};

/// Prefix symbols with their power of ten; the first with a power is the one written.
const PREFIXES: &[(char, i32)] = &[
    ('p', -12),
    ('n', -9),
    ('\u{b5}', -6),
    ('\u{3bc}', -6),
    ('u', -6),
    ('m', -3),
    ('k', 3),
    ('K', 3),
    ('M', 6),
    ('G', 9),
    ('T', 12),
];
const MIN_PREFIX: i32 = -12;
const MAX_PREFIX: i32 = 12;

/// Digits after the point when a fraction is divided out: exact for every fraction that ends.
const FRACTION_DIGITS: i32 = 28;
/// Numerators and denominators stay below this, so that the division fits 128 bits.
const FRACTION_LIMIT: u128 = 100_000_000;

/// Where an SI prefix may stand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prefix {
    /// Nowhere.
    Never,
    /// Before the unit only: a bare `m` is a metre.
    WithUnit,
    /// Before the unit, alone, or as the decimal point.
    Free,
}

/// How values of one kind are written.
struct Notation {
    /// The unit in canonical text.
    symbol: &'static str,
    /// Every accepted spelling of the unit.
    spellings: &'static [&'static str],
    prefix: Prefix,
    /// Whether a value may be negative.
    signed: bool,
    /// What the hint of a rejection shows.
    examples: &'static str,
}

impl Notation {
    fn of(kind: UnitKind) -> Self {
        use Prefix::{Free, Never, WithUnit};
        let new = |symbol, spellings, prefix, signed, examples| Self {
            symbol,
            spellings,
            prefix,
            signed,
            examples,
        };
        match kind {
            UnitKind::Resistance => new(
                "Ω",
                // The second is the compatibility character OHM SIGN.
                &[
                    "Ω", "\u{2126}", "R", "ohm", "ohms", "Ohm", "Ohms", "OHM", "OHMS",
                ],
                Free,
                false,
                "`4.7 kΩ`, `4.7k`, `4k7`, `2R2`, `10 ohm`, `100`",
            ),
            UnitKind::Capacitance => {
                new("F", &["F"], Free, false, "`100 nF`, `100n`, `4n7`, `0.1uF`")
            }
            UnitKind::Inductance => new("H", &["H"], Free, false, "`10 uH`, `10u`, `4u7`, `2.2mH`"),
            UnitKind::Voltage => new("V", &["V"], Free, true, "`3.3 V`, `3V3`, `500mV`, `-5V`"),
            UnitKind::Current => new("A", &["A"], Free, true, "`500 mA`, `1.5A`, `1A5`, `20uA`"),
            UnitKind::Power => new("W", &["W"], Free, false, "`250 mW`, `1/4W`, `0.25W`, `2W`"),
            UnitKind::Frequency => new(
                "Hz",
                &["Hz"],
                Free,
                false,
                "`16 MHz`, `16M`, `32.768kHz`, `50Hz`",
            ),
            UnitKind::Length => new(
                "m",
                &["m"],
                WithUnit,
                false,
                "`5 mm`, `2.54cm`, `0.96in`, `1/4 inch`, `650nm`",
            ),
            UnitKind::Charge => new("Ah", &["Ah"], Free, false, "`2000 mAh`, `2Ah`, `2.6Ah`"),
            UnitKind::LuminousIntensity => {
                new("cd", &["cd"], Free, false, "`300 mcd`, `1.2cd`, `0.3`")
            }
            UnitKind::Temperature => new(
                "°C",
                &["°C", "C"],
                Never,
                true,
                "`85 °C`, `85C`, `-40C`, `25`",
            ),
            UnitKind::Ratio => new("%", &["%"], Never, true, "`1 %`, `±5%`, `0.1`"),
            UnitKind::RotationalSpeed => {
                new("rpm", &["rpm", "RPM"], Never, false, "`1200 rpm`, `1200`")
            }
            UnitKind::Angle => new("°", &["°"], Never, true, "`1.8°`, `1.8`"),
            UnitKind::Number | UnitKind::Text => new("", &[], Never, true, "`100`, `0.5`, `-2`"),
        }
    }

    /// The factor and power of ten that what follows a number stands for.
    fn scale(&self, suffix: &str) -> Option<(u128, i32)> {
        let suffix = suffix.trim_start();
        if suffix.is_empty() || self.spellings.contains(&suffix) {
            return Some((1, 0));
        }
        if self.symbol == "m" {
            match suffix {
                "cm" => return Some((1, -2)),
                "in" | "inch" => return Some((254, -4)),
                _ => {}
            }
        }
        let mut chars = suffix.chars();
        let power = prefix_power(chars.next()?)?;
        let unit = chars.as_str().trim_start();
        let valid = match self.prefix {
            Prefix::Never => false,
            Prefix::WithUnit => self.spellings.contains(&unit),
            Prefix::Free => unit.is_empty() || self.spellings.contains(&unit),
        };
        valid.then_some((1, power))
    }

    /// Reads `k7` of `4k7` or `R2` of `2R2`: the digits after the point and the power of ten.
    fn infix<'a>(&self, suffix: &'a str) -> Option<(&'a str, i32)> {
        if self.prefix != Prefix::Free {
            return None;
        }
        let mut chars = suffix.chars();
        let point = chars.next()?;
        let (decimals, rest) = split_digits(chars.as_str())?;
        if let Some(power) = prefix_power(point) {
            let unit = rest.trim_start();
            return (unit.is_empty() || self.spellings.contains(&unit))
                .then_some((decimals, power));
        }
        let is_unit = self.spellings.iter().any(|unit| unit.chars().eq([point]));
        (is_unit && rest.is_empty()).then_some((decimals, 0))
    }

    /// Whether a fraction before this suffix is one value; `50/60Hz` and `12/24V` are two.
    fn takes_fraction(&self, suffix: &str) -> bool {
        match self.symbol {
            "W" => true,
            "m" => matches!(suffix.trim_start(), "in" | "inch"),
            _ => false,
        }
    }

    /// The value of a number without its sign.
    fn magnitude(&self, text: &str) -> Option<f64> {
        let (whole, rest) = split_digits(text)?;
        // `0603` is a package code, not 603.
        if whole.len() > 1 && whole.starts_with('0') {
            return None;
        }
        if let Some(rest) = rest.strip_prefix('/') {
            let (denominator, suffix) = split_digits(rest)?;
            if !self.takes_fraction(suffix) {
                return None;
            }
            let small = |digits: &str| digits.parse::<u128>().ok().filter(|n| *n < FRACTION_LIMIT);
            let scaled = small(whole)? * 10_u128.pow(FRACTION_DIGITS.unsigned_abs());
            let quotient = scaled.checked_div(small(denominator)?)?;
            let (factor, power) = self.scale(suffix)?;
            return decimal(quotient.checked_mul(factor)?, power - FRACTION_DIGITS);
        }
        let (decimals, factor, power) = if let Some(rest) = rest.strip_prefix('.') {
            let (decimals, suffix) = split_digits(rest)?;
            let (factor, power) = self.scale(suffix)?;
            (decimals, factor, power)
        } else if let Some((decimals, power)) = self.infix(rest) {
            (decimals, 1, power)
        } else {
            let (factor, power) = self.scale(rest)?;
            ("", factor, power)
        };
        let digits = format!("{whole}{decimals}");
        let significant = digits.trim_end_matches('0');
        let zeros = i32::try_from(digits.len() - significant.len()).ok()?;
        let mantissa: u128 = match significant {
            "" => 0,
            digits => digits.parse().ok()?,
        };
        let power = power - i32::try_from(decimals.len()).ok()? + zeros;
        decimal(mantissa.checked_mul(factor)?, power)
    }
}

/// `mantissa × 10^power`, rounded once; `None` when it is too large or too small for a float.
fn decimal(mantissa: u128, power: i32) -> Option<f64> {
    let value: f64 = format!("{mantissa}e{power}").parse().ok()?;
    (value.is_finite() && (value != 0.0 || mantissa == 0)).then_some(value)
}

fn prefix_power(symbol: char) -> Option<i32> {
    PREFIXES
        .iter()
        .find(|(prefix, _)| *prefix == symbol)
        .map(|(_, power)| *power)
}

/// The leading digits, at least one, and the rest.
fn split_digits(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = text.strip_suffix(rest)?;
    (!digits.is_empty()).then_some((digits, rest))
}

/// Whether the text has a number on both sides of something that separates a range.
fn is_range(text: &str) -> bool {
    let has_digit = |part: &str| part.contains(|c: char| c.is_ascii_digit());
    ["-", "\u{2013}", "\u{2014}", "~", "\u{2026}", "..", "to"]
        .iter()
        .flat_map(|separator| text.match_indices(separator))
        .any(|(at, separator)| {
            let (before, after) = text.split_at(at);
            // The minus of `1e-7` belongs to an exponent.
            has_digit(before)
                && !before.ends_with(['e', 'E'])
                && after.strip_prefix(separator).is_some_and(has_digit)
        })
}

/// One value of a [`UnitKind`], in the unit that [`Quantity::unit`] names.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quantity {
    kind: UnitKind,
    value: f64,
}

impl Quantity {
    /// Reads electronics notation. `key` is the parameter that errors and hints name.
    ///
    /// The kinds `number` and `text` read a plain number.
    pub fn parse(key: &str, kind: UnitKind, text: &str) -> Result<Self> {
        let notation = Notation::of(kind);
        let text = text.trim();
        let (negative, unsigned) = if let Some(rest) = text.strip_prefix('-') {
            (true, rest)
        } else if let Some(rest) = text.strip_prefix('±').filter(|_| kind == UnitKind::Ratio) {
            (false, rest.trim_start())
        } else {
            let plus = text.strip_prefix('+').filter(|_| notation.signed);
            (false, plus.unwrap_or(text))
        };
        match notation.magnitude(unsigned) {
            Some(value) => Self::from_si(key, kind, if negative { -value } else { value }),
            None if text.contains(',') => Err(Error::invalid_input(
                key,
                format!("`{key}`: `{text}` contains a comma"),
            )
            .with_hint(format!(
                "Use a point for decimals and no thousands separators. {}",
                hint(key, kind)
            ))),
            None if is_range(text) => Err(rejection(
                key,
                kind,
                format!("`{key}`: `{text}` is a range, not one value"),
            )),
            None => Err(rejection(
                key,
                kind,
                format!("`{key}`: `{text}` is not a {} value", kind_name(kind)),
            )),
        }
    }

    /// Takes a number that is already in the unit of the kind.
    pub fn from_si(key: &str, kind: UnitKind, value: f64) -> Result<Self> {
        if !value.is_finite() {
            let message = format!("`{key}` must be a finite number");
            return Err(rejection(key, kind, message));
        }
        if value < 0.0 && !Notation::of(kind).signed {
            let message = format!("`{key}` must not be negative");
            return Err(rejection(key, kind, message));
        }
        // Adding zero turns -0 into 0.
        let value = value + 0.0;
        Ok(Self { kind, value })
    }

    /// The number.
    pub fn si(self) -> f64 {
        self.value
    }

    /// The symbol of the unit of [`Quantity::si`]; empty for a plain number.
    pub fn unit(self) -> &'static str {
        Notation::of(self.kind).symbol
    }
}

fn kind_name(kind: UnitKind) -> String {
    match kind {
        UnitKind::Text => UnitKind::Number,
        kind => kind,
    }
    .as_str()
    .replace('_', " ")
}

fn rejection(key: &str, kind: UnitKind, message: String) -> Error {
    Error::invalid_input(key, message).with_hint(hint(key, kind))
}

/// The accepted forms, and the keys that take the ends of a range.
fn hint(key: &str, kind: UnitKind) -> String {
    let forms = format!("Write one value, like {}.", Notation::of(kind).examples);
    if !kind.is_quantity() {
        return forms;
    }
    // `resistance_max` has no bounds of its own.
    let base = resolve_param(key).map_or(key, |param| param.def.key);
    format!("{forms} For a range use the keys `{base}_min`, `{base}_max` and `{base}_typ`.")
}

/// The canonical text, such as `4.7 kΩ`.
impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let notation = Notation::of(self.kind);
        if notation.prefix == Prefix::Never {
            // `Display` for `f64` writes the shortest digits that read back, without an exponent.
            write!(f, "{}", self.value)?;
            return match notation.symbol {
                "" => Ok(()),
                symbol => write!(f, " {symbol}"),
            };
        }
        // The shortest digits, as `d.ddde±x`.
        let scientific = format!("{:e}", self.value.abs());
        let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
        let digits = mantissa.replace('.', "");
        let exponent: i32 = exponent.parse().map_err(|_| fmt::Error)?;
        let power = (exponent.div_euclid(3) * 3).clamp(MIN_PREFIX, MAX_PREFIX);
        let prefix = PREFIXES.iter().find(|(_, p)| *p == power);

        if self.value < 0.0 {
            f.write_str("-")?;
        }
        f.write_str(&place_point(&digits, exponent - power + 1))?;
        f.write_str(" ")?;
        if let Some((prefix, _)) = prefix {
            write!(f, "{prefix}")?;
        }
        f.write_str(notation.symbol)
    }
}

/// Writes ASCII digits with `whole` of them before the decimal point, padded with zeros.
fn place_point(digits: &str, whole: i32) -> String {
    let width = usize::try_from(whole.unsigned_abs()).unwrap_or(0);
    if whole <= 0 {
        return format!("0.{}{digits}", "0".repeat(width));
    }
    match digits.split_at_checked(width) {
        Some((whole, decimals)) if !decimals.is_empty() => format!("{whole}.{decimals}"),
        _ => format!("{digits:0<width$}"),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::error::ErrorCode;

    fn parse(kind: UnitKind, text: &str) -> Quantity {
        Quantity::parse("k", kind, text).unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    fn accepts(kind: UnitKind, cases: &[(&str, f64, &str)]) {
        for (text, value, canonical) in cases {
            let quantity = parse(kind, text);
            assert_eq!(quantity.si().to_bits(), value.to_bits(), "{text}");
            assert_eq!(quantity.to_string(), *canonical, "{text}");
        }
    }

    fn rejects(kind: UnitKind, texts: &[&str]) {
        for text in texts {
            let error = Quantity::parse("k", kind, text)
                .err()
                .unwrap_or_else(|| panic!("{kind:?} accepted {text:?}"));
            assert_eq!(error.code(), ErrorCode::INVALID_INPUT, "{text}");
            assert_eq!(error.details()["field"], "k");
            assert!(
                error.hint().unwrap().contains(Notation::of(kind).examples),
                "{text}"
            );
            assert_eq!(
                error
                    .hint()
                    .unwrap()
                    .contains("`k_min`, `k_max` and `k_typ`"),
                kind.is_quantity(),
                "{text}"
            );
        }
    }

    #[test]
    fn resistance() {
        accepts(
            UnitKind::Resistance,
            &[
                ("10", 10.0, "10 Ω"),
                ("0", 0.0, "0 Ω"),
                ("10k", 1e4, "10 kΩ"),
                ("10K", 1e4, "10 kΩ"),
                ("4.7 kΩ", 4700.0, "4.7 kΩ"),
                ("4.7k\u{2126}", 4700.0, "4.7 kΩ"),
                ("  4.7k ohm ", 4700.0, "4.7 kΩ"),
                ("4.70 kohms", 4700.0, "4.7 kΩ"),
                ("4700 Ohms", 4700.0, "4.7 kΩ"),
                ("10R", 10.0, "10 Ω"),
                ("4k7", 4700.0, "4.7 kΩ"),
                ("4K7", 4700.0, "4.7 kΩ"),
                ("4k7Ω", 4700.0, "4.7 kΩ"),
                ("4k7 ohm", 4700.0, "4.7 kΩ"),
                ("2R2", 2.2, "2.2 Ω"),
                ("2Ω2", 2.2, "2.2 Ω"),
                ("0R1", 0.1, "100 mΩ"),
                ("0R05", 0.05, "50 mΩ"),
                ("10m", 0.01, "10 mΩ"),
                ("10M", 1e7, "10 MΩ"),
                ("1M5", 1.5e6, "1.5 MΩ"),
                ("1G", 1e9, "1 GΩ"),
                ("2T", 2e12, "2 TΩ"),
                ("999.9", 999.9, "999.9 Ω"),
                ("1000", 1000.0, "1 kΩ"),
            ],
        );
        rejects(
            UnitKind::Resistance,
            &[
                "-10", "+10", "10 V", "10kk", "2R2R", "2R2Ω", "R47", "10F", "4 k7", "4.7k3", "1/2k",
            ],
        );
    }

    #[test]
    fn capacitance_and_inductance() {
        accepts(
            UnitKind::Capacitance,
            &[
                ("100nF", 1e-7, "100 nF"),
                ("0.1uF", 1e-7, "100 nF"),
                ("0.1\u{b5}F", 1e-7, "100 nF"),
                ("0.1\u{3bc}F", 1e-7, "100 nF"),
                ("100n", 1e-7, "100 nF"),
                ("4n7", 4.7e-9, "4.7 nF"),
                ("4700pF", 4.7e-9, "4.7 nF"),
                ("4n7F", 4.7e-9, "4.7 nF"),
                ("1u5", 1.5e-6, "1.5 \u{b5}F"),
                ("1F5", 1.5, "1.5 F"),
                ("2.2mF", 2.2e-3, "2.2 mF"),
                // There is no smaller prefix than pico.
                ("0.5pF", 5e-13, "0.5 pF"),
                ("0.05pF", 5e-14, "0.05 pF"),
            ],
        );
        accepts(
            UnitKind::Inductance,
            &[
                ("10uH", 1e-5, "10 \u{b5}H"),
                ("4u7", 4.7e-6, "4.7 \u{b5}H"),
                ("0.5 H", 0.5, "500 mH"),
            ],
        );
        rejects(
            UnitKind::Capacitance,
            &["-1uF", "100 nf", "100 NF", "1 H", "-0.1u", "1/2uF"],
        );
        rejects(UnitKind::Inductance, &["-1uH", "1h", "1 F"]);
    }

    #[test]
    fn voltage_current_and_power() {
        accepts(
            UnitKind::Voltage,
            &[
                ("3.3V", 3.3, "3.3 V"),
                ("3V3", 3.3, "3.3 V"),
                ("-5V", -5.0, "-5 V"),
                ("-1V5", -1.5, "-1.5 V"),
                ("+12 V", 12.0, "12 V"),
                ("-0", 0.0, "0 V"),
                ("1.2kV", 1200.0, "1.2 kV"),
                ("-20mV", -0.02, "-20 mV"),
            ],
        );
        accepts(
            UnitKind::Current,
            &[
                ("500mA", 0.5, "500 mA"),
                ("0.5", 0.5, "500 mA"),
                ("1A5", 1.5, "1.5 A"),
                ("-4.2A", -4.2, "-4.2 A"),
                ("5MA", 5e6, "5 MA"),
            ],
        );
        accepts(
            UnitKind::Power,
            &[
                ("1/4W", 0.25, "250 mW"),
                ("1/8 W", 0.125, "125 mW"),
                ("1/4", 0.25, "250 mW"),
                ("1/2 kW", 500.0, "500 W"),
                ("0/2W", 0.0, "0 W"),
                ("1/3W", 1.0 / 3.0, "333.3333333333333 mW"),
                ("250mW", 0.25, "250 mW"),
                ("0.25W", 0.25, "250 mW"),
            ],
        );
        rejects(
            UnitKind::Voltage,
            &[
                "3.3v", "--5V", "+-5V", "- 5V", "±5V", "5 A", "12/24V", "110/220V", "3/5V",
            ],
        );
        rejects(UnitKind::Current, &["500ma", "1 V", "~1A", "10/20A"]);
        rejects(
            UnitKind::Power,
            &[
                "1/0W",
                "1/W",
                "/4W",
                "1/4/2W",
                "1 1/4W",
                "0.5/2W",
                "1/100000000W",
                "-1W",
            ],
        );
    }

    #[test]
    fn frequency_and_charge_and_intensity() {
        accepts(
            UnitKind::Frequency,
            &[
                ("16MHz", 16e6, "16 MHz"),
                ("16M", 16e6, "16 MHz"),
                ("32.768 kHz", 32768.0, "32.768 kHz"),
                ("16M384", 16_384_000.0, "16.384 MHz"),
                ("50", 50.0, "50 Hz"),
                ("2.4GHz", 2.4e9, "2.4 GHz"),
            ],
        );
        accepts(
            UnitKind::Charge,
            &[
                ("2000mAh", 2.0, "2 Ah"),
                ("2Ah", 2.0, "2 Ah"),
                ("350 mAh", 0.35, "350 mAh"),
            ],
        );
        accepts(
            UnitKind::LuminousIntensity,
            &[("300mcd", 0.3, "300 mcd"), ("1.2 cd", 1.2, "1.2 cd")],
        );
        rejects(
            UnitKind::Frequency,
            &["16mhz", "16Mhz", "-1Hz", "1 H", "50/60Hz", "50/60"],
        );
        rejects(UnitKind::Charge, &["2000 mA", "2 Wh", "-1Ah"]);
        rejects(UnitKind::LuminousIntensity, &["300 lm", "-1cd"]);
    }

    #[test]
    fn length() {
        accepts(
            UnitKind::Length,
            &[
                ("5mm", 0.005, "5 mm"),
                ("2.54 cm", 0.0254, "25.4 mm"),
                ("1in", 0.0254, "25.4 mm"),
                ("0.96 inch", 0.024384, "24.384 mm"),
                ("1/4 in", 0.00635, "6.35 mm"),
                ("650nm", 650e-9, "650 nm"),
                ("1.6um", 1.6e-6, "1.6 \u{b5}m"),
                ("2", 2.0, "2 m"),
                ("2m", 2.0, "2 m"),
                ("1500m", 1500.0, "1.5 km"),
            ],
        );
        // A bare prefix or an infix `m` could mean metres or millimetres.
        rejects(
            UnitKind::Length,
            &[
                "5M", "5k", "1m5", "5min", "5kin", "5ft", "-5mm", "16/20mm", "1/4", "1/4 m",
                "1/4cm",
            ],
        );
    }

    #[test]
    fn kinds_without_prefixes() {
        accepts(
            UnitKind::Temperature,
            &[
                ("85°C", 85.0, "85 °C"),
                ("85 C", 85.0, "85 °C"),
                ("-40C", -40.0, "-40 °C"),
                ("+125", 125.0, "125 °C"),
                ("0.001", 0.001, "0.001 °C"),
            ],
        );
        accepts(
            UnitKind::Ratio,
            &[
                ("1%", 1.0, "1 %"),
                ("±5 %", 5.0, "5 %"),
                ("± 5%", 5.0, "5 %"),
                ("5", 5.0, "5 %"),
                ("-20%", -20.0, "-20 %"),
                ("0.1%", 0.1, "0.1 %"),
            ],
        );
        accepts(
            UnitKind::RotationalSpeed,
            &[
                ("1200rpm", 1200.0, "1200 rpm"),
                ("12000 RPM", 12e3, "12000 rpm"),
            ],
        );
        accepts(
            UnitKind::Angle,
            &[("1.8°", 1.8, "1.8 °"), ("-90", -90.0, "-90 °")],
        );
        accepts(
            UnitKind::Number,
            &[
                ("100", 100.0, "100"),
                ("-2.50", -2.5, "-2.5"),
                ("0.0", 0.0, "0"),
            ],
        );
        rejects(
            UnitKind::Temperature,
            &["85 F", "85K", "5m", "1/2 C", "±5 C"],
        );
        rejects(
            UnitKind::Ratio,
            &["5m%", "1/4", "5 ppm", "±-5%", "±±5%", "1%%"],
        );
        rejects(UnitKind::RotationalSpeed, &["1.2k", "-5", "5 Hz"]);
        rejects(UnitKind::Angle, &["1.8 rad", "1k"]);
        rejects(UnitKind::Number, &["1k", "22 AWG", "1/0", "x"]);
        rejects(UnitKind::Text, &["X7R"]);
    }

    #[test]
    fn no_kind_accepts_what_is_not_one_number() {
        let too_long = "1".repeat(400);
        for &kind in UnitKind::ALL {
            rejects(
                kind,
                &[
                    "", " ", ".", "-", ".5", "5.", "1.2.3", "1e3", "1e-7", "NaN", "inf",
                    "infinity", "0402", "0603", "0805", "00", "00.5", "0x10", "1_000", "1 000",
                    "٣", "5 x", "<5", "5\0", &too_long,
                ],
            );
            for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                assert!(Quantity::from_si("k", kind, value).is_err());
            }
        }
        // Not zero, so it must not become zero.
        rejects(UnitKind::Number, &[&format!("0.{}1", "0".repeat(400))]);
    }

    #[test]
    fn a_range_is_named_as_one() {
        let error = |key, text| Quantity::parse(key, UnitKind::Voltage, text).unwrap_err();
        for text in [
            "3.3-5V",
            "3.3V-5V",
            "3.3V to 5V",
            "3.3~5V",
            "3.3 – 5 V",
            "3.3..5V",
            "3.3…5V",
            "-5-5",
            "-5V to -3V",
        ] {
            let error = error("supply_voltage_max", text);
            assert!(error.message().contains("is a range"), "{text}: {error}");
            assert!(
                error.hint().unwrap().ends_with(
                    "`supply_voltage_min`, `supply_voltage_max` and `supply_voltage_typ`."
                )
            );
        }
        for text in ["1e-7", "-5x", "5 -", "to 5"] {
            assert!(!error("vcc", text).message().contains("range"), "{text}");
        }
        // A plain number has no such keys.
        let error = Quantity::parse("gain", UnitKind::Number, "100-300").unwrap_err();
        assert!(!error.hint().unwrap().contains("_min"));
    }

    #[test]
    fn a_decimal_comma_is_explained() {
        for text in ["4,7k", "1,000"] {
            let error = Quantity::parse("r", UnitKind::Resistance, text).unwrap_err();
            assert!(error.hint().unwrap().starts_with("Use a point"), "{text}");
        }
    }

    #[test]
    fn a_negative_number_is_explained() {
        let error = Quantity::from_si("r", UnitKind::Resistance, -1.0).unwrap_err();
        assert_eq!(error.message(), "`r` must not be negative");
        let zero = Quantity::from_si("r", UnitKind::Resistance, -0.0).unwrap();
        assert_eq!(zero.si().to_bits(), 0.0_f64.to_bits());
    }

    #[test]
    fn hints_show_accepted_forms() {
        for &kind in UnitKind::ALL {
            for example in Notation::of(kind).examples.split('`').skip(1).step_by(2) {
                parse(kind, example);
            }
        }
    }

    #[test]
    fn symbols_match_the_specification() {
        let spec = include_str!("../../../docs/SPEC.md");
        for &kind in UnitKind::ALL.iter().filter(|kind| kind.is_quantity()) {
            let documented = format!("| {} ({}) |", kind_name(kind), Notation::of(kind).symbol);
            assert!(spec.contains(&documented), "{documented}");
        }
    }

    fn any_kind() -> impl Strategy<Value = UnitKind> {
        proptest::sample::select(UnitKind::ALL)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2_000))]

        #[test]
        fn equal_quantities_are_equal_numbers(whole in 0..1_000_000_u64, decimals in 0..1_000_u32) {
            let kind = UnitKind::Capacitance;
            let expected = parse(kind, &format!("{whole}.{decimals:03}nF")).si().to_bits();
            for text in [
                format!("{whole}n{decimals:03}"),
                format!("{}pF", whole * 1_000 + u64::from(decimals)),
                format!("0.{whole:06}{decimals:03}mF"),
                format!("0.000{whole:06}{decimals:03}"),
            ] {
                prop_assert_eq!(parse(kind, &text).si().to_bits(), expected, "{}", text);
            }
        }

        #[test]
        fn an_inch_is_25_4_mm(tenths in 0..1_000_000_u64) {
            let inches = parse(UnitKind::Length, &format!("{}.{}in", tenths / 10, tenths % 10));
            let microns = parse(UnitKind::Length, &format!("{}um", tenths * 2_540));
            prop_assert_eq!(inches, microns);
        }

        #[test]
        fn a_fraction_is_its_quotient(numerator in 0..100_000_000_u32, denominator in 1..100_000_000_u32) {
            let quantity = parse(UnitKind::Power, &format!("{numerator}/{denominator}W"));
            // One division of exact integers is rounded once too.
            prop_assert_eq!(quantity.si(), f64::from(numerator) / f64::from(denominator));
        }

        #[test]
        fn canonical_text_reads_back(
            kind in any_kind(),
            value in prop_oneof![
                proptest::num::f64::ANY,
                -1e15..1e15,
                -1.0..1.0,
                (-999_999..999_999_i32, -15..12_i32)
                    .prop_map(|(n, e)| format!("{n}e{e}").parse::<f64>().unwrap()),
            ],
        ) {
            if let Ok(quantity) = Quantity::from_si("k", kind, value) {
                let text = quantity.to_string();
                let again = Quantity::parse("k", kind, &text).unwrap();
                prop_assert_eq!(again.si().to_bits(), quantity.si().to_bits(), "{}", text);
                prop_assert_eq!(again.to_string(), text);
            }
        }

        #[test]
        fn canonical_numbers_are_from_1_to_1000(value in 1e-12..1e15_f64) {
            let text = Quantity::from_si("k", UnitKind::Resistance, value).unwrap().to_string();
            let number: f64 = text.split_once(' ').unwrap().0.parse().unwrap();
            prop_assert!((1.0..1000.0).contains(&number), "{}", text);
        }

        #[test]
        fn parsing_never_panics(
            kind in any_kind(),
            text in prop_oneof![any::<String>(), "[-+±0-9., /~eRkKmMuµnpTVAWΩ°C%inch]{0,12}"],
        ) {
            if let Ok(quantity) = Quantity::parse("k", kind, &text) {
                let canonical = quantity.to_string();
                prop_assert_eq!(parse(kind, &canonical), quantity, "{}", canonical);
            }
        }
    }
}

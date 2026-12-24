//! The catalog: categories, stock units and the parameter dictionary (SPEC appendices A and B).
//!
//! Entries are only ever added: stores and packages refer to them by name.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::text::text_enum;

text_enum! {
    /// How the value of a parameter is read.
    UnitKind {
        /// Ohms.
        Resistance = "resistance",
        /// Farads.
        Capacitance = "capacitance",
        /// Henries.
        Inductance = "inductance",
        /// Volts.
        Voltage = "voltage",
        /// Amperes.
        Current = "current",
        /// Watts.
        Power = "power",
        /// Hertz.
        Frequency = "frequency",
        /// Metres.
        Length = "length",
        /// Degrees Celsius.
        Temperature = "temperature",
        /// Percent.
        Ratio = "ratio",
        /// Ampere-hours.
        Charge = "charge",
        /// Candelas.
        LuminousIntensity = "luminous_intensity",
        /// Revolutions per minute.
        RotationalSpeed = "rotational_speed",
        /// Degrees.
        Angle = "angle",
        /// A number without a unit.
        Number = "number",
        /// Free text.
        Text = "text",
    }
}

impl UnitKind {
    /// Whether values carry a unit; only then do the `_min`, `_max` and `_typ` keys exist.
    pub fn is_quantity(self) -> bool {
        !matches!(self, Self::Number | Self::Text)
    }
}

/// A kind of component.
#[derive(Debug, PartialEq, Eq)]
pub struct Category {
    /// The name stored on a part.
    pub id: &'static str,
    /// What belongs in it.
    pub description: &'static str,
    /// The parameter that makes two parts of one package the same component (SPEC R8).
    pub identity_param: Option<&'static str>,
}

/// An entry of the parameter dictionary.
#[derive(Debug, PartialEq, Eq)]
pub struct ParamDef {
    /// The canonical key.
    pub key: &'static str,
    /// How the value is read.
    pub kind: UnitKind,
    /// Other names for the key.
    pub aliases: &'static [&'static str],
}

text_enum! {
    /// Which end of a range a quantity key names.
    Bound {
        /// The lowest value.
        Min = "min",
        /// The highest value.
        Max = "max",
        /// The typical value.
        Typ = "typ",
    }
}

/// What a parameter key or alias stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedParam {
    /// The dictionary entry.
    pub def: &'static ParamDef,
    /// The suffix, for a key such as `resistance_max`.
    pub bound: Option<Bound>,
}

impl ResolvedParam {
    /// The canonical key, with its suffix.
    pub fn key(&self) -> String {
        match self.bound {
            Some(bound) => format!("{}_{}", self.def.key, bound.as_str()),
            None => self.def.key.to_owned(),
        }
    }
}

const fn category(
    id: &'static str,
    description: &'static str,
    identity_param: Option<&'static str>,
) -> Category {
    Category {
        id,
        description,
        identity_param,
    }
}

const fn param(key: &'static str, kind: UnitKind, aliases: &'static [&'static str]) -> ParamDef {
    ParamDef { key, kind, aliases }
}

/// The stock units; the first is the default.
pub static STOCK_UNITS: &[&str] = &["pcs", "mm", "cm", "m", "g", "ml"];

/// The categories.
pub static CATEGORIES: &[Category] = &[
    category(
        "resistor",
        "Fixed resistors, networks, potentiometers, trimmers",
        Some("resistance"),
    ),
    category("capacitor", "All capacitors", Some("capacitance")),
    category(
        "inductor",
        "Inductors, chokes, ferrite beads, transformers",
        Some("inductance"),
    ),
    category(
        "diode",
        "Rectifier, Schottky, Zener, TVS diodes and bridges",
        None,
    ),
    category("led", "Discrete LEDs, LED strips, addressable LEDs", None),
    category("transistor", "BJT, MOSFET, IGBT, JFET", None),
    category(
        "ic",
        "Integrated circuits not covered below (logic, op-amps, drivers, memory)",
        None,
    ),
    category("mcu", "Microcontroller and processor chips", None),
    category("regulator", "Voltage regulator and converter ICs", None),
    category(
        "module",
        "Development boards, breakout boards, ready-made modules",
        None,
    ),
    category("sensor", "Sensors and sensor modules", None),
    category(
        "display",
        "LCD, OLED, e-paper, seven-segment displays",
        None,
    ),
    category(
        "connector",
        "Headers, sockets, terminals, plugs, jacks",
        None,
    ),
    category("switch", "Switches, buttons, encoders", None),
    category("relay", "Relays and contactors", None),
    category(
        "motor",
        "Motors, servos, steppers, solenoids, fans, pumps",
        None,
    ),
    category("power", "Power supplies, DC-DC and charger modules", None),
    category("battery", "Cells, packs and holders", None),
    category(
        "crystal",
        "Crystals, oscillators, resonators",
        Some("frequency"),
    ),
    category("fuse", "Fuses, PTCs, circuit protection", None),
    category("audio", "Buzzers, speakers, microphones", None),
    category("wire", "Wire, cable, jumper leads, heat-shrink", None),
    category(
        "mechanical",
        "Screws, nuts, standoffs, heatsinks, enclosures, bearings",
        None,
    ),
    category("pcb", "Bare, prototype and custom boards", None),
    category("tool", "Tools and consumables (solder, flux, tape)", None),
    category("other", "Anything else", None),
];

/// The parameter dictionary.
pub static PARAMS: &[ParamDef] = &[
    param("resistance", UnitKind::Resistance, &["r", "ohm", "ohms"]),
    param("tolerance", UnitKind::Ratio, &["tol"]),
    param("power_rating", UnitKind::Power, &["power", "wattage"]),
    param("capacitance", UnitKind::Capacitance, &["c", "cap"]),
    param(
        "voltage_rating",
        UnitKind::Voltage,
        &["rated_voltage", "max_voltage"],
    ),
    param(
        "current_rating",
        UnitKind::Current,
        &["rated_current", "max_current", "amperage"],
    ),
    param("dielectric", UnitKind::Text, &["temperature_coefficient"]),
    param("esr", UnitKind::Resistance, &[]),
    param("inductance", UnitKind::Inductance, &["l"]),
    param("saturation_current", UnitKind::Current, &["isat"]),
    param("dc_resistance", UnitKind::Resistance, &["dcr"]),
    param("forward_voltage", UnitKind::Voltage, &["vf"]),
    param("forward_current", UnitKind::Current, &["if"]),
    param("reverse_voltage", UnitKind::Voltage, &["vr", "vrrm"]),
    param("zener_voltage", UnitKind::Voltage, &["vz"]),
    param("wavelength", UnitKind::Length, &[]),
    param("color", UnitKind::Text, &["colour"]),
    param(
        "luminous_intensity",
        UnitKind::LuminousIntensity,
        &["brightness"],
    ),
    param("polarity", UnitKind::Text, &["channel", "transistor_type"]),
    param(
        "collector_emitter_voltage",
        UnitKind::Voltage,
        &["vce", "vceo"],
    ),
    param("collector_current", UnitKind::Current, &["ic"]),
    param("drain_source_voltage", UnitKind::Voltage, &["vds", "vdss"]),
    param("drain_current", UnitKind::Current, &["id"]),
    param("on_resistance", UnitKind::Resistance, &["rds_on", "rdson"]),
    param(
        "gate_threshold_voltage",
        UnitKind::Voltage,
        &["vgs_th", "vth"],
    ),
    param("gain", UnitKind::Number, &["hfe", "beta"]),
    param(
        "supply_voltage",
        UnitKind::Voltage,
        &["vcc", "vdd", "operating_voltage"],
    ),
    param("supply_current", UnitKind::Current, &["operating_current"]),
    param("quiescent_current", UnitKind::Current, &["iq"]),
    param("input_voltage", UnitKind::Voltage, &["vin"]),
    param("output_voltage", UnitKind::Voltage, &["vout"]),
    param("output_current", UnitKind::Current, &["iout"]),
    param("dropout_voltage", UnitKind::Voltage, &[]),
    param("switching_frequency", UnitKind::Frequency, &[]),
    param("frequency", UnitKind::Frequency, &["freq"]),
    param("load_capacitance", UnitKind::Capacitance, &[]),
    param("interface", UnitKind::Text, &["bus", "protocol"]),
    param("core", UnitKind::Text, &["cpu"]),
    param("flash_size", UnitKind::Text, &["flash"]),
    param("ram_size", UnitKind::Text, &["ram"]),
    param("gpio_count", UnitKind::Number, &["io_count"]),
    param(
        "contact_count",
        UnitKind::Number,
        &["positions", "ways", "poles"],
    ),
    param("coil_voltage", UnitKind::Voltage, &[]),
    param("contact_current", UnitKind::Current, &["contact_rating"]),
    param("capacity", UnitKind::Charge, &[]),
    param("chemistry", UnitKind::Text, &[]),
    param(
        "speed",
        UnitKind::RotationalSpeed,
        &["rpm", "no_load_speed"],
    ),
    param("stall_current", UnitKind::Current, &[]),
    param("torque", UnitKind::Text, &["stall_torque"]),
    param("step_angle", UnitKind::Angle, &[]),
    param("gear_ratio", UnitKind::Text, &[]),
    param("resolution", UnitKind::Text, &[]),
    param("diagonal", UnitKind::Length, &["screen_size"]),
    param("measurement_range", UnitKind::Text, &["range"]),
    param("accuracy", UnitKind::Text, &[]),
    param(
        "temperature",
        UnitKind::Temperature,
        &["operating_temperature"],
    ),
    param("thread", UnitKind::Text, &[]),
    param("material", UnitKind::Text, &[]),
    param("head_type", UnitKind::Text, &["head"]),
    param("wire_gauge", UnitKind::Number, &["awg"]),
    param("trip_current", UnitKind::Current, &[]),
    param("hold_current", UnitKind::Current, &[]),
    param("sound_level", UnitKind::Text, &[]),
    param("mounting", UnitKind::Text, &["mount", "mounting_type"]),
];

/// The category with this id.
pub fn find_category(id: &str) -> Option<&'static Category> {
    CATEGORIES.iter().find(|category| category.id == id)
}

/// Whether stock can be counted in this unit.
pub fn is_stock_unit(unit: &str) -> bool {
    STOCK_UNITS.contains(&unit)
}

/// The dictionary entry for a key or alias in any letter case, with an optional bound suffix.
pub fn resolve_param(key: &str) -> Option<ResolvedParam> {
    if let Some(def) = find_param(key) {
        return Some(ResolvedParam { def, bound: None });
    }
    let (base, suffix) = key.rsplit_once('_')?;
    let bound = Bound::ALL
        .iter()
        .copied()
        .find(|bound| suffix.eq_ignore_ascii_case(bound.as_str()))?;
    let def = find_param(base).filter(|def| def.kind.is_quantity())?;
    Some(ResolvedParam {
        def,
        bound: Some(bound),
    })
}

fn find_param(name: &str) -> Option<&'static ParamDef> {
    PARAMS.iter().find(|def| {
        std::iter::once(&def.key)
            .chain(def.aliases)
            .any(|known| known.eq_ignore_ascii_case(name))
    })
}

/// The whole catalog, as told to agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogDescription {
    /// The categories a part can have.
    pub categories: Vec<CategoryDescription>,
    /// The units stock can be counted in; the first is the default.
    pub stock_units: Vec<String>,
    /// The known parameter keys. A key whose kind is neither `number` nor `text` also exists
    /// with the suffixes `_min`, `_max` and `_typ`.
    pub params: Vec<ParamDescription>,
}

/// A category, as told to agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CategoryDescription {
    /// The value for a part's `category`.
    pub id: String,
    /// What belongs in it.
    pub description: String,
    /// The parameter that identifies a part of this category; always give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_param: Option<String>,
}

/// A parameter key, as told to agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParamDescription {
    /// The canonical key.
    pub key: String,
    /// How the value is read.
    pub kind: UnitKind,
    /// Other names that are accepted for the key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

/// Describes the whole catalog.
pub fn describe() -> CatalogDescription {
    let owned = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
    CatalogDescription {
        categories: CATEGORIES
            .iter()
            .map(|category| CategoryDescription {
                id: category.id.to_owned(),
                description: category.description.to_owned(),
                identity_param: category.identity_param.map(str::to_owned),
            })
            .collect(),
        stock_units: owned(STOCK_UNITS),
        params: PARAMS
            .iter()
            .map(|def| ParamDescription {
                key: def.key.to_owned(),
                kind: def.kind,
                aliases: owned(def.aliases),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::json;

    use super::*;

    /// The part of the specification between two markers.
    fn spec(from: &str, to: &str) -> &'static str {
        let spec = include_str!("../../../docs/SPEC.md");
        let (_, rest) = spec.split_once(from).unwrap();
        rest.split_once(to).map_or(rest, |(section, _)| section)
    }

    /// The cells of the table rows that start with a code span.
    fn rows(section: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
        section
            .lines()
            .filter(|line| line.starts_with("| `"))
            .map(|line| line.trim_matches('|').split('|').map(str::trim).collect())
    }

    /// The code spans of a cell.
    fn codes(cell: &'static str) -> Vec<&'static str> {
        cell.split('`').skip(1).step_by(2).collect()
    }

    #[test]
    fn categories_and_units_match_the_specification() {
        let appendix = spec("## Appendix A", "## Appendix B");
        let documented: Vec<_> = rows(appendix)
            .map(|cells| {
                let names = codes(cells[0]);
                category(names[0], cells[1], names.get(1).copied())
            })
            .collect();
        assert_eq!(CATEGORIES, documented);
        let units = codes(spec("**Stock units:**", "\n"));
        assert_eq!(STOCK_UNITS, units);
    }

    #[test]
    fn params_match_the_specification() {
        let documented: Vec<_> = rows(spec("## Appendix B", "\n## "))
            .map(|cells| {
                let kind = cells[1].split(" (").next().unwrap().replace(' ', "_");
                (codes(cells[0])[0], kind, codes(cells[2]))
            })
            .collect();
        let actual: Vec<_> = PARAMS
            .iter()
            .map(|def| (def.key, def.kind.as_str().to_owned(), def.aliases.to_vec()))
            .collect();
        assert_eq!(actual, documented);
    }

    #[test]
    fn names_are_unique_and_valid() {
        let mut seen = HashSet::new();
        for def in PARAMS {
            for name in std::iter::once(&def.key).chain(def.aliases) {
                assert!(seen.insert(*name), "{name} is used twice");
                crate::validate::param_key("key", name).unwrap();
                // Otherwise the name could be read as a bound of another key.
                assert!(
                    !Bound::ALL
                        .iter()
                        .any(|b| name.ends_with(&format!("_{}", b.as_str())))
                );
            }
        }
    }

    #[test]
    fn identity_params_are_quantities_in_the_dictionary() {
        let identities: Vec<_> = CATEGORIES.iter().filter_map(|c| c.identity_param).collect();
        assert_eq!(identities.len(), 4);
        for key in identities {
            let resolved = resolve_param(key).unwrap();
            assert_eq!(resolved.key(), key);
            assert!(resolved.def.kind.is_quantity());
        }
    }

    #[test]
    fn looks_up_categories_and_units() {
        assert_eq!(
            find_category("resistor").unwrap().identity_param,
            Some("resistance")
        );
        assert_eq!(find_category("Resistor"), None);
        assert_eq!(find_category("widget"), None);
        assert!(is_stock_unit("pcs"));
        assert!(!is_stock_unit("kg"));
    }

    #[test]
    fn resolves_keys_aliases_and_bounds() {
        for (key, canonical) in [
            ("resistance", "resistance"),
            ("R", "resistance"),
            ("Ohms", "resistance"),
            ("resistance_max", "resistance_max"),
            ("ohms_MIN", "resistance_min"),
            ("vcc_typ", "supply_voltage_typ"),
            ("max_voltage", "voltage_rating"),
            ("max_voltage_max", "voltage_rating_max"),
            ("vgs_th", "gate_threshold_voltage"),
            ("vgs_th_max", "gate_threshold_voltage_max"),
            ("hfe", "gain"),
        ] {
            assert_eq!(resolve_param(key).unwrap().key(), canonical, "{key}");
        }
        let resolved = resolve_param("resistance_max").unwrap();
        assert_eq!(resolved.def.key, "resistance");
        assert_eq!(resolved.bound, Some(Bound::Max));
    }

    #[test]
    fn unknown_keys_do_not_resolve() {
        for key in [
            "",
            "_",
            "_max",
            "max",
            "flavour",
            "flavour_max",
            "resistance_avg",
            "resistance_",
            // Numbers and texts have no bounds.
            "gain_max",
            "color_min",
            "resistance_max_max",
        ] {
            assert_eq!(resolve_param(key), None, "{key}");
        }
    }

    #[test]
    fn describes_everything() {
        let description = describe();
        let json = json!(description);
        assert_eq!(
            json["categories"].as_array().unwrap().len(),
            CATEGORIES.len()
        );
        assert_eq!(json["params"].as_array().unwrap().len(), PARAMS.len());
        assert_eq!(json["stock_units"], json!(STOCK_UNITS));
        assert_eq!(
            json["params"][0],
            json!({"key": "resistance", "kind": "resistance", "aliases": ["r", "ohm", "ohms"]})
        );
        assert_eq!(
            serde_json::from_value::<CatalogDescription>(json).unwrap(),
            description
        );
    }
}

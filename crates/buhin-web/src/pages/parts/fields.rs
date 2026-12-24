//! From a part to the text of its form and back (DESIGN section 4.4).

use std::collections::BTreeMap;

use buhin_core::model::{Dimensions, MountingHole, ParamValue, Part};
use buhin_core::ops::parts::{DimensionsPatch, PartCreateInput, PartPatch};
use buhin_core::patch::Patch;
use buhin_core::{Error, Result};
use serde_json::{Map, Value};

use crate::format::{entries, parse_decimal, parse_param, parse_quantity, parse_whole};
use crate::page::Values;
use crate::problem::LineNumbers;

/// What the form shows for a stored part.
pub(super) fn shown(part: &Part) -> Values {
    let text = |value: &Option<String>| value.clone().unwrap_or_default();
    let number = |value: &Option<f64>| value.map_or(String::new(), |value| value.to_string());
    let mut size = part.dimensions.clone();
    let holes = size.mounting_holes.iter();
    let holes = holes.map(|hole| format!("{}, {}, {}", hole.x_mm, hole.y_mm, hole.diameter_mm));
    let holes: Vec<_> = holes.collect();
    let (params, tags) = (part.params.iter(), part.tags.iter());
    let params = params
        .filter(|(_, value)| !has_line_break(&value.text))
        .map(|(key, value)| format!("{key}: {}", value.text));
    let params: Vec<_> = params.collect();
    let tags: Vec<_> = tags
        .filter(|tag| !has_line_break(tag))
        .map(String::as_str)
        .collect();
    let extra = match part.extra.is_empty() {
        true => String::new(),
        false => extra_text(&part.extra),
    };
    let mut values = vec![
        ("name", part.name.clone()),
        ("category", part.category.clone()),
        ("location", text(&part.location)),
        ("manufacturer", text(&part.manufacturer)),
        ("mpn", text(&part.mpn)),
        ("package", text(&part.package)),
        ("params", params.join("\n")),
        ("dimensions-mounting_holes", holes.join("\n")),
        ("dimensions-notes", size.notes.clone()),
        ("tags", tags.join("\n")),
        ("description", part.description.clone()),
        ("notes", part.notes.clone()),
        ("extra", extra),
    ];
    let pins = size.pin_count.map(f64::from);
    values.push(("dimensions-pin_count", number(&pins)));
    let measures = measures(&mut size).map(|(name, value)| (name, number(value)));
    let values = values.into_iter().chain(measures);
    let values: Vec<_> = values
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
    values.into()
}

/// The entries that a line of a list cannot show, one text each: a save keeps them.
pub(super) fn kept(part: &Part) -> (Vec<String>, Vec<String>) {
    let params = part.params.iter();
    let params = params.filter(|(_, value)| has_line_break(&value.text));
    let params = params.map(|(key, value)| format!("{key}: {}", value.text));
    let tags = part.tags.iter().filter(|tag| has_line_break(tag)).cloned();
    (params.collect(), tags.collect())
}

/// Extra data as the pages show it.
pub(super) fn extra_text(extra: &Map<String, Value>) -> String {
    // The alternate form of a JSON value has lines and two spaces for each level.
    format!("{:#}", Value::Object(extra.clone()))
}

fn has_line_break(text: &str) -> bool {
    text.contains(['\n', '\r'])
}

/// The fields of the dimensions that are measures.
fn measures(size: &mut Dimensions) -> [(&'static str, &mut Option<f64>); 7] {
    [
        ("dimensions-length_mm", &mut size.length_mm),
        ("dimensions-width_mm", &mut size.width_mm),
        ("dimensions-height_mm", &mut size.height_mm),
        ("dimensions-diameter_mm", &mut size.diameter_mm),
        ("dimensions-pin_pitch_mm", &mut size.pin_pitch_mm),
        ("dimensions-row_spacing_mm", &mut size.row_spacing_mm),
        ("dimensions-weight_g", &mut size.weight_g),
    ]
}

/// The line of each tag, whose errors the operation numbers from 0.
pub(super) fn tag_lines(values: &Values) -> LineNumbers {
    let tags = entries(values.get("tags")).enumerate();
    tags.map(|(index, (line, _))| (index.to_string(), line))
        .collect()
}

/// The input of `part_create`, or everything that is wrong with the form.
pub(super) fn create(values: &Values) -> Result<PartCreateInput, Vec<Error>> {
    let mut entered = read(values, &BTreeMap::new());
    let stock_unit = values.optional("stock_unit").unwrap_or("pcs");
    let initial_stock = values.optional("initial_stock").map_or(Ok(0), |text| {
        parse_quantity("initial_stock", text, stock_unit)
    });
    let initial_stock = entered.keep(initial_stock).unwrap_or_default();
    let allow_duplicate = match values.get("allow_duplicate") {
        "" => false,
        "true" => true,
        _ => {
            entered.refuse("allow_duplicate", super::NOT_A_TICK);
            false
        }
    };
    if !entered.errors.is_empty() {
        return Err(entered.errors);
    }
    let text = |name| values.optional(name).map(str::to_owned);
    Ok(PartCreateInput {
        name: text("name").unwrap_or_default(),
        category: text("category").unwrap_or_default(),
        description: text("description").unwrap_or_default(),
        manufacturer: text("manufacturer"),
        mpn: text("mpn"),
        package: text("package"),
        stock_unit: stock_unit.to_owned(),
        location: text("location"),
        tags: entered.tags,
        dimensions: entered.dimensions,
        params: entered.params,
        extra: entered.extra,
        notes: text("notes").unwrap_or_default(),
        initial_stock,
        offers: Vec::new(),
        allow_duplicate,
    })
}

/// What a submitted form changes.
#[derive(Default)]
pub(super) struct Changes {
    pub(super) patch: PartPatch,
    /// The names of the controls whose value is not the stored one.
    pub(super) differing: Vec<&'static str>,
    /// What is wrong with the form. The patch is complete only without any.
    pub(super) errors: Vec<Error>,
}

/// Compares the form with the stored part. A value that is written in another way, such as
/// `2.50` for `2.5`, is no change.
pub(super) fn changes(part: &Part, values: &Values) -> Changes {
    let entered = read(values, &part.params);
    let stored = shown(part);
    let mut patch = PartPatch::default();
    let mut differing = Vec::new();

    let text = |name| values.optional(name).map(str::to_owned);
    for (name, target) in [("name", &mut patch.name), ("category", &mut patch.category)] {
        if values.get(name) != stored.get(name) {
            differing.push(name);
            *target = text(name);
        }
    }
    let mut size = DimensionsPatch::default();
    for (name, target) in [
        ("location", &mut patch.location),
        ("manufacturer", &mut patch.manufacturer),
        ("mpn", &mut patch.mpn),
        ("package", &mut patch.package),
        ("description", &mut patch.description),
        ("notes", &mut patch.notes),
        ("dimensions-notes", &mut size.notes),
    ] {
        if values.optional(name) != stored.optional(name) {
            differing.push(name);
            *target = to_patch(text(name));
        }
    }

    let (mut old, mut new) = (part.dimensions.clone(), entered.dimensions);
    let targets = [
        &mut size.length_mm,
        &mut size.width_mm,
        &mut size.height_mm,
        &mut size.diameter_mm,
        &mut size.pin_pitch_mm,
        &mut size.row_spacing_mm,
        &mut size.weight_g,
    ];
    let measures = measures(&mut old).into_iter().zip(measures(&mut new));
    for (((name, old), (_, new)), target) in measures.zip(targets) {
        if old != new {
            differing.push(name);
            *target = to_patch(*new);
        }
    }
    if old.pin_count != new.pin_count {
        differing.push("dimensions-pin_count");
        size.pin_count = to_patch(new.pin_count);
    }
    if old.mounting_holes != new.mounting_holes {
        differing.push("dimensions-mounting_holes");
        let holes = Some(new.mounting_holes).filter(|holes| !holes.is_empty());
        size.mounting_holes = to_patch(holes);
    }
    if differing.iter().any(|name| name.starts_with("dimensions-")) {
        patch.dimensions = Patch::Set(size);
    }

    let visible = part.tags.iter().filter(|tag| !has_line_break(tag));
    if !visible.map(|tag| tag.trim()).eq(&entered.tags) {
        differing.push("tags");
        patch.tags = Patch::Set([entered.tags, kept(part).1].concat());
    }
    let mut params = entered.params;
    params.retain(|key, _| !entered.unchanged.contains(key));
    for (key, value) in &part.params {
        if !has_line_break(&value.text) && !entered.unchanged.contains(key) {
            params.entry(key.clone()).or_insert(Value::Null);
        }
    }
    if !params.is_empty() {
        differing.push("params");
        patch.params = Patch::Set(params);
    }

    if values.get("extra").trim() != stored.get("extra") {
        let mut extra = entered.extra;
        let removed = part.extra.keys().filter(|key| !extra.contains_key(*key));
        let removed: Vec<_> = removed.map(|key| (key.clone(), Value::Null)).collect();
        extra.retain(|key, value| match part.extra.get(key) {
            Some(stored) => stored != value,
            // Nothing is there that `null` could remove.
            None => !value.is_null(),
        });
        extra.extend(removed);
        if !extra.is_empty() {
            differing.push("extra");
            let cleared = values.optional("extra").is_none();
            patch.extra = to_patch((!cleared).then_some(extra));
        }
    }
    Changes {
        patch,
        differing,
        errors: entered.errors,
    }
}

fn to_patch<T>(value: Option<T>) -> Patch<T> {
    value.map_or(Patch::Clear, Patch::Set)
}

/// The values that need more than their text.
#[derive(Default)]
struct Entered {
    dimensions: Dimensions,
    tags: Vec<String>,
    /// By canonical key, as they were typed.
    params: BTreeMap<String, Value>,
    /// The keys of `params` whose stored value is the same.
    unchanged: Vec<String>,
    extra: Map<String, Value>,
    errors: Vec<Error>,
}

impl Entered {
    fn refuse(&mut self, field: &str, text: impl Into<String>) {
        self.errors.push(Error::invalid_input(field, text.into()));
    }

    /// The value, or notes what is wrong with it.
    fn keep<T>(&mut self, value: Result<T>) -> Option<T> {
        value.map_err(|error| self.errors.push(error)).ok()
    }
}

/// Reads the form. `stored` has the parameters of the part, which are not read again.
fn read(values: &Values, stored: &BTreeMap<String, ParamValue>) -> Entered {
    let mut entered = Entered::default();
    if values.optional("name").is_none() {
        entered.refuse("name", "enter a name.");
    }
    if values.optional("category").is_none() {
        entered.refuse("category", "choose a category.");
    }

    let mut size = Dimensions::default();
    for (name, target) in measures(&mut size) {
        let text = values.optional(name);
        *target = text.and_then(|text| entered.keep(parse_decimal(&path(name), text)));
    }
    const PINS: &str = "dimensions-pin_count";
    size.pin_count = values.optional(PINS).and_then(|text| {
        let field = path(PINS);
        let pins = parse_whole(&field, text).and_then(|pins| {
            u32::try_from(pins)
                .map_err(|_| Error::invalid_input(&field, "this number is too large."))
        });
        entered.keep(pins)
    });
    for (line, entry) in entries(values.get("dimensions-mounting_holes")) {
        match hole(entry) {
            Some(hole) => size.mounting_holes.push(hole),
            None => {
                let text = "enter x, y and the diameter in mm, for example “3.5, 3.5, 3.2”.";
                let field = path("dimensions-mounting_holes");
                entered.refuse(&field, format!("line {line}: {text}"));
            }
        }
    }
    let notes = values.optional("dimensions-notes");
    size.notes = notes.unwrap_or_default().to_owned();
    entered.dimensions = size;

    let tags = entries(values.get("tags")).map(|(_, tag)| tag.to_owned());
    entered.tags = tags.collect();
    for (line, entry) in entries(values.get("params")) {
        if let Err(text) = param(entry, stored, &mut entered) {
            entered.refuse("params", format!("line {line}: {text}"));
        }
    }
    if let Some(text) = values.optional("extra") {
        match serde_json::from_str(text) {
            Ok(Value::Object(extra)) => entered.extra = extra,
            Ok(_) => entered.refuse("extra", "enter one JSON object, for example {\"reel\": 7}."),
            Err(error) => {
                let place = format!("line {}, column {}", error.line(), error.column());
                entered.refuse(
                    "extra",
                    format!("this is not valid JSON: look at {place}. Example: {{\"reel\": 7}}."),
                );
            }
        }
    }
    entered
}

/// The path of a dimension in the input of the operation.
fn path(name: &str) -> String {
    name.replace('-', ".")
}

fn hole(entry: &str) -> Option<MountingHole> {
    let mut numbers = entry.split(',').map(|text| parse_decimal("", text).ok());
    let hole = MountingHole {
        x_mm: numbers.next()??,
        y_mm: numbers.next()??,
        diameter_mm: numbers.next()??,
    };
    numbers.next().is_none().then_some(hole)
}

/// Reads one parameter, or says what is wrong with its line.
fn param(
    entry: &str,
    stored: &BTreeMap<String, ParamValue>,
    entered: &mut Entered,
) -> Result<(), String> {
    let (key, text) = entry
        .split_once(':')
        .map(|(key, text)| (key.trim(), text.trim()))
        .filter(|(key, text)| !key.is_empty() && !text.is_empty())
        .ok_or("write a key, a colon and a value, for example “resistance: 4k7”.")?;
    let is_stored = |key: &str, text: &str| {
        let stored = stored.get(key);
        stored.is_some_and(|stored| stored.text.trim() == text)
    };
    let (key, is_unchanged) = if is_stored(key, text) {
        (key.to_owned(), true)
    } else {
        let resolved = parse_param("params", key, text);
        let resolved = resolved.map_err(|error| error.message().to_owned())?;
        let is_unchanged = is_stored(&resolved.key, &resolved.value.text);
        (resolved.key, is_unchanged)
    };
    if entered.params.contains_key(&key) {
        return Err(format!(
            "“{key}” is already in an earlier line. Remove one of the two."
        ));
    }
    if is_unchanged {
        entered.unchanged.push(key.clone());
    }
    entered.params.insert(key, Value::from(text));
    Ok(())
}

#[cfg(test)]
mod tests;

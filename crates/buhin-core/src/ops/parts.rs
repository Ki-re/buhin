//! Parts.

use std::collections::BTreeMap;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::catalog::{CATEGORIES, STOCK_UNITS, find_category, is_stock_unit};
use crate::error::{ConflictReason, Error, Result};
use crate::id::PartId;
use crate::model::{Dimensions, MovementReason, Part};
use crate::op::{Idempotency, Op, OpKind, Paths, Tx};
use crate::params::resolve_all;
use crate::store::ledger::{self, Movement};
use crate::store::parts::{
    DuplicateKeys, MatchedKey, NewPart, find_duplicates, identity_value, insert_part, load_part,
    load_summary, write_params,
};
use crate::store::search::reindex_part;
use crate::validate;

/// How many similar parts one error returns.
const MAX_CANDIDATES: usize = 20;

/// Returns a part.
pub struct PartGet;

/// Which part.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PartGetInput {
    /// The part.
    pub part_id: PartId,
}

/// A part with everything known about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PartOutput {
    /// The part.
    pub part: Part,
}

impl Op for PartGet {
    const NAME: &'static str = "part_get";
    const DESCRIPTION: &'static str = "Return everything known about one part: description, \
        dimensions, parameters, offers with prices, attachments, stock on hand and the stock \
        each project holds.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = PartGetInput;
    type Output = PartOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let part = load_part(tx, input.part_id)?;
        Ok(PartOutput { part })
    }
}

/// A part as it was saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PartSavedOutput {
    /// The part.
    pub part: Part,
    /// What to look at although the part was saved, such as a parameter key that is not in the
    /// dictionary.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Creates a part.
pub struct PartCreate;

/// The part to create.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PartCreateInput {
    /// What the part is called, such as `10k 0805 1% resistor`.
    pub name: String,
    /// A category from catalog_describe.
    pub category: String,
    /// What the part is and does.
    #[serde(default)]
    pub description: String,
    /// Who makes it.
    #[serde(default)]
    pub manufacturer: Option<String>,
    /// Manufacturer part number.
    #[serde(default)]
    pub mpn: Option<String>,
    /// Case or package such as `0805` or `SOT-23`.
    #[serde(default)]
    pub package: Option<String>,
    /// The unit stock is counted in, from catalog_describe. It cannot be changed later.
    #[serde(default = "default_stock_unit")]
    pub stock_unit: String,
    /// Where it is stored.
    #[serde(default)]
    pub location: Option<String>,
    /// Free labels.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Its size.
    #[serde(default)]
    pub dimensions: Dimensions,
    /// Its electrical and other values by key, such as `{"resistance": "4k7"}`. The keys are in
    /// catalog_describe; a range is given as `<key>_min` and `<key>_max`.
    #[serde(default)]
    #[schemars(schema_with = "params_schema")]
    pub params: BTreeMap<String, Value>,
    /// Free-form data that fits no other field.
    #[serde(default)]
    pub extra: Map<String, Value>,
    /// Remarks.
    #[serde(default)]
    pub notes: String,
    /// The number of stock units already on the shelf.
    #[serde(default)]
    #[schemars(range(min = 0, max = 1_000_000_000))]
    pub initial_stock: i64,
    /// Create the part although a similar one exists. Only for a different component.
    #[serde(default)]
    pub allow_duplicate: bool,
}

fn default_stock_unit() -> String {
    "pcs".to_owned()
}

fn params_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": "object",
        "additionalProperties": {"type": ["string", "number", "boolean"]},
    })
}

impl Op for PartCreate {
    const NAME: &'static str = "part_create";
    const DESCRIPTION: &'static str = "Save a new component in the inventory, optionally with \
        the stock already owned. Give electrical values as `params`, with the keys of \
        catalog_describe; an unknown key is stored and named in `warnings`. \
        `possible_duplicate`: similar parts exist and are listed. Use the id of one of them, or \
        repeat the call with `allow_duplicate: true` if this is a different component. \
        `conflict`: the part with this manufacturer and MPN exists and is returned. Use its id.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Required,
    };
    const PATHS: Paths = Paths::None;
    type Input = PartCreateInput;
    type Output = PartSavedOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let part = NewPart {
            name: input.name.clone(),
            category: input.category.clone(),
            description: input.description.clone(),
            manufacturer: input.manufacturer.clone(),
            mpn: input.mpn.clone(),
            package: input.package.clone(),
            stock_unit: input.stock_unit.clone(),
            location: input.location.clone(),
            tags: input.tags.clone(),
            dimensions: input.dimensions.clone(),
            extra: input.extra.clone(),
            notes: input.notes.clone(),
        };
        check_fields("", &part)?;
        validate::quantity_or_zero("initial_stock", input.initial_stock)?;
        let params = resolve_all("params", &input.params)?;
        let keys = DuplicateKeys {
            identity: identity_value(&part.category, &params.values),
            ..part.keys()
        };
        check_duplicates(tx, &keys, input.allow_duplicate)?;

        let id = tx.new_id();
        insert_part(tx, id, &part)?;
        write_params(tx, id, &params.values)?;
        if input.initial_stock > 0 {
            ledger::post(
                tx,
                Movement {
                    part_id: id,
                    quantity: input.initial_stock,
                    reason: MovementReason::Adjust,
                    project_id: None,
                    offer_id: None,
                    unit_cost: None,
                    currency: None,
                    note: "initial stock".to_owned(),
                },
            )?;
        }
        reindex_part(tx, id)?;
        Ok(PartSavedOutput {
            part: load_part(tx, id)?,
            warnings: params.warnings,
        })
    }
}

/// Checks the descriptive fields. `prefix` is the path of the object that holds them.
fn check_fields(prefix: &str, part: &NewPart) -> Result<()> {
    let path = |field: &str| format!("{prefix}{field}");
    validate::name(&path("name"), &part.name)?;
    if find_category(&part.category).is_none() {
        let allowed: Vec<_> = CATEGORIES.iter().map(|category| category.id).collect();
        return Err(not_in_catalog(
            &path("category"),
            "category",
            &part.category,
            &allowed,
        ));
    }
    if !is_stock_unit(&part.stock_unit) {
        return Err(not_in_catalog(
            &path("stock_unit"),
            "stock unit",
            &part.stock_unit,
            STOCK_UNITS,
        ));
    }
    for (field, text) in [
        ("manufacturer", &part.manufacturer),
        ("mpn", &part.mpn),
        ("package", &part.package),
        ("location", &part.location),
    ] {
        if let Some(text) = text {
            validate::line(&path(field), text)?;
        }
    }
    validate::long_text(&path("description"), &part.description)?;
    validate::long_text(&path("notes"), &part.notes)?;
    validate::long_text(&path("dimensions.notes"), &part.dimensions.notes)?;
    validate::mounting_hole_count(
        &path("dimensions.mounting_holes"),
        part.dimensions.mounting_holes.len(),
    )?;
    validate::tags(&path("tags"), &part.tags)?;
    validate::extra(&path("extra"), &part.extra)
}

fn not_in_catalog(field: &str, kind: &str, value: &str, allowed: &[&str]) -> Error {
    Error::invalid_input(field, format!("there is no {kind} `{value}`"))
        .with_hint(format!("Send one of: {}.", allowed.join(", ")))
        .with_detail("allowed", allowed)
}

/// The unique key of `existing` was given for another part.
fn hard_key_conflict(tx: &Tx<'_>, existing: PartId) -> Result<Error> {
    Ok(Error::conflict(
        ConflictReason::UniqueKey,
        "the inventory already has a part with this manufacturer and MPN",
    )
    .with_hint("Use the id of the existing part, or correct the manufacturer or the MPN.")
    .with_detail("existing", load_summary(tx, existing)?))
}

fn check_duplicates(tx: &Tx<'_>, keys: &DuplicateKeys, allow_duplicate: bool) -> Result<()> {
    let duplicates = find_duplicates(tx, keys)?;
    if let Some((id, _)) = duplicates.iter().find(|(_, key)| *key == MatchedKey::Hard) {
        return Err(hard_key_conflict(tx, *id)?);
    }
    if allow_duplicate || duplicates.is_empty() {
        return Ok(());
    }
    // One part can share several keys; its entries are neighbours.
    let mut ids: Vec<PartId> = duplicates.into_iter().map(|(id, _)| id).collect();
    ids.dedup();
    let candidates = ids
        .iter()
        .take(MAX_CANDIDATES)
        .map(|id| load_summary(tx, *id))
        .collect::<Result<Vec<_>>>()?;
    let error = Error::possible_duplicate(candidates);
    if ids.len() <= MAX_CANDIDATES {
        return Err(error);
    }
    let hint = format!(
        "{} Only the {MAX_CANDIDATES} oldest of {} similar parts are listed.",
        error.hint().unwrap_or_default(),
        ids.len()
    );
    Err(error.with_hint(hint))
}

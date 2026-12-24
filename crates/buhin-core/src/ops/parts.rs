//! Parts.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::catalog::{CATEGORIES, STOCK_UNITS, find_category, is_stock_unit};
use crate::error::{ConflictReason, Error, Result};
use crate::id::PartId;
use crate::model::{Dimensions, MovementReason, Part};
use crate::normalize::{mfr_key, mpn_key, name_key, package_key};
use crate::op::{Idempotency, Op, OpKind, Paths, Tx};
use crate::store::ledger::{self, Movement};
use crate::store::parts::{
    DuplicateKeys, MatchedKey, NewPart, find_duplicates, insert_part, load_part, load_summary,
};
use crate::store::search::reindex_part;
use crate::validate;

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

impl Op for PartCreate {
    const NAME: &'static str = "part_create";
    const DESCRIPTION: &'static str = "Save a new component in the inventory, optionally with \
        the stock already owned. When a similar part exists the call fails and returns it: use \
        that part's id, or repeat the call with `allow_duplicate: true` if this is a different \
        component.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Required,
    };
    const PATHS: Paths = Paths::None;
    type Input = PartCreateInput;
    type Output = PartOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        check_fields(input)?;
        check_duplicates(tx, input)?;

        let id = tx.new_id();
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
        insert_part(tx, id, &part)?;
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
        let part = load_part(tx, id)?;
        Ok(PartOutput { part })
    }
}

fn check_fields(input: &PartCreateInput) -> Result<()> {
    validate::name("name", &input.name)?;
    if find_category(&input.category).is_none() {
        let allowed: Vec<_> = CATEGORIES.iter().map(|category| category.id).collect();
        return Err(not_in_catalog("category", &input.category, &allowed));
    }
    if !is_stock_unit(&input.stock_unit) {
        return Err(not_in_catalog("stock_unit", &input.stock_unit, STOCK_UNITS));
    }
    for (field, text) in [
        ("manufacturer", &input.manufacturer),
        ("mpn", &input.mpn),
        ("package", &input.package),
        ("location", &input.location),
    ] {
        if let Some(text) = text {
            validate::line(field, text)?;
        }
    }
    validate::long_text("description", &input.description)?;
    validate::long_text("notes", &input.notes)?;
    validate::long_text("dimensions.notes", &input.dimensions.notes)?;
    validate::mounting_hole_count(
        "dimensions.mounting_holes",
        input.dimensions.mounting_holes.len(),
    )?;
    validate::tags("tags", &input.tags)?;
    validate::extra("extra", &input.extra)?;
    validate::quantity_or_zero("initial_stock", input.initial_stock)
}

fn not_in_catalog(field: &str, value: &str, allowed: &[&str]) -> Error {
    Error::invalid_input(field, format!("there is no {field} `{value}`"))
        .with_hint(format!("Send one of: {}.", allowed.join(", ")))
        .with_detail("allowed", allowed)
}

fn check_duplicates(tx: &Tx<'_>, input: &PartCreateInput) -> Result<()> {
    let keys = DuplicateKeys {
        name_key: name_key(&input.name),
        mfr_key: input
            .manufacturer
            .as_deref()
            .map(mfr_key)
            .unwrap_or_default(),
        mpn_key: input.mpn.as_deref().and_then(mpn_key),
        category: input.category.clone(),
        package_key: input
            .package
            .as_deref()
            .map(package_key)
            .unwrap_or_default(),
        identity: None,
        offers: Vec::new(),
    };
    let duplicates = find_duplicates(tx, &keys)?;
    if let Some((id, _)) = duplicates.iter().find(|(_, key)| *key == MatchedKey::Hard) {
        return Err(Error::conflict(
            ConflictReason::UniqueKey,
            "the inventory already has a part with this manufacturer and MPN",
        )
        .with_hint("Use the id of the existing part, or correct the manufacturer or the MPN.")
        .with_detail("existing", load_summary(tx, *id)?));
    }
    if input.allow_duplicate || duplicates.is_empty() {
        return Ok(());
    }
    // One part can share several keys; its entries are neighbours.
    let mut ids: Vec<PartId> = duplicates.into_iter().map(|(id, _)| id).collect();
    ids.dedup();
    let candidates = ids
        .into_iter()
        .map(|id| load_summary(tx, id))
        .collect::<Result<Vec<_>>>()?;
    Err(Error::possible_duplicate(candidates))
}

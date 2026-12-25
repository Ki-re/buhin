//! The shared shapes (ARCHITECTURE section 4, "Model") that operations return and the store keeps.
//!
//! Optional and empty fields are left out of the output, and read back as absent.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::id::{AttachmentId, MovementId, OfferId, PartId, ProjectId, SupplierId};
use crate::money::{Currency, Money};
use crate::text::text_enum;
use crate::time::Timestamp;
use crate::validate;

/// A component with everything known about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Part {
    /// The part.
    pub id: PartId,
    /// What the part is called.
    pub name: String,
    /// A category of the catalog.
    pub category: String,
    /// What the part is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Who makes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    /// Manufacturer part number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mpn: Option<String>,
    /// Case or package such as `0805`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// The unit stock is counted in.
    pub stock_unit: String,
    /// Where it is stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Free labels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Its size.
    #[serde(default, skip_serializing_if = "Dimensions::is_empty")]
    pub dimensions: Dimensions,
    /// Values by parameter key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, ParamValue>,
    /// Free-form data.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
    /// Remarks.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Stock on hand.
    pub on_hand: i64,
    /// Goes up with every edit; stock changes leave it alone.
    pub revision: i64,
    /// Whether the part is archived.
    pub archived: bool,
    /// When it was added.
    pub created_at: Timestamp,
    /// When it was last edited.
    pub updated_at: Timestamp,
    /// What suppliers ask for it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<Offer>,
    /// Its files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    /// The stock projects have taken.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allocations: Vec<Allocation>,
}

/// What a search result says about a part: enough to choose without a second call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PartSummary {
    /// The part.
    pub id: PartId,
    /// What the part is called.
    pub name: String,
    /// A category of the catalog.
    pub category: String,
    /// Who makes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    /// Manufacturer part number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mpn: Option<String>,
    /// Case or package such as `0805`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// The unit stock is counted in.
    pub stock_unit: String,
    /// Stock on hand.
    pub on_hand: i64,
    /// Where it is stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Whether the part is archived.
    pub archived: bool,
    /// Free labels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Canonical text by parameter key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
    /// Its size.
    #[serde(
        default,
        deserialize_with = "known_dimensions",
        skip_serializing_if = "Dimensions::is_empty"
    )]
    pub dimensions: Dimensions,
    /// The lowest unit price in each currency.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub best_prices: Vec<BestPrice>,
    /// Its files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentRef>,
}

/// The lowest unit price of a part in one currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BestPrice {
    /// Derived: rounded half-up.
    pub unit_price: Money,
    /// The currency of the price.
    pub currency: Currency,
    /// The name of the supplier who asks it.
    pub supplier: String,
}

/// An attachment as listed in a part summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentRef {
    /// The attachment.
    pub id: AttachmentId,
    /// What the file is.
    pub kind: AttachmentKind,
    /// The name of the file.
    pub filename: String,
}

/// The stock of a part that a project has drawn and not returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Allocation {
    /// The project.
    pub project_id: ProjectId,
    /// The slug of the project.
    pub slug: String,
    /// The number of stock units.
    pub quantity: i64,
}

/// A shop or distributor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Supplier {
    /// The supplier.
    pub id: SupplierId,
    /// What the supplier is called.
    pub name: String,
}

/// The stored value of a parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParamValue {
    /// Canonical text such as `4.7 kΩ`.
    pub text: String,
    /// The value in `unit`, for a quantity or a number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub num: Option<f64>,
    /// The unit symbol of `num`. A value without a unit (a plain number or text) has none: the
    /// field is absent, never an empty string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

/// The size of a part in millimetres and grams.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Dimensions {
    /// Along X.
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub length_mm: Option<f64>,
    /// Along Y.
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub width_mm: Option<f64>,
    /// Above the board or table.
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub height_mm: Option<f64>,
    /// For a round part.
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub diameter_mm: Option<f64>,
    /// Between the centres of neighbouring pins.
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub pin_pitch_mm: Option<f64>,
    /// The number of pins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_count: Option<u32>,
    /// Between the centres of two pin rows.
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub row_spacing_mm: Option<f64>,
    /// Weight in grams.
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub weight_g: Option<f64>,
    /// The holes to mount it by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounting_holes: Vec<MountingHole>,
    /// Remarks on the measurements.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl Dimensions {
    /// Whether nothing is known.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A hole, measured from the lower-left corner of the outline seen from above, length along X.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MountingHole {
    /// Centre, from the left edge.
    #[serde(deserialize_with = "measure")]
    #[schemars(range(min = 0))]
    pub x_mm: f64,
    /// Centre, from the lower edge.
    #[serde(deserialize_with = "measure")]
    #[schemars(range(min = 0))]
    pub y_mm: f64,
    /// The width of the hole.
    #[serde(deserialize_with = "measure")]
    #[schemars(range(min = 0))]
    pub diameter_mm: f64,
}

fn measure<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    let value = f64::deserialize(deserializer)?;
    // The deserializer does not know the field, so the message names none; its caller reports the
    // path.
    validate::measure("", value)
        .map_err(|_| D::Error::custom("a measure must be a finite number, zero or more"))?;
    Ok(value)
}

fn optional_measure<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    #[derive(Deserialize)]
    struct Measure(#[serde(deserialize_with = "measure")] f64);

    Ok(Option::<Measure>::deserialize(deserializer)?.map(|Measure(value)| value))
}

const DIMENSIONS_FIELDS: &[&str] = &[
    "length_mm",
    "width_mm",
    "height_mm",
    "diameter_mm",
    "pin_pitch_mm",
    "pin_count",
    "row_spacing_mm",
    "weight_g",
    "mounting_holes",
    "notes",
];
const MOUNTING_HOLE_FIELDS: &[&str] = &["x_mm", "y_mm", "diameter_mm"];

/// Reads the dimensions of an answer: fields that this version does not know are dropped, also in
/// a mounting hole. The types themselves stay strict, because they are input too.
fn known_dimensions<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Dimensions, D::Error> {
    fn keep(value: &mut Value, fields: &[&str]) {
        if let Value::Object(object) = value {
            object.retain(|name, _| fields.contains(&name.as_str()));
        }
    }

    let mut value = Value::deserialize(deserializer)?;
    keep(&mut value, DIMENSIONS_FIELDS);
    if let Some(Value::Array(holes)) = value.get_mut("mounting_holes") {
        for hole in holes {
            keep(hole, MOUNTING_HOLE_FIELDS);
        }
    }
    Dimensions::deserialize(value).map_err(D::Error::custom)
}

/// What a supplier asks for a part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Offer {
    /// The offer.
    pub id: OfferId,
    /// The name of the supplier.
    pub supplier: String,
    /// The supplier's order number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    /// The listing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The currency of the prices.
    pub currency: Currency,
    /// Stock units in one pack.
    pub pack_qty: i64,
    /// Minimum order quantity in stock units.
    pub moq: i64,
    /// Price breaks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prices: Vec<PriceBreak>,
    /// Remarks.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// When the price was last checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
    /// A retired offer is history: it is not used for costing.
    pub retired: bool,
}

/// The price of one pack from a quantity on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceBreak {
    /// The smallest order in stock units that gets this price.
    pub min_qty: i64,
    /// The price of one pack.
    pub pack_price: Money,
    /// Derived: the pack price divided by the pack quantity, rounded half-up.
    pub unit_price: Money,
}

text_enum! {
    /// What an attachment is.
    AttachmentKind {
        /// A 3D model such as STEP or STL.
        Model3d = "model3d",
        /// The source of a model, such as OpenSCAD or CadQuery.
        Source = "source",
        /// The manufacturer's datasheet.
        Datasheet = "datasheet",
        /// A picture.
        Image = "image",
        /// A PCB footprint.
        Footprint = "footprint",
        /// A schematic symbol.
        Symbol = "symbol",
        /// Anything else.
        Other = "other",
    }
}

/// A file attached to a part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Attachment {
    /// The attachment.
    pub id: AttachmentId,
    /// What the file is.
    pub kind: AttachmentKind,
    /// The name of the file.
    pub filename: String,
    /// Media type such as `application/pdf`.
    pub media_type: String,
    /// Bytes.
    pub size: u64,
    /// The SHA-256 of the content in lowercase hexadecimal.
    pub sha256: String,
    /// Remarks.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// When it was attached.
    pub created_at: Timestamp,
}

text_enum! {
    /// Why the stock changed.
    MovementReason {
        /// Bought.
        Purchase = "purchase",
        /// Came back from a project.
        Return = "return",
        /// Came with an imported package.
        Import = "import",
        /// Taken for a project.
        Use = "use",
        /// Damaged.
        Broken = "broken",
        /// Missing.
        Lost = "lost",
        /// Corrected to match a count, or the initial stock.
        Adjust = "adjust",
    }
}

/// One entry of the stock ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Movement {
    /// The order of the ledger.
    pub seq: i64,
    /// The movement.
    pub id: MovementId,
    /// The part.
    pub part_id: PartId,
    /// Positive when stock was added, negative when it was taken.
    pub quantity: i64,
    /// Why the stock changed.
    pub reason: MovementReason,
    /// The project it went to or came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// The offer it was bought from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer_id: Option<OfferId>,
    /// The cost of one stock unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_cost: Option<Money>,
    /// The currency of the cost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Currency>,
    /// The stock on hand after this movement.
    pub balance_after: i64,
    /// A remark.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Who made the change.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub actor: String,
    /// When it was recorded.
    pub created_at: Timestamp,
}

text_enum! {
    /// Whether a project accepts changes.
    ProjectStatus {
        /// It accepts changes.
        Active = "active",
        /// It accepts nothing but its restoration.
        Archived = "archived",
    }
}

/// Something that is built from parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    /// The project.
    pub id: ProjectId,
    /// A short unique name that can stand for the id.
    pub slug: String,
    /// What the project is called.
    pub name: String,
    /// What it is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The currency the BOM is costed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Currency>,
    /// Whether it accepts changes.
    pub status: ProjectStatus,
    /// Goes up with every edit.
    pub revision: i64,
    /// When it was created.
    pub created_at: Timestamp,
    /// When it was last edited.
    pub updated_at: Timestamp,
}

/// A part a project needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BomLine {
    /// The part.
    pub part_id: PartId,
    /// The number needed for one build.
    pub quantity: i64,
    /// Reference designators such as `R1, R2`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub refs: String,
    /// The offer this line is pinned to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer_id: Option<OfferId>,
    /// Remarks.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

#[cfg(test)]
mod tests {
    use proptest::num::f64 as floats;
    use proptest::prelude::*;
    use serde::de::DeserializeOwned;
    use serde::de::IntoDeserializer;
    use serde::de::value::{Error as ValueError, F64Deserializer};
    use serde_json::json;

    use super::*;

    const ID: &str = "0193f1c0-0000-7000-8000-000000000001";
    const AT: &str = "2026-12-24T10:00:00.000Z";

    /// Reads and writes the JSON unchanged: names, optional fields and defaults all agree.
    #[track_caller]
    fn round_trips<T: Serialize + DeserializeOwned>(json: Value) {
        let value: T = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(value).unwrap(), json);
    }

    fn full_offer() -> Value {
        json!({
            "id": ID, "supplier": "LCSC", "sku": "C17414", "url": "https://example.com/C17414",
            "currency": "USD", "pack_qty": 100, "moq": 100,
            "prices": [{"min_qty": 100, "pack_price": "0.21", "unit_price": "0.0021"}],
            "notes": "n", "checked_at": AT, "retired": false,
        })
    }

    fn full_attachment() -> Value {
        json!({
            "id": ID, "kind": "model3d", "filename": "R_0805.step", "media_type": "model/step",
            "size": 18234, "sha256": "ab".repeat(32), "notes": "Z up", "created_at": AT,
        })
    }

    fn full_dimensions() -> Value {
        json!({
            "length_mm": 2.0, "width_mm": 1.25, "height_mm": 0.5, "diameter_mm": 1.0,
            "pin_pitch_mm": 2.54, "pin_count": 2, "row_spacing_mm": 7.62, "weight_g": 0.1,
            "mounting_holes": [{"x_mm": 0.0, "y_mm": 1.0, "diameter_mm": 3.2}], "notes": "n",
        })
    }

    #[test]
    fn full_shapes_have_the_documented_fields() {
        round_trips::<Part>(json!({
            "id": ID, "name": "10k 0805", "category": "resistor", "description": "d",
            "manufacturer": "Yageo", "mpn": "RC0805FR-0710KL", "package": "0805",
            "stock_unit": "pcs", "location": "Drawer A3", "tags": ["smd"],
            "dimensions": full_dimensions(),
            "params": {"resistance": {"text": "10 kΩ", "num": 10000.0, "unit": "Ω"}},
            "extra": {"any": [1, null]}, "notes": "n", "on_hand": 250, "revision": 1,
            "archived": false, "created_at": AT, "updated_at": AT, "offers": [full_offer()],
            "attachments": [full_attachment()],
            "allocations": [{"project_id": ID, "slug": "lamp", "quantity": 4}],
        }));
        round_trips::<PartSummary>(json!({
            "id": ID, "name": "10k 0805", "category": "resistor", "manufacturer": "Yageo",
            "mpn": "RC0805FR-0710KL", "package": "0805", "stock_unit": "pcs", "on_hand": 250,
            "location": "Drawer A3", "archived": false, "tags": ["smd"],
            "params": {"resistance": "10 kΩ"}, "dimensions": full_dimensions(),
            "best_prices": [{"unit_price": "0.0021", "currency": "USD", "supplier": "LCSC"}],
            "attachments": [{"id": ID, "kind": "datasheet", "filename": "a.pdf"}],
        }));
        round_trips::<Movement>(json!({
            "seq": 1, "id": ID, "part_id": ID, "quantity": -4, "reason": "use",
            "project_id": ID, "offer_id": ID, "unit_cost": "0.0021", "currency": "USD",
            "balance_after": 246, "note": "n", "actor": "a", "created_at": AT,
        }));
        round_trips::<Project>(json!({
            "id": ID, "slug": "lamp", "name": "Lamp", "description": "d", "currency": "USD",
            "status": "active", "revision": 1, "created_at": AT, "updated_at": AT,
        }));
        round_trips::<BomLine>(json!({
            "part_id": ID, "quantity": 2, "refs": "R1, R2", "offer_id": ID, "notes": "n",
        }));
        round_trips::<Supplier>(json!({"id": ID, "name": "LCSC"}));
    }

    #[test]
    fn empty_fields_are_omitted() {
        round_trips::<Part>(json!({
            "id": ID, "name": "a", "category": "other", "stock_unit": "pcs", "on_hand": 0,
            "revision": 1, "archived": false, "created_at": AT, "updated_at": AT,
        }));
        round_trips::<PartSummary>(json!({
            "id": ID, "name": "a", "category": "other", "stock_unit": "pcs", "on_hand": 0,
            "archived": false,
        }));
        round_trips::<ParamValue>(json!({"text": "X7R"}));
        round_trips::<Offer>(json!({
            "id": ID, "supplier": "LCSC", "currency": "USD", "pack_qty": 1, "moq": 1,
            "retired": true,
        }));
        round_trips::<Attachment>(json!({
            "id": ID, "kind": "other", "filename": "a", "media_type": "application/octet-stream",
            "size": 0, "sha256": "ab".repeat(32), "created_at": AT,
        }));
        round_trips::<Movement>(json!({
            "seq": 1, "id": ID, "part_id": ID, "quantity": 1, "reason": "adjust",
            "balance_after": 1, "created_at": AT,
        }));
        round_trips::<Project>(json!({
            "id": ID, "slug": "a", "name": "a", "status": "archived", "revision": 1,
            "created_at": AT, "updated_at": AT,
        }));
        round_trips::<BomLine>(json!({"part_id": ID, "quantity": 1}));
        round_trips::<Dimensions>(json!({}));
        assert!(Dimensions::default().is_empty());
    }

    #[test]
    fn closed_sets_match_the_schema_checks() {
        // The quoted names of `CHECK (<column> IN (…))` in the documented schema.
        let checked = |column: &str| -> Vec<&str> {
            let schema = include_str!("../../../docs/ARCHITECTURE.md");
            let (_, rest) = schema.split_once(&format!("CHECK ({column} IN (")).unwrap();
            let (list, _) = rest.split_once(')').unwrap();
            list.split(", ")
                .map(|name| name.trim_matches('\''))
                .collect()
        };
        let kinds: Vec<_> = AttachmentKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(kinds, checked("kind"));
        let reasons: Vec<_> = MovementReason::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(reasons, checked("reason"));
        let statuses: Vec<_> = ProjectStatus::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(statuses, checked("status"));
    }

    #[test]
    fn dimensions_reject_bad_input() {
        for (field, json) in [
            ("lenght_mm", json!({"lenght_mm": 1})),
            ("length_mm", json!({"length_mm": -0.1})),
            ("weight_g", json!({"weight_g": "1"})),
            ("pin_count", json!({"pin_count": -1})),
            ("pin_count", json!({"pin_count": 1.5})),
            (
                "mounting_holes[0].x_mm",
                json!({"mounting_holes": [{"x_mm": -1, "y_mm": 0, "diameter_mm": 3}]}),
            ),
            (
                "mounting_holes[0].z_mm",
                json!({"mounting_holes": [{"x_mm": 1, "y_mm": 0, "diameter_mm": 3, "z_mm": 0}]}),
            ),
        ] {
            let error = serde_path_to_error::deserialize::<_, Dimensions>(json).unwrap_err();
            assert_eq!(error.path().to_string(), field);
        }
    }

    #[test]
    fn the_known_fields_are_those_of_the_schemas() {
        for (schema, known) in [
            (schemars::schema_for!(Dimensions), DIMENSIONS_FIELDS),
            (schemars::schema_for!(MountingHole), MOUNTING_HOLE_FIELDS),
        ] {
            let schema = json!(schema);
            let mut fields: Vec<_> = schema["properties"].as_object().unwrap().keys().collect();
            let mut known = known.to_vec();
            fields.sort();
            known.sort();
            assert_eq!(fields, known);
        }
    }

    #[test]
    fn a_summary_with_a_wrong_known_dimension_is_refused() {
        let read = |dimensions: Value| {
            serde_json::from_value::<PartSummary>(json!({
                "id": ID, "name": "a", "category": "other", "stock_unit": "pcs", "on_hand": 0,
                "archived": false, "dimensions": dimensions,
            }))
        };
        read(full_dimensions()).unwrap();
        for wrong in [
            json!(null),
            json!("2 mm"),
            json!({"length_mm": -0.1}),
            json!({"weight_g": "1"}),
            json!({"pin_count": 1.5}),
            json!({"notes": 1}),
            json!({"mounting_holes": {}}),
            json!({"mounting_holes": [1]}),
            json!({"mounting_holes": [{"x_mm": -1, "y_mm": 0, "diameter_mm": 3}]}),
            json!({"mounting_holes": [{"x_mm": 1, "y_mm": 0, "later": 3}]}),
        ] {
            assert!(read(wrong.clone()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn measures_are_finite() {
        for (value, valid) in [
            (0.0, true),
            (f64::MAX, true),
            (-1.0, false),
            (f64::NAN, false),
            (f64::INFINITY, false),
        ] {
            let deserializer: F64Deserializer<ValueError> = value.into_deserializer();
            let error = measure(deserializer).err().map(|error| error.to_string());
            let expected = (!valid).then_some("a measure must be a finite number, zero or more");
            assert_eq!(error.as_deref(), expected, "{value}");
        }
    }

    proptest! {
        #[test]
        fn numbers_survive_json_text(
            value in prop_oneof![
                0.0..1000.0,
                floats::POSITIVE | floats::NORMAL | floats::SUBNORMAL | floats::ZERO,
            ],
        ) {
            let dimensions = Dimensions {
                length_mm: Some(value),
                mounting_holes: vec![MountingHole { x_mm: value, y_mm: value, diameter_mm: value }],
                ..Dimensions::default()
            };
            let text = serde_json::to_string(&dimensions).unwrap();
            prop_assert_eq!(serde_json::from_str::<Dimensions>(&text).unwrap(), dimensions);

            let param = ParamValue { text: String::new(), num: Some(value), unit: None };
            let text = serde_json::to_string(&param).unwrap();
            prop_assert_eq!(serde_json::from_str::<ParamValue>(&text).unwrap(), param);
        }
    }

    #[test]
    fn schemas_tell_what_is_optional() {
        let generator = schemars::generate::SchemaSettings::draft2020_12()
            .for_serialize()
            .with(|settings| settings.inline_subschemas = true)
            .into_generator();
        let schema = json!(generator.into_root_schema_for::<ParamValue>());
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], json!(["text"]));
        let schema = json!(schemars::schema_for!(Dimensions));
        assert_eq!(schema["additionalProperties"], json!(false));
        assert_eq!(schema["properties"]["length_mm"]["minimum"], json!(0));
        let schema = json!(schemars::schema_for!(Project));
        assert_eq!(
            schema["properties"]["status"],
            json!({
                "description": "Whether it accepts changes.",
                "type": "string",
                "enum": ["active", "archived"],
            })
        );
    }
}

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

/// A component with everything known about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Part {
    pub id: PartId,
    pub name: String,
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mpn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    pub stock_unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Dimensions::is_empty")]
    pub dimensions: Dimensions,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, ParamValue>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub on_hand: i64,
    pub revision: i64,
    pub archived: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<Offer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allocations: Vec<Allocation>,
}

/// What a search result says about a part: enough to choose without a second call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PartSummary {
    pub id: PartId,
    pub name: String,
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mpn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    pub stock_unit: String,
    pub on_hand: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Canonical text by parameter key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Dimensions::is_empty")]
    pub dimensions: Dimensions,
    /// The lowest unit price in each currency.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub best_prices: Vec<BestPrice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentRef>,
}

/// The lowest unit price of a part in one currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BestPrice {
    pub unit_price: Money,
    pub currency: Currency,
    pub supplier: String,
}

/// An attachment as listed in a part summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentRef {
    pub id: AttachmentId,
    pub kind: AttachmentKind,
    pub filename: String,
}

/// The stock of a part that a project has drawn and not returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Allocation {
    pub project_id: ProjectId,
    pub slug: String,
    pub quantity: i64,
}

/// A shop or distributor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Supplier {
    pub id: SupplierId,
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
    /// The unit symbol of `num`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

/// The size of a part in millimetres and grams.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Dimensions {
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub length_mm: Option<f64>,
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub width_mm: Option<f64>,
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub height_mm: Option<f64>,
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub diameter_mm: Option<f64>,
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub pin_pitch_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_count: Option<u32>,
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub row_spacing_mm: Option<f64>,
    #[serde(
        default,
        deserialize_with = "optional_measure",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(range(min = 0))]
    pub weight_g: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounting_holes: Vec<MountingHole>,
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
    #[serde(deserialize_with = "measure")]
    #[schemars(range(min = 0))]
    pub x_mm: f64,
    #[serde(deserialize_with = "measure")]
    #[schemars(range(min = 0))]
    pub y_mm: f64,
    #[serde(deserialize_with = "measure")]
    #[schemars(range(min = 0))]
    pub diameter_mm: f64,
}

fn measure<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    let value = f64::deserialize(deserializer)?;
    if value.is_finite() && value >= 0.0 {
        return Ok(value);
    }
    Err(D::Error::custom("a measure must be zero or more"))
}

fn optional_measure<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    #[derive(Deserialize)]
    struct Measure(#[serde(deserialize_with = "measure")] f64);

    Ok(Option::<Measure>::deserialize(deserializer)?.map(|Measure(value)| value))
}

/// What a supplier asks for a part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Offer {
    pub id: OfferId,
    pub supplier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub currency: Currency,
    pub pack_qty: i64,
    pub moq: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prices: Vec<PriceBreak>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
    /// A retired offer is history: it is not used for costing.
    pub retired: bool,
}

/// The price of one pack from a quantity on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceBreak {
    pub min_qty: i64,
    pub pack_price: Money,
    /// Derived: the pack price divided by the pack quantity, rounded half-up.
    pub unit_price: Money,
}

text_enum! {
    /// What an attachment is.
    AttachmentKind {
        Model3d = "model3d",
        Source = "source",
        Datasheet = "datasheet",
        Image = "image",
        Footprint = "footprint",
        Symbol = "symbol",
        Other = "other",
    }
}

/// A file attached to a part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Attachment {
    pub id: AttachmentId,
    pub kind: AttachmentKind,
    pub filename: String,
    pub media_type: String,
    /// Bytes.
    pub size: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub created_at: Timestamp,
}

text_enum! {
    /// Why the stock changed.
    MovementReason {
        Purchase = "purchase",
        Return = "return",
        Import = "import",
        Use = "use",
        Broken = "broken",
        Lost = "lost",
        Adjust = "adjust",
    }
}

/// One entry of the stock ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Movement {
    /// The order of the ledger.
    pub seq: i64,
    pub id: MovementId,
    pub part_id: PartId,
    /// Positive when stock was added, negative when it was taken.
    pub quantity: i64,
    pub reason: MovementReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer_id: Option<OfferId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_cost: Option<Money>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Currency>,
    /// The stock on hand after this movement.
    pub balance_after: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub actor: String,
    pub created_at: Timestamp,
}

text_enum! {
    /// Whether a project accepts changes.
    ProjectStatus {
        Active = "active",
        Archived = "archived",
    }
}

/// Something that is built from parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    pub id: ProjectId,
    pub slug: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The currency the BOM is costed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Currency>,
    pub status: ProjectStatus,
    pub revision: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A part a project needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BomLine {
    pub part_id: PartId,
    /// The number needed for one build.
    pub quantity: i64,
    /// Reference designators such as `R1, R2`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub refs: String,
    /// The offer this line is pinned to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer_id: Option<OfferId>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

#[cfg(test)]
mod tests {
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
    fn measures_are_finite() {
        for (value, valid) in [
            (0.0, true),
            (f64::MAX, true),
            (-1.0, false),
            (f64::NAN, false),
            (f64::INFINITY, false),
        ] {
            let deserializer: F64Deserializer<ValueError> = value.into_deserializer();
            assert_eq!(measure(deserializer).is_ok(), valid, "{value}");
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
    }
}

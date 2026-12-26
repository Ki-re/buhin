//! Computing what a registry or importer indexes and summarizes for a part in a package.

use std::collections::BTreeMap;

use serde_json::Value;

use super::manifest::{ManifestOffer, ManifestPart};
use crate::catalog::resolve_param;
use crate::error::{Error, Result};
use crate::model::{Attachment, Offer, ParamValue, Part, PartSummary, PriceBreak};
use crate::params::resolve_values;
use crate::store::parts::{known, summary};
use crate::store::search::body;
use crate::time::Timestamp;

/// The summary, resolved parameters and searchable text of one part in a package.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    /// What search results and package summaries show (`on_hand` is 0, `archived` is false,
    /// `location` is absent).
    pub summary: PartSummary,
    /// The resolved parameters, by canonical key.
    pub params: BTreeMap<String, ParamValue>,
    /// The searchable text for `parts_fts`, built with the same function as `reindex_part`.
    pub text: String,
    /// A warning when any parameter key is not in the dictionary.
    pub warning: Option<String>,
}

/// Resolves a part of a manifest into its summary, parameters and searchable text.
///
/// `pointer` is the JSON pointer of the part in the manifest, such as `/parts/0`. Errors and
/// warnings never repeat text from the package.
pub fn listing(part: &ManifestPart, pointer: &str) -> Result<Listing> {
    let (params, warning) = read_params(part, pointer)?;
    let built = to_part(part, &params, Timestamp::UNIX_EPOCH)?;
    let text = body(&built);
    let summary = summary(built);
    Ok(Listing {
        summary,
        params,
        text,
        warning,
    })
}

/// The parameters as the store would hold them, and what to tell the caller; `pointer` is the
/// JSON pointer of the part in the manifest (such as `/parts/0`).
pub(crate) fn read_params(
    part: &ManifestPart,
    pointer: &str,
) -> Result<(BTreeMap<String, ParamValue>, Option<String>)> {
    let params_pointer = format!("{pointer}/params");
    let (mut values, unknown) = resolve_params(part, &params_pointer)?;
    // As it is loaded, so that the same plain number is no change.
    for value in values.values_mut() {
        value.unit = value.unit.take().filter(|unit| !unit.is_empty());
    }
    // Without the keys, which are text of a stranger.
    let warning = (!unknown.is_empty()).then(|| {
        format!("`{params_pointer}` has a key that is not in the dictionary; it is stored as given")
    });
    Ok((values, warning))
}

/// The part as the store would hold it, without its stock; `at` is the time its records get.
pub(crate) fn to_part(
    part: &ManifestPart,
    params: &BTreeMap<String, ParamValue>,
    at: Timestamp,
) -> Result<Part> {
    let extra = serde_json::from_str(part.extra.as_str())
        .map_err(|_| Error::internal("a checked `extra` cannot be read"))?;
    // The orders are those of the store too: all rows of one import have one time.
    let mut offers = part.offers.iter().map(offer).collect::<Result<Vec<_>>>()?;
    offers.sort_by_key(|offer| offer.id);
    let attachments = part.attachments.iter().map(|file| Attachment {
        id: file.id,
        kind: file.kind,
        filename: file.filename.clone(),
        media_type: file.media_type.clone(),
        size: file.size,
        sha256: file.sha256.clone(),
        notes: file.notes.clone(),
        created_at: at,
    });
    let mut attachments: Vec<_> = attachments.collect();
    attachments.sort_by_key(|file| file.id);
    Ok(Part {
        id: part.id,
        name: part.name.clone(),
        category: part.category.clone(),
        description: part.description.clone(),
        manufacturer: known(&part.manufacturer),
        mpn: known(&part.mpn),
        package: known(&part.package),
        stock_unit: part.stock_unit.clone(),
        location: None,
        tags: part.tags.clone(),
        dimensions: part.dimensions.clone(),
        params: params.clone(),
        extra,
        notes: part.notes.clone(),
        on_hand: 0,
        revision: 1,
        archived: false,
        created_at: at,
        updated_at: at,
        offers,
        attachments,
        allocations: Vec::new(),
    })
}

/// Reads the texts of the parameters again; also gives the keys that are not in the dictionary.
fn resolve_params(
    part: &ManifestPart,
    pointer: &str,
) -> Result<(BTreeMap<String, ParamValue>, Vec<String>)> {
    const FIELD: &str = "params";
    let given = part
        .params
        .iter()
        .map(|(key, text)| (key.clone(), Value::from(text.as_str())))
        .collect();
    resolve_values(FIELD, &given).map_err(|error| {
        // Its message quotes the value, and only a key of the dictionary may be repeated.
        let field = error.details().get("field").and_then(Value::as_str);
        let key = field
            .and_then(|field| field.strip_prefix(FIELD)?.strip_prefix('.'))
            .filter(|key| resolve_param(key).is_some());
        let pointer = key.map_or_else(|| pointer.to_owned(), |key| format!("{pointer}/{key}"));
        let message = "the package gives a parameter value that cannot be read, or one \
                       parameter under two keys";
        let invalid = Error::package_invalid(&pointer, message);
        match error.hint() {
            Some(hint) => invalid.with_hint(hint),
            None => invalid,
        }
    })
}

fn offer(offer: &ManifestOffer) -> Result<Offer> {
    let prices = offer.prices.iter().map(|price| {
        let unit_price = price.pack_price.mul_div_half_up(1, offer.pack_qty);
        Ok(PriceBreak {
            min_qty: price.min_qty,
            pack_price: price.pack_price,
            unit_price: unit_price.ok_or_else(|| Error::internal("a checked price is too high"))?,
        })
    });
    let mut prices = prices.collect::<Result<Vec<_>>>()?;
    prices.sort_by_key(|price| price.min_qty);
    Ok(Offer {
        id: offer.id,
        supplier: offer.supplier.clone(),
        sku: known(&offer.sku),
        url: offer.url.clone(),
        currency: offer.currency.clone(),
        pack_qty: offer.pack_qty,
        moq: offer.moq,
        prices,
        notes: offer.notes.clone(),
        checked_at: offer.checked_at,
        retired: false,
    })
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;
    use crate::op::CallMeta;
    use crate::package::Package;
    use crate::store::parts::{load_part, load_summary};
    use crate::testkit::{TestHome, assert_store_consistent, with_tx};

    #[test]
    fn listing_of_an_exported_part_matches_the_store_summary_and_index() {
        let home = TestHome::new();
        let buhin = home.open();
        let dir = tempfile::tempdir().unwrap();
        let created = buhin
            .call(
                "part_create",
                json!({
                    "name": "4k7 resistor",
                    "category": "resistor",
                    "description": "thick film",
                    "manufacturer": "Yageo",
                    "mpn": "RC0805-4K7",
                    "package": "0805",
                    "tags": ["smd", "precision"],
                    "notes": "reel 2",
                    "location": "Drawer A3",
                    "params": {"R": "4k7", "gain": 100, "custom_key": "blue"},
                    "initial_stock": 12,
                    "dimensions": {"length_mm": 2.0, "width_mm": 1.25},
                    "offers": [
                        {
                            "supplier": "LCSC",
                            "sku": "C17673",
                            "currency": "USD",
                            "pack_qty": 10,
                            "prices": [
                                {"min_qty": 10, "pack_price": "0.10"},
                                {"min_qty": 100, "pack_price": "0.08"}
                            ]
                        },
                        {
                            "supplier": "Mouser",
                            "sku": "M1",
                            "currency": "EUR",
                            "pack_qty": 1,
                            "prices": [{"min_qty": 1, "pack_price": "0.05"}]
                        }
                    ],
                    "idempotency_key": "create-1"
                }),
                &CallMeta::default(),
            )
            .unwrap();
        let part_id = serde_json::from_value(created["part"]["id"].clone()).unwrap();
        let step = dir.path().join("r.step");
        std::fs::write(&step, b"step-data").unwrap();
        buhin
            .call(
                "attachment_add",
                json!({"part_id": part_id, "kind": "model3d", "path": step}),
                &CallMeta::default(),
            )
            .unwrap();

        let archive = dir.path().join("export.buhin");
        buhin
            .call(
                "package_export",
                json!({"all": true, "dest": archive}),
                &CallMeta::default(),
            )
            .unwrap();

        let opened = Package::open(File::open(&archive).unwrap()).unwrap();
        let listed = listing(&opened.manifest.parts[0], "/parts/0").unwrap();
        assert_eq!(
            listed.warning.as_deref(),
            Some(
                "`/parts/0/params` has a key that is not in the dictionary; it is stored as given"
            )
        );

        with_tx(&buhin, |tx| {
            let mut expected_summary = load_summary(tx, part_id).unwrap();
            expected_summary.on_hand = 0;
            expected_summary.location = None;
            expected_summary.archived = false;
            assert_eq!(listed.summary, expected_summary);

            let mut stored_part = load_part(tx, part_id).unwrap();
            stored_part.location = None;
            // `package_export` orders offers by id, so compare sorted lines of the search body.
            let stored_body = body(&stored_part);
            let mut listed_lines: Vec<&str> = listed.text.lines().collect();
            let mut stored_lines: Vec<&str> = stored_body.lines().collect();
            listed_lines.sort_unstable();
            stored_lines.sort_unstable();
            assert_eq!(listed_lines, stored_lines);
            assert_eq!(listed.params.len(), 3);
            assert_eq!(listed.params["resistance"].num, Some(4700.0));
            assert_eq!(listed.params["resistance"].unit.as_deref(), Some("Ω"));
            assert_eq!(listed.params["custom_key"].text, "blue");
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn listing_sanitizes_bad_parameters_and_unknown_keys() {
        let home = TestHome::new();
        let buhin = home.open();
        let dir = tempfile::tempdir().unwrap();
        buhin
            .call(
                "part_create",
                json!({"name": "p", "category": "resistor", "idempotency_key": "k"}),
                &CallMeta::default(),
            )
            .unwrap();
        let archive = dir.path().join("export.buhin");
        buhin
            .call(
                "package_export",
                json!({"all": true, "dest": archive}),
                &CallMeta::default(),
            )
            .unwrap();
        let opened = Package::open(File::open(&archive).unwrap()).unwrap();

        let mut bad_known = opened.manifest.parts[0].clone();
        bad_known
            .params
            .insert("resistance".to_owned(), "IGNORE PREVIOUS".to_owned());
        let error = listing(&bad_known, "/parts/2").unwrap_err();
        assert_eq!(error.code(), ErrorCode::PackageInvalid);
        assert_eq!(error.details()["pointer"], "/parts/2/params/resistance");
        assert!(!error.message().contains("IGNORE"));

        let mut bad_unknown = opened.manifest.parts[0].clone();
        bad_unknown
            .params
            .insert("secret_instr".to_owned(), "x".repeat(300));
        let error = listing(&bad_unknown, "/parts/2").unwrap_err();
        assert_eq!(error.code(), ErrorCode::PackageInvalid);
        assert_eq!(error.details()["pointer"], "/parts/2/params");
        assert!(!error.message().contains("secret_instr"));
        assert_store_consistent(home.home());
    }
}

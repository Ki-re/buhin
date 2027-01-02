//! Reading and writing parts.

use std::collections::{BTreeMap, HashSet};

use dodai::Json;
use rusqlite::{OptionalExtension, Row, ToSql, params};
use serde_json::{Map, Value};

use super::corrupt;
use super::ledger::allocations;
use crate::Tx;
use crate::catalog::find_category;
use crate::error::{Error, Result};
use crate::id::{OfferId, PartId};
use crate::model::{
    Attachment, AttachmentRef, BestPrice, Dimensions, Offer, ParamValue, Part, PartSummary,
    PriceBreak,
};
use crate::money::{Currency, Money};
use crate::normalize::{mfr_key, mpn_key, name_key, package_key};

/// The descriptive fields of a part to be written, already validated.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NewPart {
    pub(crate) name: String,
    pub(crate) category: String,
    pub(crate) description: String,
    pub(crate) manufacturer: Option<String>,
    pub(crate) mpn: Option<String>,
    pub(crate) package: Option<String>,
    pub(crate) stock_unit: String,
    pub(crate) location: Option<String>,
    pub(crate) tags: Vec<String>,
    pub(crate) dimensions: Dimensions,
    pub(crate) extra: Map<String, Value>,
    pub(crate) notes: String,
}

impl NewPart {
    /// The keys the part is stored under and compared by, without identity parameter and offers.
    pub(crate) fn keys(&self) -> DuplicateKeys {
        DuplicateKeys {
            name_key: name_key(&self.name),
            mfr_key: self
                .manufacturer
                .as_deref()
                .map(mfr_key)
                .unwrap_or_default(),
            mpn_key: self.mpn.as_deref().and_then(mpn_key),
            category: self.category.clone(),
            package_key: self.package.as_deref().map(package_key).unwrap_or_default(),
            identity: None,
            offers: Vec::new(),
        }
    }
}

/// An optional text as it is stored: a blank one is unknown.
pub(crate) fn known(text: &Option<String>) -> Option<String> {
    text.clone().filter(|text| !text.trim().is_empty())
}

/// The value of the identity parameter of the category (SPEC R8.5).
pub(crate) fn identity_value(category: &str, params: &BTreeMap<String, ParamValue>) -> Option<f64> {
    params.get(find_category(category)?.identity_param?)?.num
}

/// Inserts a part without stock. The caller has checked its keys and reindexes it afterwards.
pub(crate) fn insert_part(tx: &Tx<'_>, id: PartId, part: &NewPart) -> Result<()> {
    let keys = part.keys();
    tx.conn()
        .prepare_cached(
            "INSERT INTO parts (id, name, name_key, category, description, manufacturer, mpn,
               mfr_key, mpn_key, package, package_key, location, stock_unit, tags, dimensions,
               extra, notes, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
               ?17, ?18, ?18)",
        )?
        .execute(params![
            id,
            part.name,
            keys.name_key,
            part.category,
            part.description,
            known(&part.manufacturer),
            known(&part.mpn),
            keys.mfr_key,
            keys.mpn_key,
            known(&part.package),
            keys.package_key,
            known(&part.location),
            part.stock_unit,
            Json(&part.tags),
            Json(&part.dimensions),
            Json(&part.extra),
            part.notes,
            tx.now(),
        ])?;
    Ok(())
}

/// Replaces the descriptive fields of a part and counts the revision up. The stock unit stays.
/// The caller has checked its keys and reindexes it afterwards.
pub(crate) fn update_part(tx: &Tx<'_>, id: PartId, part: &NewPart) -> Result<()> {
    let keys = part.keys();
    tx.conn()
        .prepare_cached(
            "UPDATE parts SET name = ?2, name_key = ?3, category = ?4, description = ?5,
               manufacturer = ?6, mpn = ?7, mfr_key = ?8, mpn_key = ?9, package = ?10,
               package_key = ?11, location = ?12, tags = ?13, dimensions = ?14, extra = ?15,
               notes = ?16, revision = revision + 1, updated_at = ?17
             WHERE id = ?1",
        )?
        .execute(params![
            id,
            part.name,
            keys.name_key,
            part.category,
            part.description,
            known(&part.manufacturer),
            known(&part.mpn),
            keys.mfr_key,
            keys.mpn_key,
            known(&part.package),
            keys.package_key,
            known(&part.location),
            Json(&part.tags),
            Json(&part.dimensions),
            Json(&part.extra),
            part.notes,
            tx.now(),
        ])?;
    Ok(())
}

/// Replaces the parameters of a part. The caller reindexes it afterwards.
pub(crate) fn write_params(
    tx: &Tx<'_>,
    id: PartId,
    params: &BTreeMap<String, ParamValue>,
) -> Result<()> {
    tx.conn()
        .prepare_cached("DELETE FROM part_params WHERE part_id = ?1")?
        .execute([id])?;
    let mut insert = tx.conn().prepare_cached(
        "INSERT INTO part_params (part_id, key, text, num, unit) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (key, ParamValue { text, num, unit }) in params {
        // A number without a unit has the empty one.
        let unit = num.map(|_| unit.as_deref().unwrap_or_default());
        insert.execute(params![id, key, text, num, unit])?;
    }
    Ok(())
}

/// A part with everything known about it.
pub(crate) fn load_part(tx: &Tx<'_>, id: PartId) -> Result<Part> {
    let mut part = tx
        .conn()
        .prepare_cached("SELECT * FROM parts WHERE id = ?1")?
        .query_row([id], from_row)
        .optional()?
        .ok_or_else(|| Error::not_found("part", id))?;
    part.params = load_params(tx, id)?;
    part.offers = load_offers(tx, id)?;
    part.attachments = load_attachments(tx, id)?;
    part.allocations = allocations(tx, id)?;
    Ok(part)
}

/// A part as search results and duplicate candidates show it.
pub(crate) fn load_summary(tx: &Tx<'_>, id: PartId) -> Result<PartSummary> {
    Ok(summary(load_part(tx, id)?))
}

/// What a search result says about a part.
pub(crate) fn summary(part: Part) -> PartSummary {
    PartSummary {
        id: part.id,
        name: part.name,
        category: part.category,
        manufacturer: part.manufacturer,
        mpn: part.mpn,
        package: part.package,
        stock_unit: part.stock_unit,
        on_hand: part.on_hand,
        location: part.location,
        archived: part.archived,
        tags: part.tags,
        params: part
            .params
            .into_iter()
            .map(|(key, value)| (key, value.text))
            .collect(),
        dimensions: part.dimensions,
        best_prices: best_prices(&part.offers),
        attachments: part
            .attachments
            .into_iter()
            .map(|attachment| AttachmentRef {
                id: attachment.id,
                kind: attachment.kind,
                filename: attachment.filename,
            })
            .collect(),
    }
}

/// The lowest unit price at the smallest break per currency; the first offer wins a tie.
fn best_prices(offers: &[Offer]) -> Vec<BestPrice> {
    let mut best: BTreeMap<&Currency, BestPrice> = BTreeMap::new();
    for offer in offers.iter().filter(|offer| !offer.retired) {
        let Some(PriceBreak { unit_price, .. }) = offer.prices.first() else {
            continue;
        };
        let is_better = best
            .get(&offer.currency)
            .is_none_or(|best| *unit_price < best.unit_price);
        if is_better {
            best.insert(
                &offer.currency,
                BestPrice {
                    unit_price: *unit_price,
                    currency: offer.currency.clone(),
                    supplier: offer.supplier.clone(),
                },
            );
        }
    }
    best.into_values().collect()
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Part> {
    let Json(tags) = row.get("tags")?;
    let Json(dimensions) = row.get("dimensions")?;
    let Json(extra) = row.get("extra")?;
    let archived_at: Option<String> = row.get("archived_at")?;
    Ok(Part {
        id: row.get("id")?,
        name: row.get("name")?,
        category: row.get("category")?,
        description: row.get("description")?,
        manufacturer: row.get("manufacturer")?,
        mpn: row.get("mpn")?,
        package: row.get("package")?,
        stock_unit: row.get("stock_unit")?,
        location: row.get("location")?,
        tags,
        dimensions,
        params: BTreeMap::new(),
        extra,
        notes: row.get("notes")?,
        on_hand: row.get("on_hand")?,
        revision: row.get("revision")?,
        archived: archived_at.is_some(),
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        offers: Vec::new(),
        attachments: Vec::new(),
        allocations: Vec::new(),
    })
}

fn load_params(tx: &Tx<'_>, part: PartId) -> Result<BTreeMap<String, ParamValue>> {
    let params = tx
        .conn()
        .prepare_cached(
            "SELECT key, text, num, nullif(unit, '') FROM part_params WHERE part_id = ?1",
        )?
        .query_map([part], |row| {
            let value = ParamValue {
                text: row.get(1)?,
                num: row.get(2)?,
                unit: row.get(3)?,
            };
            Ok((row.get(0)?, value))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(params)
}

/// All offers in the order that breaks price ties, with the retired ones last.
fn load_offers(tx: &Tx<'_>, part: PartId) -> Result<Vec<Offer>> {
    let mut offers: Vec<Offer> = tx
        .conn()
        .prepare_cached(
            "SELECT offers.*, suppliers.name AS supplier
             FROM offers JOIN suppliers ON suppliers.id = offers.supplier_id
             WHERE part_id = ?1
             ORDER BY offers.retired_at IS NOT NULL, offers.created_at, offers.id",
        )?
        .query_map([part], |row| {
            let retired_at: Option<String> = row.get("retired_at")?;
            Ok(Offer {
                id: row.get("id")?,
                supplier: row.get("supplier")?,
                sku: row.get("sku")?,
                url: row.get("url")?,
                currency: row.get("currency")?,
                pack_qty: row.get("pack_qty")?,
                moq: row.get("moq")?,
                prices: Vec::new(),
                notes: row.get("notes")?,
                checked_at: row.get("checked_at")?,
                retired: retired_at.is_some(),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    for offer in &mut offers {
        offer.prices = load_prices(tx, offer.id, offer.pack_qty)?;
    }
    Ok(offers)
}

fn load_prices(tx: &Tx<'_>, offer: OfferId, pack_qty: i64) -> Result<Vec<PriceBreak>> {
    let mut statement = tx.conn().prepare_cached(
        "SELECT min_qty, pack_price_micros FROM price_breaks WHERE offer_id = ?1 ORDER BY min_qty",
    )?;
    let rows = statement.query_map([offer], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.map(|row| {
        let (min_qty, micros) = row?;
        let pack_price = Money::from_micros(micros);
        let unit_price = pack_price.and_then(|price| price.mul_div_half_up(1, pack_qty));
        let (Some(pack_price), Some(unit_price)) = (pack_price, unit_price) else {
            return Err(corrupt(format!("offer {offer} has an impossible price")));
        };
        Ok(PriceBreak {
            min_qty,
            pack_price,
            unit_price,
        })
    })
    .collect()
}

fn load_attachments(tx: &Tx<'_>, part: PartId) -> Result<Vec<Attachment>> {
    let attachments = tx
        .conn()
        .prepare_cached("SELECT * FROM attachments WHERE part_id = ?1 ORDER BY created_at, id")?
        .query_map([part], |row| {
            let size: i64 = row.get("size")?;
            Ok(Attachment {
                id: row.get("id")?,
                kind: row.get("kind")?,
                filename: row.get("filename")?,
                media_type: row.get("media_type")?,
                // The schema keeps the size positive.
                size: size.unsigned_abs(),
                sha256: row.get("sha256")?,
                notes: row.get("notes")?,
                created_at: row.get("created_at")?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(attachments)
}

/// What a part is compared by, computed with `normalize`. An empty key matches nothing.
#[derive(Debug, Clone, Default)]
pub(crate) struct DuplicateKeys {
    pub(crate) name_key: String,
    pub(crate) mfr_key: String,
    pub(crate) mpn_key: Option<String>,
    pub(crate) category: String,
    pub(crate) package_key: String,
    /// The value of the category's identity parameter.
    pub(crate) identity: Option<f64>,
    pub(crate) offers: Vec<OfferKeys>,
}

/// The keys of one offer of the candidate.
#[derive(Debug, Clone, Default)]
pub(crate) struct OfferKeys {
    pub(crate) supplier_key: String,
    pub(crate) sku_key: Option<String>,
    pub(crate) url_key: Option<String>,
}

/// The key two parts share. `Hard` is unique (SPEC R7); the others are the soft keys of R8.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MatchedKey {
    /// Manufacturer and MPN.
    Hard,
    /// MPN.
    Mpn,
    /// Supplier and SKU of an offer.
    SupplierSku,
    /// Listing URL of an offer.
    Url,
    /// Name.
    Name,
    /// Category, identity parameter and package.
    Identity,
}

impl MatchedKey {
    /// What makes a stored part share the key: `?1` is the number of rows to read, and the
    /// values of the key follow. A subquery is read completely, so it has a limit too.
    fn condition(self) -> &'static str {
        match self {
            Self::Hard => "id = ?2",
            Self::Mpn => "mpn_key = ?2",
            Self::SupplierSku => {
                "id IN (SELECT part_id FROM offers JOIN suppliers ON suppliers.id = supplier_id
                        WHERE sku_key = ?2 AND name_key = ?3 LIMIT ?1)"
            }
            Self::Url => "id IN (SELECT part_id FROM offers WHERE url_key = ?2 LIMIT ?1)",
            Self::Name => "name_key = ?2",
            // The `+` keeps SQLite from reading the whole category through its index.
            Self::Identity => {
                "+category = ?2 AND id IN
                   (SELECT part_id FROM part_params WHERE key = ?3 AND num = ?4 LIMIT ?1)"
            }
        }
    }

    fn sql(self) -> String {
        let condition = self.condition();
        // The rows of this key are filtered after they are read; its subquery bounds them.
        let limit = if self == Self::Identity {
            ""
        } else {
            " LIMIT ?1"
        };
        format!("SELECT seq, id, package_key FROM parts WHERE {condition}{limit}")
    }
}

/// The most stored parts with one identity value that a lookup with a limit compares.
const MAX_SAME_VALUE: usize = 1_000;

/// The last condition lets SQLite use the unique index, which has only the parts that meet it.
const HARD_KEY: &str = "SELECT id FROM parts WHERE mpn_key = ?1 AND mfr_key = ?2 AND mfr_key <> ''";

/// The part with this manufacturer and MPN (SPEC R7).
pub(crate) fn find_hard_duplicate(tx: &Tx<'_>, keys: &DuplicateKeys) -> Result<Option<PartId>> {
    let found = tx
        .conn()
        .prepare_cached(HARD_KEY)?
        .query_row(params![keys.mpn_key, keys.mfr_key], |row| row.get(0))
        .optional()?;
    Ok(found)
}

/// The parts that share a key with the candidate, oldest first, once per shared key.
///
/// With a limit, at most that many different parts. The part with the hard key is always among
/// them; which others are, when more exist, is not promised. No query reads more rows than the
/// limit, except that of [`MatchedKey::Identity`]: it reads up to [`MAX_SAME_VALUE`] parts with
/// the value, and those in another package or category count. When more have the value, a match on
/// that key alone can be missed. The limit on supplier and SKU or on URL counts offers, so a part
/// with many offers of one URL can hide the others, but is then found itself.
pub(crate) fn find_duplicates(
    tx: &Tx<'_>,
    keys: &DuplicateKeys,
    limit: Option<usize>,
) -> Result<Vec<(PartId, MatchedKey)>> {
    let mut found = BTreeMap::new();
    let mut parts = HashSet::new();
    let mut find = |key: MatchedKey, values: &[&dyn ToSql]| -> Result<()> {
        if limit.is_some_and(|limit| parts.len() >= limit) {
            return Ok(());
        }
        let rows = limit.map(|limit| match key {
            MatchedKey::Identity => MAX_SAME_VALUE,
            _ => limit,
        });
        // SQLite reads a negative limit as none.
        let rows_to_read = rows.map_or(-1, |rows| i64::try_from(rows).unwrap_or(i64::MAX));
        let mut statement = tx.conn().prepare_cached(&key.sql())?;
        let values: Vec<&dyn ToSql> = [&rows_to_read as &dyn ToSql]
            .into_iter()
            .chain(values.iter().copied())
            .collect();
        let mut rows = statement.query(&*values)?;
        while let Some(row) = rows.next()? {
            let package: String = row.get(2)?;
            let packages_differ =
                !package.is_empty() && !keys.package_key.is_empty() && package != keys.package_key;
            if key == MatchedKey::Identity && packages_differ {
                continue;
            }
            let (seq, id): (i64, PartId) = (row.get(0)?, row.get(1)?);
            found.insert((seq, key), id);
            parts.insert(id);
            if limit.is_some_and(|limit| parts.len() >= limit) {
                break;
            }
        }
        Ok(())
    };

    if let Some(id) = find_hard_duplicate(tx, keys)? {
        find(MatchedKey::Hard, &[&id])?;
    }
    if let Some(mpn_key) = &keys.mpn_key {
        find(MatchedKey::Mpn, &[mpn_key])?;
    }
    for offer in &keys.offers {
        if let Some(sku_key) = &offer.sku_key {
            find(MatchedKey::SupplierSku, &[sku_key, &offer.supplier_key])?;
        }
        if let Some(url_key) = &offer.url_key {
            find(MatchedKey::Url, &[url_key])?;
        }
    }
    find(MatchedKey::Name, &[&keys.name_key])?;
    let identity_param = find_category(&keys.category).and_then(|c| c.identity_param);
    if let (Some(param), Some(value)) = (identity_param, keys.identity) {
        find(MatchedKey::Identity, &[&keys.category, &param, &value])?;
    }
    Ok(found.into_iter().map(|((_, key), id)| (id, key)).collect())
}

#[cfg(test)]
mod tests {
    use rusqlite::params;
    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;
    use crate::id::ProjectId;
    use crate::model::MovementReason;
    use crate::store::ledger::post;
    use crate::store::search::reindex_part;
    use crate::testkit::{
        TestHome, add, add_offer, add_param, add_part, add_project, assert_store_consistent,
        movement, new_part, with_tx,
    };

    /// Runs the test in one write transaction on a new store that stays consistent.
    fn in_store(test: impl FnOnce(&Tx<'_>)) {
        let home = TestHome::new();
        with_tx(&home.open(), test);
        assert_store_consistent(home.home());
    }

    fn set_offer(tx: &Tx<'_>, id: OfferId, assignments: &str) {
        let sql = format!("UPDATE offers SET {assignments} WHERE id = ?1");
        assert_eq!(tx.conn().execute(&sql, [id]).unwrap(), 1);
        // The index lists the offers by creation time, then id, with the retired ones last.
        let part = tx
            .conn()
            .query_row("SELECT part_id FROM offers WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap();
        reindex_part(tx, part).unwrap();
    }

    fn add_price(tx: &Tx<'_>, offer: OfferId, min_qty: i64, pack_price: &str) {
        let micros = pack_price.parse::<Money>().unwrap().micros();
        tx.conn()
            .execute(
                "INSERT INTO price_breaks VALUES (?1, ?2, ?3)",
                params![offer, min_qty, micros],
            )
            .unwrap();
    }

    #[test]
    fn loads_everything_about_a_part() {
        in_store(|tx| {
            let id = add_part(tx, "10k");
            add_param(tx, id, "resistance", "10 kΩ", Some(1e4));
            add_param(tx, id, "color", "blue", None);
            tx.conn()
                .execute(
                    "INSERT INTO part_params (part_id, key, text, num, unit)
                     VALUES (?1, 'channels', '5', 5.0, '')",
                    [id],
                )
                .unwrap();

            let active = add_offer(tx, id, "LCSC", "C1");
            set_offer(
                tx,
                active,
                "created_at = '2026-01-02T00:00:00.000Z', pack_qty = 3",
            );
            add_price(tx, active, 100, "0.5");
            add_price(tx, active, 3, "1");
            let retired = add_offer(tx, id, "Mouser", "M1");
            set_offer(
                tx,
                retired,
                "created_at = '2026-01-01T00:00:00.000Z', retired_at = '2026-01-03T00:00:00.000Z',
                 url = 'https://example.com/M1', moq = 5, notes = 'n',
                 checked_at = '2026-01-02T00:00:00.000Z'",
            );

            let content = tx.env().blobs().put(b"step".as_slice(), "path").unwrap();
            tx.conn()
                .execute(
                    "INSERT INTO attachments (id, part_id, kind, filename, media_type, size, sha256, created_at)
                     VALUES (?1, ?2, 'model3d', 'a.step', 'model/step', 4, ?3, ?4)",
                    params![tx.new_id::<crate::id::AttachmentId>(), id, content.0, tx.now()],
                )
                .unwrap();

            let project: ProjectId = add_project(tx, "lamp");
            for (quantity, reason, project_id) in [
                (9, MovementReason::Adjust, None),
                (-4, MovementReason::Use, Some(project)),
                (1, MovementReason::Return, Some(project)),
            ] {
                post(tx, movement(id, quantity, reason, project_id)).unwrap();
            }

            let part = load_part(tx, id).unwrap();
            assert_eq!(part.on_hand, 6);
            assert_eq!(
                json!(part.params),
                json!({
                    "channels": {"text": "5", "num": 5.0},
                    "color": {"text": "blue"},
                    "resistance": {"text": "10 kΩ", "num": 10000.0, "unit": "Ω"},
                })
            );
            assert_eq!(
                json!(part.offers),
                json!([
                    {
                        "id": active, "supplier": "LCSC", "sku": "C1", "currency": "USD",
                        "pack_qty": 3, "moq": 1, "retired": false,
                        "prices": [
                            {"min_qty": 3, "pack_price": "1", "unit_price": "0.333333"},
                            {"min_qty": 100, "pack_price": "0.5", "unit_price": "0.166667"},
                        ],
                    },
                    {
                        "id": retired, "supplier": "Mouser", "sku": "M1", "currency": "USD",
                        "url": "https://example.com/M1", "pack_qty": 1, "moq": 5, "notes": "n",
                        "checked_at": "2026-01-02T00:00:00.000Z", "retired": true,
                    },
                ])
            );
            assert_eq!(part.attachments.len(), 1);
            assert_eq!(part.attachments[0].size, 4);
            assert_eq!(part.attachments[0].sha256, content.0);
            assert_eq!(
                json!(part.allocations),
                json!([{"project_id": project, "slug": "lamp", "quantity": 3}])
            );

            let summary = load_summary(tx, id).unwrap();
            assert_eq!(
                json!(summary),
                json!({
                    "id": id, "name": "10k", "category": "other", "stock_unit": "pcs",
                    "on_hand": 6, "archived": false,
                    "params": {"channels": "5", "color": "blue", "resistance": "10 kΩ"},
                    "best_prices": [
                        {"unit_price": "0.333333", "currency": "USD", "supplier": "LCSC"},
                    ],
                    "attachments": [
                        {"id": part.attachments[0].id, "kind": "model3d", "filename": "a.step"},
                    ],
                })
            );
        });
    }

    #[test]
    fn an_unknown_part_is_not_found() {
        in_store(|tx| {
            for error in [
                load_part(tx, tx.new_id()).unwrap_err(),
                load_summary(tx, tx.new_id()).unwrap_err(),
            ] {
                assert_eq!(error.code(), ErrorCode::NOT_FOUND);
                assert_eq!(error.details()["kind"], "part");
            }
        });
    }

    #[test]
    fn unreadable_values_mean_a_damaged_store() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let id = add_part(tx, "a");
            for (broken, fixed) in [
                ("tags = '{}'", "tags = '[]'"),
                ("created_at = 'now'", "created_at = updated_at"),
            ] {
                for (assignment, is_readable) in [(broken, false), (fixed, true)] {
                    let sql = format!("UPDATE parts SET {assignment}");
                    tx.conn().execute(&sql, []).unwrap();
                    match load_part(tx, id) {
                        Ok(_) => assert!(is_readable, "{assignment}"),
                        Err(error) => {
                            assert!(!is_readable, "{error}");
                            assert_eq!(error.details()["reason"], "corrupt");
                        }
                    }
                }
            }
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn the_best_price_is_the_lowest_at_the_smallest_break() {
        in_store(|tx| {
            let id = add_part(tx, "a");
            // Suppliers in the order of creation; the price is for a pack of `pack`.
            for (day, supplier, currency, pack, prices) in [
                (1, "dear", "USD", 1, &[(1, "0.9")][..]),
                // The lower price of a larger break does not count.
                (2, "bulk", "USD", 1, &[(1, "0.8"), (1000, "0.01")]),
                (3, "first", "USD", 10, &[(1, "5")]),
                (4, "second", "USD", 1, &[(1, "0.5")]),
                (5, "unpriced", "USD", 1, &[]),
                (6, "euro", "EUR", 1, &[(1, "7")]),
                (7, "retired", "USD", 1, &[(1, "0.1")]),
            ] {
                let offer = add_offer(tx, id, supplier, "1");
                set_offer(
                    tx,
                    offer,
                    &format!(
                        "created_at = '2026-01-0{day}T00:00:00.000Z', currency = '{currency}',
                         pack_qty = {pack}"
                    ),
                );
                if supplier == "retired" {
                    set_offer(tx, offer, "retired_at = created_at");
                }
                for (min_qty, price) in prices {
                    add_price(tx, offer, *min_qty, price);
                }
            }
            let best = |tx| json!(load_summary(tx, id).unwrap().best_prices);
            assert_eq!(
                best(tx),
                json!([
                    {"unit_price": "7", "currency": "EUR", "supplier": "euro"},
                    {"unit_price": "0.5", "currency": "USD", "supplier": "first"},
                ])
            );

            // With one creation time the smaller id wins.
            tx.conn()
                .execute(
                    "UPDATE offers SET created_at = '2026-01-01T00:00:00.000Z'",
                    [],
                )
                .unwrap();
            let tied: String = tx
                .conn()
                .query_row(
                    "SELECT s.name FROM offers o JOIN suppliers s ON s.id = o.supplier_id
                     WHERE s.name IN ('first', 'second') ORDER BY o.id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(best(tx)[1]["supplier"], json!(tied));
            reindex_part(tx, id).unwrap();
        });
    }

    #[test]
    fn each_key_finds_its_duplicate_and_no_near_miss() {
        in_store(|tx| {
            let part = NewPart {
                manufacturer: Some("Yageo".to_owned()),
                mpn: Some("RC0805".to_owned()),
                package: Some("SOT-23".to_owned()),
                category: "resistor".to_owned(),
                ..new_part("10k resistor")
            };
            let id = add(tx, &part);
            add_param(tx, id, "resistance", "10 kΩ", Some(1e4));
            let offer = add_offer(tx, id, "LCSC", "C1");
            set_offer(tx, offer, "url_key = 'example.com/1'");
            // An archived part is still the same component.
            tx.conn()
                .execute("UPDATE parts SET archived_at = created_at", [])
                .unwrap();

            let none = DuplicateKeys::default;
            let mpn = |mfr: &str, mpn: &str| DuplicateKeys {
                mfr_key: mfr.to_owned(),
                mpn_key: Some(mpn.to_owned()),
                ..none()
            };
            let offer = |supplier: &str, sku: Option<&str>, url: Option<&str>| DuplicateKeys {
                offers: vec![OfferKeys {
                    supplier_key: supplier.to_owned(),
                    sku_key: sku.map(str::to_owned),
                    url_key: url.map(str::to_owned),
                }],
                ..none()
            };
            let name = |name: &str| DuplicateKeys {
                name_key: name.to_owned(),
                ..none()
            };
            let identity = |category: &str, value: f64, package: &str| DuplicateKeys {
                category: category.to_owned(),
                identity: Some(value),
                package_key: package.to_owned(),
                ..none()
            };
            use MatchedKey::{Hard, Identity, Mpn, Name, SupplierSku, Url};
            for (keys, expected) in [
                (none(), &[][..]),
                (mpn("yageo", "RC0805"), &[Hard, Mpn]),
                (mpn("vishay", "RC0805"), &[Mpn]),
                (mpn("", "RC0805"), &[Mpn]),
                (mpn("yageo", "RC0806"), &[]),
                (offer("lcsc", Some("C1"), None), &[SupplierSku]),
                (offer("mouser", Some("C1"), None), &[]),
                (offer("lcsc", Some("C2"), None), &[]),
                (offer("mouser", None, Some("example.com/1")), &[Url]),
                (offer("lcsc", None, Some("example.com/2")), &[]),
                (name("10k resistor"), &[Name]),
                (name("10k resistors"), &[]),
                (identity("resistor", 1e4, "SOT23"), &[Identity]),
                (identity("resistor", 1e4, ""), &[Identity]),
                (identity("resistor", 1e4, "0805"), &[]),
                (identity("resistor", 1e5, "SOT23"), &[]),
                (identity("capacitor", 1e4, "SOT23"), &[]),
                (identity("other", 1e4, "SOT23"), &[]),
            ] {
                let found = find_duplicates(tx, &keys, None).unwrap();
                let expected: Vec<_> = expected.iter().map(|key| (id, *key)).collect();
                assert_eq!(found, expected, "{keys:?}");
                let hard = found
                    .iter()
                    .find(|(_, key)| *key == Hard)
                    .map(|(id, _)| *id);
                assert_eq!(find_hard_duplicate(tx, &keys).unwrap(), hard, "{keys:?}");
            }

            // A part without a package matches whatever the candidate has.
            tx.conn()
                .execute("UPDATE parts SET package = NULL, package_key = ''", [])
                .unwrap();
            let found = find_duplicates(tx, &identity("resistor", 1e4, "0805"), None).unwrap();
            assert_eq!(found, [(id, Identity)]);
            reindex_part(tx, id).unwrap();
        });
    }

    #[test]
    fn the_package_key_is_stored_with_the_part() {
        in_store(|tx| {
            let with_package = |package: Option<&str>| NewPart {
                package: package.map(str::to_owned),
                ..new_part("a")
            };
            let stored = |id: PartId| -> String {
                tx.conn()
                    .query_row("SELECT package_key FROM parts WHERE id = ?1", [id], |row| {
                        row.get(0)
                    })
                    .unwrap()
            };
            assert_eq!(stored(add(tx, &with_package(None))), "");
            let id = add(tx, &with_package(Some("sot-23")));
            assert_eq!(stored(id), "SOT23");
            for (package, key) in [(Some("TO 220_3"), "TO2203"), (None, "")] {
                update_part(tx, id, &with_package(package)).unwrap();
                assert_eq!(stored(id), key);
            }
            reindex_part(tx, id).unwrap();
        });
    }

    #[test]
    fn a_match_by_value_compares_the_stored_package_key() {
        in_store(|tx| {
            let part = NewPart {
                package: Some("SOT-23".to_owned()),
                category: "resistor".to_owned(),
                ..new_part("10k")
            };
            let id = add(tx, &part);
            add_param(tx, id, "resistance", "10 kΩ", Some(1e4));
            // No operation makes the two disagree; here it shows which one is read.
            tx.conn()
                .execute("UPDATE parts SET package_key = '0805'", [])
                .unwrap();
            for (package, expected) in [("0805", &[(id, MatchedKey::Identity)][..]), ("SOT23", &[])]
            {
                let keys = DuplicateKeys {
                    category: "resistor".to_owned(),
                    identity: Some(1e4),
                    package_key: package.to_owned(),
                    ..DuplicateKeys::default()
                };
                for limit in [None, Some(3)] {
                    let found = find_duplicates(tx, &keys, limit).unwrap();
                    assert_eq!(found, expected, "{package}");
                }
            }
            reindex_part(tx, id).unwrap();
        });
    }

    #[test]
    fn duplicates_are_listed_oldest_first() {
        in_store(|tx| {
            let ids = [add_part(tx, "a"), add_part(tx, "A"), add_part(tx, " a ")];
            let keys = DuplicateKeys {
                name_key: "a".to_owned(),
                ..DuplicateKeys::default()
            };
            let found: Vec<PartId> = find_duplicates(tx, &keys, None)
                .unwrap()
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            assert_eq!(found, ids);
        });
    }

    #[test]
    fn a_limit_bounds_what_is_found_by_each_key() {
        const LIMIT: usize = 3;
        in_store(|tx| {
            let part = |number: usize, package: &str| NewPart {
                manufacturer: Some(format!("maker {number}")),
                mpn: Some("RC0805".to_owned()),
                package: Some(package.to_owned()),
                category: "resistor".to_owned(),
                ..new_part("10k resistor")
            };
            let add_alike = |number: usize, package: &str| {
                let id = add(tx, &part(number, package));
                add_param(tx, id, "resistance", "10 kΩ", Some(1e4));
                let offer = add_offer(tx, id, "LCSC", "C1");
                set_offer(tx, offer, "url_key = 'example.com/1'");
                id
            };
            let alike: Vec<_> = (0..2 * LIMIT).map(|n| add_alike(n, "0805")).collect();

            let all = DuplicateKeys {
                identity: Some(1e4),
                offers: vec![OfferKeys {
                    supplier_key: "lcsc".to_owned(),
                    sku_key: Some("C1".to_owned()),
                    url_key: Some("example.com/1".to_owned()),
                }],
                // The youngest, which no other query would find first.
                ..part(2 * LIMIT - 1, "0805").keys()
            };
            let none = DuplicateKeys::default;
            let mpn = DuplicateKeys {
                mpn_key: all.mpn_key.clone(),
                ..none()
            };
            let [sku, url] = [true, false].map(|is_sku| {
                let mut offers = all.offers.clone();
                if is_sku {
                    offers[0].url_key = None;
                } else {
                    offers[0].sku_key = None;
                }
                DuplicateKeys { offers, ..none() }
            });
            let name = DuplicateKeys {
                name_key: all.name_key.clone(),
                ..none()
            };
            let identity = |package: &str| DuplicateKeys {
                category: all.category.clone(),
                identity: all.identity,
                package_key: package_key(package),
                ..none()
            };
            let find = |keys: &DuplicateKeys, limit| -> Vec<PartId> {
                let found = find_duplicates(tx, keys, limit).unwrap();
                let mut ids: Vec<_> = found.into_iter().map(|(id, _)| id).collect();
                ids.dedup();
                ids
            };
            for keys in [&all, &mpn, &sku, &url, &name, &identity("0805")] {
                assert_eq!(find(keys, None), alike, "{keys:?}");
                let found = find(keys, Some(LIMIT));
                assert_eq!(found.len(), LIMIT, "{keys:?}");
                assert!(found.iter().all(|id| alike.contains(id)), "{keys:?}");
            }
            let hard = alike.last().copied();
            assert_eq!(find_hard_duplicate(tx, &all).unwrap(), hard);
            assert!(find(&all, Some(1)).iter().eq(&hard));
        });
    }

    #[test]
    fn parts_in_another_package_hide_a_match_by_value_only_beyond_a_bound() {
        in_store(|tx| {
            let add_value = |package: &str| {
                let part = NewPart {
                    package: Some(package.to_owned()),
                    category: "resistor".to_owned(),
                    ..new_part("10k")
                };
                let id = add(tx, &part);
                add_param(tx, id, "resistance", "10 kΩ", Some(1e4));
                id
            };
            let keys = DuplicateKeys {
                category: "resistor".to_owned(),
                identity: Some(1e4),
                package_key: package_key("SOT-23"),
                ..DuplicateKeys::default()
            };
            let find = |limit| find_duplicates(tx, &keys, limit).unwrap();
            let forget_value = |id: PartId| {
                tx.conn()
                    .execute("DELETE FROM part_params WHERE part_id = ?1", [id])
                    .unwrap();
                reindex_part(tx, id).unwrap();
            };
            let other = add_value("0805");
            for _ in 1..30 {
                add_value("0805");
            }
            // The index gives the parts by id, so the youngest comes last.
            let same = add_value("SOT-23");
            assert_eq!(find(Some(3)), [(same, MatchedKey::Identity)]);
            forget_value(same);

            // The number that SPEC R30 and FORMAT.md promise.
            for _ in 30..1_000 {
                add_value("0805");
            }
            let last = add_value("SOT-23");
            assert_eq!(find(Some(3)), []);
            assert_eq!(find(None), [(last, MatchedKey::Identity)]);
            forget_value(other);
            assert_eq!(find(Some(3)), [(last, MatchedKey::Identity)]);
        });
    }

    #[test]
    fn offers_of_one_part_can_hide_other_parts_with_the_url() {
        in_store(|tx| {
            let parts = [add_part(tx, "a"), add_part(tx, "b")];
            for (part, sku) in [(0, "1"), (0, "2"), (0, "3"), (1, "4")] {
                let offer = add_offer(tx, parts[part], "LCSC", sku);
                set_offer(tx, offer, "url_key = 'example.com/1'");
            }
            let keys = DuplicateKeys {
                offers: vec![OfferKeys {
                    url_key: Some("example.com/1".to_owned()),
                    ..OfferKeys::default()
                }],
                ..DuplicateKeys::default()
            };
            let both = parts.map(|part| (part, MatchedKey::Url));
            assert_eq!(find_duplicates(tx, &keys, None).unwrap(), both);
            assert_eq!(find_duplicates(tx, &keys, Some(3)).unwrap(), both[..1]);
        });
    }

    #[test]
    fn every_lookup_of_a_key_uses_its_index() {
        use MatchedKey::{Hard, Identity, Mpn, Name, SupplierSku, Url};
        let by_id = "parts USING INDEX sqlite_autoindex_parts_1 (id=?)";
        in_store(|tx| {
            for (sql, expected) in [
                (
                    HARD_KEY.to_owned(),
                    &["parts USING INDEX parts_mfr_mpn (mpn_key=? AND mfr_key=?)"][..],
                ),
                (Hard.sql(), &[by_id]),
                (Mpn.sql(), &["parts USING INDEX parts_mpn_key (mpn_key=?)"]),
                (
                    SupplierSku.sql(),
                    &[
                        by_id,
                        "suppliers USING INDEX sqlite_autoindex_suppliers_2 (name_key=?)",
                        "offers USING INDEX offers_sku (sku_key=? AND supplier_id=?)",
                    ],
                ),
                (
                    Url.sql(),
                    &[by_id, "offers USING INDEX offers_url_key (url_key=?)"],
                ),
                (
                    Name.sql(),
                    &["parts USING INDEX parts_name_key (name_key=?)"],
                ),
                (
                    Identity.sql(),
                    &[
                        by_id,
                        "part_params USING COVERING INDEX part_params_key_num (key=? AND num=?)",
                    ],
                ),
            ] {
                let mut plan = tx
                    .conn()
                    .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                    .unwrap();
                let values = vec![None::<i64>; plan.parameter_count()];
                let steps: Vec<String> = plan
                    .query_map(rusqlite::params_from_iter(values), |row| row.get("detail"))
                    .unwrap()
                    .collect::<rusqlite::Result<_>>()
                    .unwrap();
                let read: Vec<_> = steps
                    .iter()
                    .filter(|step| step.starts_with("SEARCH") || step.starts_with("SCAN"))
                    .map(|step| step.trim_start_matches("SEARCH "))
                    .collect();
                assert_eq!(read, expected, "{sql}");
            }
        });
    }
}

//! Writing offers: the only code that changes suppliers, offers and price breaks.
//!
//! The caller has validated the values and reindexes the part afterwards.

use dodai::text_enum;
use rusqlite::{OptionalExtension, params};

use super::parts::{OfferKeys, load_part};
use crate::Tx;
use crate::error::{ConflictReason, Error, Result};
use crate::id::{OfferId, PartId, SupplierId};
use crate::money::{Currency, Money};
use crate::normalize::{name_key, offer_key, sku_key, url_key};
use crate::time::Timestamp;
use crate::validate;

/// An offer to be stored, already validated.
#[derive(Debug, Clone)]
pub(crate) struct NewOffer {
    pub(crate) supplier: String,
    pub(crate) sku: Option<String>,
    pub(crate) url: Option<String>,
    pub(crate) currency: Currency,
    pub(crate) pack_qty: i64,
    pub(crate) moq: i64,
    /// One price per `min_qty`.
    pub(crate) prices: Vec<NewPrice>,
    pub(crate) notes: String,
    pub(crate) checked_at: Option<Timestamp>,
}

impl NewOffer {
    /// The keys it is stored under and compared by.
    pub(crate) fn keys(&self) -> OfferKeys {
        OfferKeys {
            supplier_key: name_key(&self.supplier),
            sku_key: self.sku.as_deref().and_then(sku_key),
            url_key: self.url.as_deref().map(url_key),
        }
    }
}

/// A price break to be stored.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NewPrice {
    pub(crate) min_qty: i64,
    pub(crate) pack_price: Money,
}

/// The offer that was written.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SetOffer {
    pub(crate) id: OfferId,
    /// Whether the part did not have it before.
    pub(crate) created: bool,
}

text_enum! {
    /// What became of an offer that was removed.
    RemoveOutcome {
        /// It is gone.
        Removed = "removed",
        /// It is kept as history, because a stock movement or a BOM line refers to it.
        Retired = "retired",
    }
}

/// Replaces an offer of the part with its price breaks, or creates it (SPEC R13).
///
/// The offer is the one with this id, which must exist and belong to the part, else the one with
/// the same identity, else a new one with an id of its own. A retired offer becomes active again.
pub(crate) fn set_offer(
    tx: &Tx<'_>,
    part: PartId,
    id: Option<OfferId>,
    offer: &NewOffer,
) -> Result<SetOffer> {
    set_offer_as(tx, part, id, tx.new_id(), offer)
}

/// Like `set_offer`, but an offer that is added gets the id `preferred` unless any offer of the
/// store has it. Only an import has an id to prefer.
pub(crate) fn set_offer_as(
    tx: &Tx<'_>,
    part: PartId,
    id: Option<OfferId>,
    preferred: OfferId,
    offer: &NewOffer,
) -> Result<SetOffer> {
    let keys = offer.keys();
    let supplier = supplier_id(tx, &offer.supplier, &keys.supplier_key)?;
    let sku = offer.sku.as_deref().filter(|sku| !sku.trim().is_empty());
    let url = offer.url.as_deref();
    let ident_key = offer_key(sku, url);
    let same: Option<OfferId> = tx
        .conn()
        .prepare_cached(
            "SELECT id FROM offers WHERE part_id = ?1 AND supplier_id = ?2 AND ident_key = ?3",
        )?
        .query_row(params![part, supplier, ident_key], |row| row.get(0))
        .optional()?;
    if let (Some(id), Some(same)) = (id, same)
        && id != same
    {
        return Err(identity_taken(tx, part, same)?);
    }

    let existing = id.or(same);
    let sql = if existing.is_some() {
        "UPDATE offers SET supplier_id = ?3, sku = ?4, sku_key = ?5, url = ?6, url_key = ?7,
           ident_key = ?8, currency = ?9, pack_qty = ?10, moq = ?11, notes = ?12,
           checked_at = ?13, retired_at = NULL, updated_at = ?14
         WHERE id = ?1 AND part_id = ?2"
    } else {
        check_offer_count(tx, part)?;
        "INSERT INTO offers (id, part_id, supplier_id, sku, sku_key, url, url_key, ident_key,
           currency, pack_qty, moq, notes, checked_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)"
    };
    let id = match existing {
        Some(id) => id,
        None if is_taken(tx, preferred)? => tx.new_id(),
        None => preferred,
    };
    let written = tx.conn().prepare_cached(sql)?.execute(params![
        id,
        part,
        supplier,
        sku,
        keys.sku_key,
        url,
        keys.url_key,
        ident_key,
        offer.currency,
        offer.pack_qty,
        offer.moq,
        offer.notes,
        offer.checked_at,
        tx.now(),
    ])?;
    if written == 0 {
        return Err(Error::not_found("offer", id));
    }
    write_prices(tx, id, &offer.prices)?;
    Ok(SetOffer {
        id,
        created: existing.is_none(),
    })
}

fn is_taken(tx: &Tx<'_>, id: OfferId) -> Result<bool> {
    let mut statement = tx
        .conn()
        .prepare_cached("SELECT 1 FROM offers WHERE id = ?1")?;
    Ok(statement.exists([id])?)
}

/// The part an offer is for.
pub(crate) fn offer_part(tx: &Tx<'_>, id: OfferId) -> Result<PartId> {
    tx.conn()
        .prepare_cached("SELECT part_id FROM offers WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?
        .ok_or_else(|| Error::not_found("offer", id))
}

/// Deletes an offer, or retires it when a stock movement or a BOM line refers to it.
/// A retired offer stays as it is.
pub(crate) fn remove_offer(tx: &Tx<'_>, id: OfferId) -> Result<RemoveOutcome> {
    let (is_retired, is_referenced): (bool, bool) = tx
        .conn()
        .prepare_cached(
            "SELECT retired_at IS NOT NULL,
               EXISTS (SELECT 1 FROM stock_movements WHERE offer_id = offers.id)
                 OR EXISTS (SELECT 1 FROM bom_lines WHERE offer_id = offers.id)
             FROM offers WHERE id = ?1",
        )?
        .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?
        .ok_or_else(|| Error::not_found("offer", id))?;
    if is_retired {
        return Ok(RemoveOutcome::Retired);
    }
    if is_referenced {
        tx.conn()
            .prepare_cached("UPDATE offers SET retired_at = ?2, updated_at = ?2 WHERE id = ?1")?
            .execute(params![id, tx.now()])?;
        return Ok(RemoveOutcome::Retired);
    }
    // The price breaks go with it.
    tx.conn()
        .prepare_cached("DELETE FROM offers WHERE id = ?1")?
        .execute([id])?;
    Ok(RemoveOutcome::Removed)
}

/// The supplier with this name, created when there is none. The first spelling stays.
fn supplier_id(tx: &Tx<'_>, name: &str, key: &str) -> Result<SupplierId> {
    let known = tx
        .conn()
        .prepare_cached("SELECT id FROM suppliers WHERE name_key = ?1")?
        .query_row([key], |row| row.get(0))
        .optional()?;
    if let Some(id) = known {
        return Ok(id);
    }
    let id = tx.new_id();
    tx.conn()
        .prepare_cached(
            "INSERT INTO suppliers (id, name, name_key, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)",
        )?
        .execute(params![id, name, key, tx.now()])?;
    Ok(id)
}

/// Whether the part can have one more offer. Retired ones count.
fn check_offer_count(tx: &Tx<'_>, part: PartId) -> Result<()> {
    let count: u16 = tx
        .conn()
        .prepare_cached("SELECT count(*) FROM offers WHERE part_id = ?1")?
        .query_row([part], |row| row.get(0))?;
    validate::offer_count("part_id", usize::from(count) + 1).map_err(|error| {
        error.with_hint(
            "Retired offers count too. Update an offer of the part by its offer_id, or remove \
             one with offer_remove.",
        )
    })
}

fn identity_taken(tx: &Tx<'_>, part: PartId, other: OfferId) -> Result<Error> {
    let offers = load_part(tx, part)?.offers;
    let existing = offers.into_iter().find(|offer| offer.id == other);
    Ok(Error::conflict(
        ConflictReason::UniqueKey.as_str(),
        format!("offer `{other}` of this part already is this listing"),
    )
    .with_hint("Set that offer by its id instead, or send another supplier, SKU or URL.")
    .with_detail("existing", existing))
}

fn write_prices(tx: &Tx<'_>, id: OfferId, prices: &[NewPrice]) -> Result<()> {
    tx.conn()
        .prepare_cached("DELETE FROM price_breaks WHERE offer_id = ?1")?
        .execute([id])?;
    let mut insert = tx.conn().prepare_cached(
        "INSERT INTO price_breaks (offer_id, min_qty, pack_price_micros) VALUES (?1, ?2, ?3)",
    )?;
    for price in prices {
        insert.execute(params![id, price.min_qty, price.pack_price.micros()])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::store::search::reindex_part;
    use crate::testkit::{TestHome, add_offer, add_part, assert_store_consistent, with_tx};

    fn new_offer() -> NewOffer {
        NewOffer {
            supplier: "Mouser".to_owned(),
            sku: None,
            url: None,
            currency: "USD".parse().unwrap(),
            pack_qty: 1,
            moq: 1,
            prices: Vec::new(),
            notes: String::new(),
            checked_at: None,
        }
    }

    #[test]
    fn a_preferred_id_is_kept_unless_an_offer_of_the_store_has_it() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let (part, other) = (add_part(tx, "a"), add_part(tx, "b"));
            let taken = add_offer(tx, other, "LCSC", "1");
            let before = load_part(tx, other).unwrap();

            let set = set_offer_as(tx, part, None, taken, &new_offer()).unwrap();
            assert!(set.created && set.id != taken);
            assert_eq!(load_part(tx, other).unwrap(), before);

            let free = tx.new_id();
            let second = NewOffer {
                supplier: "Farnell".to_owned(),
                ..new_offer()
            };
            let set = set_offer_as(tx, part, None, free, &second).unwrap();
            assert!(set.created && set.id == free);
            // An offer that is updated keeps its own id.
            let set = set_offer_as(tx, part, None, tx.new_id(), &second).unwrap();
            assert!(!set.created && set.id == free);
            assert_eq!(load_part(tx, part).unwrap().offers.len(), 2);
            reindex_part(tx, part).unwrap();
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn an_id_the_part_does_not_have_is_an_error() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let part = add_part(tx, "a");
            let of_another_part = add_offer(tx, add_part(tx, "b"), "LCSC", "1");
            let offer = NewOffer {
                supplier: "Mouser".to_owned(),
                sku: None,
                url: None,
                currency: "USD".parse().unwrap(),
                pack_qty: 1,
                moq: 1,
                prices: Vec::new(),
                notes: String::new(),
                checked_at: None,
            };
            for id in [tx.new_id(), of_another_part] {
                let error = set_offer(tx, part, Some(id), &offer).unwrap_err();
                assert_eq!(error.code(), ErrorCode::NOT_FOUND);
                assert_eq!(error.details()["kind"], "offer");
            }
            assert_eq!(load_part(tx, part).unwrap().offers, []);
        });
        assert_store_consistent(home.home());
    }
}

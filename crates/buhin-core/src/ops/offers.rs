//! Offers of parts and their suppliers.

use std::collections::BTreeSet;

use rusqlite::params;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::id::{OfferId, PartId, SupplierId};
use crate::model::Offer;
use crate::money::{Currency, Money};
use crate::normalize;
use crate::op::{Idempotency, Op, OpKind, Paths};
use crate::store::ledger::{check_offer, writable_stock};
use crate::store::offers::{NewOffer, NewPrice, offer_part, remove_offer, set_offer};
use crate::store::parts::load_part;
use crate::store::search::reindex_part;
use crate::time::Timestamp;
use crate::validate;
use crate::{Env, Tx};

pub use crate::store::offers::RemoveOutcome;

/// Creates or replaces an offer of a part.
pub struct OfferSet;

/// The offer as it is from now on.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OfferSetInput {
    /// The part.
    pub part_id: PartId,
    /// The offer of this part to replace. Needed only to change its supplier, SKU or URL.
    #[serde(default)]
    pub offer_id: Option<OfferId>,
    /// The name of the shop or distributor. Required without `offer_id`; with it, an absent
    /// supplier stays as it is.
    #[serde(default)]
    pub supplier: Option<String>,
    /// The supplier's order number.
    #[serde(default)]
    pub sku: Option<String>,
    /// The `http` or `https` address of the listing.
    #[serde(default)]
    pub url: Option<String>,
    /// The currency of the prices.
    pub currency: Currency,
    /// Stock units in one pack.
    #[serde(default = "one")]
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub pack_qty: i64,
    /// Minimum order quantity in stock units.
    #[serde(default = "one")]
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub moq: i64,
    /// The price breaks, at most 50. Empty when the price is not known.
    #[serde(default)]
    pub prices: Vec<PriceInput>,
    /// Remarks.
    #[serde(default)]
    pub notes: String,
    /// When the price was last checked.
    #[serde(default)]
    pub checked_at: Option<Timestamp>,
}

/// An offer of a part that is being created.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OfferInput {
    /// The name of the shop or distributor.
    pub supplier: String,
    /// The supplier's order number.
    #[serde(default)]
    pub sku: Option<String>,
    /// The `http` or `https` address of the listing.
    #[serde(default)]
    pub url: Option<String>,
    /// The currency of the prices.
    pub currency: Currency,
    /// Stock units in one pack.
    #[serde(default = "one")]
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub pack_qty: i64,
    /// Minimum order quantity in stock units.
    #[serde(default = "one")]
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub moq: i64,
    /// The price breaks, at most 50. Empty when the price is not known.
    #[serde(default)]
    pub prices: Vec<PriceInput>,
    /// Remarks.
    #[serde(default)]
    pub notes: String,
    /// When the price was last checked.
    #[serde(default)]
    pub checked_at: Option<Timestamp>,
}

/// A price from a quantity on: exactly one of `pack_price` and `unit_price`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PriceInput {
    /// The smallest order in stock units that gets this price.
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub min_qty: i64,
    /// The price of one pack of `pack_qty` stock units.
    #[serde(default)]
    pub pack_price: Option<Money>,
    /// The price of one stock unit.
    #[serde(default)]
    pub unit_price: Option<Money>,
}

fn one() -> i64 {
    1
}

/// The stored offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfferSetOutput {
    /// The part.
    pub part_id: PartId,
    /// The offer.
    pub offer: Offer,
    /// Whether the offer is new; `false` when it replaced one.
    pub created: bool,
}

impl Op<Env> for OfferSet {
    const NAME: &'static str = "offer_set";
    const DESCRIPTION: &'static str = "Save what a supplier asks for a part: listing, pack size \
        and prices. Sending the same listing again (the same supplier and SKU, or without a SKU \
        the same supplier and URL) updates it instead of adding a second one. Without a SKU and a \
        URL the supplier alone identifies the listing, so a second such listing of the same \
        supplier replaces the first. The offer is replaced as a whole: fields that are not sent return to their defaults and the price \
        breaks are replaced, so send everything known about it. A price is for one pack of \
        `pack_qty` stock units; send `unit_price` instead of `pack_price` when the listing \
        gives a price per piece. To change the supplier, SKU or URL of an offer, send its \
        `offer_id` from part_get. A retired offer becomes active again.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = OfferSetInput;
    type Output = OfferSetOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let part_id = input.part_id;
        writable_stock(tx, part_id)?;
        let part = load_part(tx, part_id)?;
        if let Some(offer_id) = input.offer_id {
            check_offer(tx, offer_id, part_id)?;
        }
        let supplier = match &input.supplier {
            Some(supplier) => supplier.clone(),
            None => current_supplier(part.offers, input.offer_id)?,
        };
        let offer = OfferInput {
            supplier,
            sku: input.sku.clone(),
            url: input.url.clone(),
            currency: input.currency.clone(),
            pack_qty: input.pack_qty,
            moq: input.moq,
            prices: input.prices.clone(),
            notes: input.notes.clone(),
            checked_at: input.checked_at,
        };
        let written = set_offer(tx, part_id, input.offer_id, &new_offer("", &offer)?)?;
        reindex_part(tx, part_id)?;
        let offer = find_offer(load_part(tx, part_id)?.offers, Some(written.id))
            .ok_or_else(|| Error::internal("the offer is not on its part"))?;
        Ok(OfferSetOutput {
            part_id,
            offer,
            created: written.created,
        })
    }
}

/// Checks an offer. `prefix` is the path of the object that holds its fields.
pub(crate) fn new_offer(prefix: &str, input: &OfferInput) -> Result<NewOffer> {
    let path = |field: &str| format!("{prefix}{field}");
    validate::name(&path("supplier"), &input.supplier)?;
    if let Some(sku) = &input.sku {
        validate::line(&path("sku"), sku)?;
    }
    if let Some(url) = &input.url {
        validate::url(&path("url"), url)?;
    }
    validate::quantity(&path("pack_qty"), input.pack_qty)?;
    validate::quantity(&path("moq"), input.moq)?;
    validate::long_text(&path("notes"), &input.notes)?;
    validate::price_break_count(&path("prices"), input.prices.len())?;
    Ok(NewOffer {
        supplier: input.supplier.clone(),
        sku: input.sku.clone(),
        url: input.url.clone(),
        currency: input.currency.clone(),
        pack_qty: input.pack_qty,
        moq: input.moq,
        prices: prices(&path("prices"), input)?,
        notes: input.notes.clone(),
        checked_at: input.checked_at,
    })
}

/// The price breaks with the price of a pack in each.
fn prices(list: &str, input: &OfferInput) -> Result<Vec<NewPrice>> {
    let mut seen = BTreeSet::new();
    let price_of = |(index, price): (usize, &PriceInput)| {
        let entry = format!("{list}[{index}]");
        let field = format!("{entry}.min_qty");
        validate::quantity(&field, price.min_qty)?;
        if !seen.insert(price.min_qty) {
            return Err(Error::invalid_input(
                &field,
                format!("there is already a price from {} on", price.min_qty),
            ));
        }
        let pack_price = match (price.pack_price, price.unit_price) {
            (Some(pack_price), None) => pack_price,
            (None, Some(unit_price)) => {
                let field = format!("{entry}.unit_price");
                unit_price
                    .checked_mul(input.pack_qty)
                    .filter(|pack_price| validate::amount(&field, *pack_price).is_ok())
                    .ok_or_else(|| {
                        let max = Money::MAX_INPUT;
                        let message = format!("`{field}` × `pack_qty` must be at most {max}");
                        Error::invalid_input(&field, message)
                    })?
            }
            _ => {
                let message =
                    format!("`{entry}` must have exactly one of `pack_price` and `unit_price`");
                return Err(Error::invalid_input(&entry, message)
                    .with_hint("Send `pack_price`, the price of one pack of `pack_qty` units."));
            }
        };
        Ok(NewPrice {
            min_qty: price.min_qty,
            pack_price,
        })
    };
    input.prices.iter().enumerate().map(price_of).collect()
}

/// The supplier of the offer that the input names by id.
fn current_supplier(offers: Vec<Offer>, id: Option<OfferId>) -> Result<String> {
    find_offer(offers, id)
        .map(|offer| offer.supplier)
        .ok_or_else(|| {
            Error::invalid_input("supplier", "a new offer needs a `supplier`")
                .with_hint("Send the name of the shop, or the offer_id of an existing offer.")
        })
}

fn find_offer(offers: Vec<Offer>, id: Option<OfferId>) -> Option<Offer> {
    offers.into_iter().find(|offer| Some(offer.id) == id)
}

/// Removes an offer.
pub struct OfferRemove;

/// Which offer.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OfferRemoveInput {
    /// The offer.
    pub offer_id: OfferId,
    /// The part the offer has to be of. An offer of another part is then `not_found`.
    // Left out when absent, so that calls recorded before the field existed still replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_id: Option<PartId>,
}

/// What became of the offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfferRemoveOutput {
    /// The offer.
    pub offer_id: OfferId,
    /// The part it is or was for.
    pub part_id: PartId,
    /// `removed`: it is gone. `retired`: it is kept as history.
    pub outcome: RemoveOutcome,
}

impl Op<Env> for OfferRemove {
    const NAME: &'static str = "offer_remove";
    const DESCRIPTION: &'static str = "Remove an offer that is no longer available or was saved \
        by mistake. If a stock movement or a BOM line refers to it, the offer is `retired` \
        instead of `removed`: it stays visible on the part and is not used for prices. \
        Send `part_id` too to be sure that only an offer of this part is removed. \
        offer_set makes a retired offer active again.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = OfferRemoveInput;
    type Output = OfferRemoveOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let offer_id = input.offer_id;
        let part_id = offer_part(tx, offer_id)?;
        if input.part_id.is_some_and(|expected| expected != part_id) {
            return Err(Error::not_found("offer", offer_id));
        }
        writable_stock(tx, part_id)?;
        let outcome = remove_offer(tx, offer_id)?;
        reindex_part(tx, part_id)?;
        Ok(OfferRemoveOutput {
            offer_id,
            part_id,
            outcome,
        })
    }
}

/// Lists suppliers.
pub struct SupplierList;

/// Which suppliers.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SupplierListInput {
    /// A part of the name, in any letter case.
    #[serde(default)]
    pub query: Option<String>,
    /// How many to return.
    #[serde(default = "default_limit")]
    #[schemars(range(min = 1, max = 500))]
    pub limit: u32,
    /// How many to skip.
    #[serde(default)]
    pub offset: u32,
}

fn default_limit() -> u32 {
    50
}

/// A page of suppliers, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SupplierListOutput {
    /// The suppliers.
    pub items: Vec<SupplierItem>,
    /// How many match, on all pages.
    pub total: i64,
}

/// A supplier in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SupplierItem {
    /// The supplier.
    pub id: SupplierId,
    /// What the supplier is called.
    pub name: String,
    /// The number of its offers that are not retired.
    pub offers: i64,
}

impl Op<Env> for SupplierList {
    const NAME: &'static str = "supplier_list";
    const DESCRIPTION: &'static str = "List the known suppliers by name, each with the number of \
        its active offers. Use it to find how a supplier is spelled. There is no operation to create \
        one: offer_set does it the first time a name is used.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = SupplierListInput;
    type Output = SupplierListOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let query = input.query.as_deref().unwrap_or_default();
        validate::line("query", query)?;
        validate::limit("limit", input.limit)?;
        let key = normalize::name_key(query);
        // An empty text is found at the start of every name.
        let total = tx
            .conn()
            .prepare_cached("SELECT count(*) FROM suppliers WHERE instr(name_key, ?1) > 0")?
            .query_row([&key], |row| row.get(0))?;
        let items = tx
            .conn()
            .prepare_cached(
                "SELECT s.id, s.name, count(o.id)
                 FROM suppliers s
                 LEFT JOIN offers o ON o.supplier_id = s.id AND o.retired_at IS NULL
                 WHERE instr(s.name_key, ?1) > 0
                 GROUP BY s.id ORDER BY s.name_key LIMIT ?2 OFFSET ?3",
            )?
            .query_map(params![key, input.limit, input.offset], |row| {
                Ok(SupplierItem {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    offers: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(SupplierListOutput { items, total })
    }
}

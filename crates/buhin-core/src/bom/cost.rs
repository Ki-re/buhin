//! The costing rule (SPEC section 7). "Step" in a comment is a step of that section.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ops::Not;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::id::{OfferId, PartId};
use crate::model::{BomLine, Offer};
use crate::money::{Currency, Money};
use crate::validate;

/// The BOM of a project as loaded, with everything its cost depends on.
#[derive(Debug, Clone, Copy, Default)]
pub struct BomRequest<'a> {
    /// How many times the project is built: 1 when absent.
    pub builds: Option<i64>,
    /// The currency the caller asked for.
    pub currency: Option<&'a Currency>,
    /// The currency of the project.
    pub project_currency: Option<&'a Currency>,
    /// The lines, in output order.
    pub lines: &'a [LineRequest<'a>],
}

/// A BOM line with what the store knows about its part.
#[derive(Debug, Clone, Copy)]
pub struct LineRequest<'a> {
    /// The line.
    pub line: &'a BomLine,
    /// What the part is called.
    pub name: &'a str,
    /// Who makes it.
    pub manufacturer: Option<&'a str>,
    /// Manufacturer part number.
    pub mpn: Option<&'a str>,
    /// Case or package such as `0805`.
    pub package: Option<&'a str>,
    /// The unit stock is counted in.
    pub stock_unit: &'a str,
    /// Stock on hand.
    pub on_hand: i64,
    /// What the project has used of the part minus what it returned.
    pub allocated: i64,
    /// All offers of the part by creation time, then id, with the retired ones last: the first
    /// one wins a tie.
    pub offers: &'a [Offer],
}

/// A BOM with availability, selected offers and costs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CostedBom {
    /// The currency offers were selected in; absent when nothing decides it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Currency>,
    /// The lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<CostedLine>,
    /// The sum of the line costs in each currency. One that is too large is left out with a warning.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub material_cost: BTreeMap<Currency, Money>,
    /// What buying the shortages costs in each currency. One that is too large is left out with a
    /// warning.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub buy_cost: BTreeMap<Currency, Money>,
    /// The number of lines without a price, which the totals leave out.
    pub unpriced_lines: usize,
    /// The number of lines with a shortage.
    pub short_lines: usize,
    /// The warnings of all lines, each with the name of the part, then those of the totals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// A BOM line with its availability and cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CostedLine {
    /// The part.
    pub part_id: PartId,
    /// What the part is called.
    pub name: String,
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
    /// The number needed for one build.
    pub quantity: i64,
    /// Reference designators such as `R1, R2`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub refs: String,
    /// Remarks.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// The number needed for all builds.
    pub required: i64,
    /// What the project already took from stock.
    pub allocated: i64,
    /// Stock on hand.
    pub on_hand: i64,
    /// What is missing.
    pub shortage: i64,
    /// The selected offer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer_id: Option<OfferId>,
    /// The offer the line is pinned to, also when it is retired and another one is selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_offer_id: Option<OfferId>,
    /// The supplier of the selected offer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier: Option<String>,
    /// The supplier's order number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    /// The listing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The currency of the selected offer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Currency>,
    /// Derived: the price of one stock unit when ordering what is required, rounded half-up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_price: Option<Money>,
    /// Derived: the cost of the required quantity, rounded half-up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_cost: Option<Money>,
    /// What to order to cover the shortage, in stock units: whole packs when there is a price.
    pub buy_qty: i64,
    /// The cost of that order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buy_cost: Option<Money>,
    /// Whether there is no price to cost the line with.
    #[serde(default, skip_serializing_if = "Not::not")]
    pub unpriced: bool,
    /// The other priced offers of the part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<Quote>,
    /// What the reader should know about this line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// What an offer costs for the quantities of a line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Quote {
    /// The offer.
    pub offer_id: OfferId,
    /// The name of the supplier.
    pub supplier: String,
    /// The supplier's order number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    /// The listing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The currency of the amounts.
    pub currency: Currency,
    /// Derived: the price of one stock unit when ordering what is required, rounded half-up.
    pub unit_price: Money,
    /// Derived: the cost of the required quantity, rounded half-up.
    pub line_cost: Money,
    /// What to order to cover the shortage, in stock units.
    pub buy_qty: i64,
    /// The cost of that order.
    pub buy_cost: Money,
}

/// Costs a BOM. An amount out of range is left out with a warning; `builds` for which a required
/// quantity does not fit is `invalid_input`.
pub fn cost(request: &BomRequest<'_>) -> Result<CostedBom> {
    let builds = request.builds.unwrap_or(1);
    validate::quantity("builds", builds)?;
    let currency = costing_currency(request);
    let mut bom = CostedBom {
        currency: currency.cloned(),
        lines: Vec::with_capacity(request.lines.len()),
        material_cost: BTreeMap::new(),
        buy_cost: BTreeMap::new(),
        unpriced_lines: 0,
        short_lines: 0,
        warnings: Vec::new(),
    };
    for input in request.lines {
        let line = cost_line(input, builds, currency)?;
        bom.unpriced_lines += usize::from(line.unpriced);
        bom.short_lines += usize::from(line.shortage > 0);
        let warnings = line.warnings.iter();
        bom.warnings
            .extend(warnings.map(|warning| format!("{}: {warning}", line.name)));
        bom.lines.push(line);
    }
    let warnings = &mut bom.warnings;
    bom.material_cost = total(&bom.lines, "material_cost", |line| line.line_cost, warnings);
    bom.buy_cost = total(&bom.lines, "buy_cost", |line| line.buy_cost, warnings);
    Ok(bom)
}

/// Step 1.
fn costing_currency<'a>(request: &BomRequest<'a>) -> Option<&'a Currency> {
    request.currency.or(request.project_currency).or_else(|| {
        let mut counts = BTreeMap::<&Currency, usize>::new();
        for offer in request.lines.iter().flat_map(|line| priced(line.offers)) {
            *counts.entry(&offer.currency).or_default() += 1;
        }
        // The first of the most frequent ones: the map is in alphabetical order.
        let most = counts.into_iter().min_by_key(|(_, count)| Reverse(*count));
        most.map(|(currency, _)| currency)
    })
}

/// Steps 2, 4 and 5.
fn cost_line(
    input: &LineRequest<'_>,
    builds: i64,
    currency: Option<&Currency>,
) -> Result<CostedLine> {
    let line = input.line;
    let required = line.quantity.checked_mul(builds).ok_or_else(|| {
        let message = format!(
            "the required quantity of `{}` (part {}) is too large",
            input.name, line.part_id
        );
        Error::invalid_input("builds", message).with_hint("Lower builds or the line quantity.")
    })?;
    let shortage = required
        .saturating_sub(input.allocated)
        .saturating_sub(input.on_hand)
        .max(0);

    let mut warnings = Vec::new();
    let pinned = line.offer_id.and_then(|id| {
        let offer = input.offers.iter().find(|o| o.id == id && !o.retired);
        if offer.is_none() {
            warnings.push(format!(
                "the pinned offer {id} is retired or missing and was ignored; pin another offer or clear offer_id"
            ));
        }
        offer
    });

    let mut quotes = Vec::new();
    for offer in priced(input.offers) {
        match quote(offer, required, shortage) {
            Some(quote) => quotes.push((offer, quote)),
            None => warnings.push(format!(
                "the cost with the offer of {} is too large and was left out; lower the quantity or builds, or correct the price",
                offer.supplier
            )),
        }
    }
    let selected = match pinned {
        // A pin is never replaced by another offer because of its price.
        Some(pin) => Some(pin).filter(|pin| {
            pin.prices.is_empty() || quotes.iter().any(|(offer, _)| offer.id == pin.id)
        }),
        None => cheapest(&quotes, currency, required),
    };

    let mut quoted = None;
    let mut alternatives = Vec::new();
    for (offer, quote) in quotes {
        if selected.is_some_and(|selected| selected.id == offer.id) {
            quoted = Some(quote);
        } else {
            alternatives.push(quote);
        }
    }

    let text = |text: Option<&str>| text.map(str::to_owned);
    Ok(CostedLine {
        part_id: line.part_id,
        name: input.name.to_owned(),
        manufacturer: text(input.manufacturer),
        mpn: text(input.mpn),
        package: text(input.package),
        stock_unit: input.stock_unit.to_owned(),
        quantity: line.quantity,
        refs: line.refs.clone(),
        notes: line.notes.clone(),
        required,
        allocated: input.allocated,
        on_hand: input.on_hand,
        shortage,
        offer_id: selected.map(|offer| offer.id),
        pinned_offer_id: line.offer_id,
        supplier: selected.map(|offer| offer.supplier.clone()),
        sku: selected.and_then(|offer| offer.sku.clone()),
        url: selected.and_then(|offer| offer.url.clone()),
        currency: selected.map(|offer| offer.currency.clone()),
        unit_price: quoted.as_ref().map(|quote| quote.unit_price),
        line_cost: quoted.as_ref().map(|quote| quote.line_cost),
        buy_qty: quoted.as_ref().map_or(shortage, |quote| quote.buy_qty),
        buy_cost: quoted.as_ref().map(|quote| quote.buy_cost),
        unpriced: quoted.is_none(),
        alternatives,
        warnings,
    })
}

fn priced(offers: &[Offer]) -> impl Iterator<Item = &Offer> {
    offers
        .iter()
        .filter(|offer| !offer.retired && !offer.prices.is_empty())
}

/// Step 4 without a pinned offer, among the offers that have a quote.
fn cheapest<'a>(
    quotes: &[(&'a Offer, Quote)],
    currency: Option<&Currency>,
    required: i64,
) -> Option<&'a Offer> {
    let offers = || quotes.iter().map(|(offer, _)| *offer);
    let currency = currency
        .filter(|currency| offers().any(|offer| offer.currency == **currency))
        .or_else(|| offers().map(|offer| &offer.currency).min())?;
    offers()
        .filter(|offer| offer.currency == *currency)
        .filter_map(|offer| Some((offer, Order::of(offer, required)?)))
        // The first of equal minimums, which is the earliest offer.
        .min_by_key(|(_, order)| (order.cost(), order.unit_price()))
        .map(|(offer, _)| offer)
}

/// The smallest order of whole packs that covers a quantity (step 3).
struct Order {
    packs: i64,
    pack_qty: i64,
    pack_price: Money,
}

impl Order {
    /// `None` when the offer has no price.
    fn of(offer: &Offer, quantity: i64) -> Option<Self> {
        let pack_qty = offer.pack_qty.max(1);
        let smallest_break = offer.prices.iter().map(|price| price.min_qty).min()?;
        let at_least = quantity.max(offer.moq).max(smallest_break).max(1);
        let packs = (at_least - 1) / pack_qty + 1;
        let order_qty = i128::from(packs) * i128::from(pack_qty);
        let price = offer
            .prices
            .iter()
            .filter(|price| i128::from(price.min_qty) <= order_qty)
            .max_by_key(|price| price.min_qty)?;
        Some(Self {
            packs,
            pack_qty,
            pack_price: price.pack_price,
        })
    }

    /// Exact, in millionths; wide, so that any two offers can be compared.
    fn cost(&self) -> i128 {
        i128::from(self.packs) * i128::from(self.pack_price.micros())
    }

    fn unit_price(&self) -> Option<Money> {
        self.pack_price.mul_div_half_up(1, self.pack_qty)
    }
}

/// Step 5 for a priced offer; `None` when a value is out of range.
fn quote(offer: &Offer, required: i64, shortage: i64) -> Option<Quote> {
    let order = Order::of(offer, required)?;
    let line_cost = order.pack_price.mul_div_half_up(required, order.pack_qty);
    let (buy_qty, buy_cost) = if shortage > 0 {
        let buy = Order::of(offer, shortage)?;
        (
            buy.packs.checked_mul(buy.pack_qty)?,
            buy.pack_price.checked_mul(buy.packs),
        )
    } else {
        (0, Some(Money::default()))
    };
    Some(Quote {
        offer_id: offer.id,
        supplier: offer.supplier.clone(),
        sku: offer.sku.clone(),
        url: offer.url.clone(),
        currency: offer.currency.clone(),
        unit_price: within_limit(order.unit_price())?,
        line_cost: within_limit(line_cost)?,
        buy_qty,
        buy_cost: within_limit(buy_cost)?,
    })
}

/// Step 6: the sum of one amount of all lines, per currency.
fn total(
    lines: &[CostedLine],
    field: &str,
    amount: impl Fn(&CostedLine) -> Option<Money>,
    warnings: &mut Vec<String>,
) -> BTreeMap<Currency, Money> {
    // `None` once a sum overflows, so that later lines cannot start it again.
    let mut sums = BTreeMap::<&Currency, Option<Money>>::new();
    for line in lines {
        if let (Some(currency), Some(amount)) = (&line.currency, amount(line)) {
            let sum = sums.entry(currency).or_insert(Some(Money::default()));
            *sum = sum.and_then(|sum| sum.checked_add(amount));
        }
    }
    let mut totals = BTreeMap::new();
    for (currency, sum) in sums {
        if let Some(sum) = within_limit(sum) {
            totals.insert(currency.clone(), sum);
        } else {
            warnings.push(format!(
                "the total `{field}` in {currency} is too large and was left out; lower the quantities or builds, or correct the prices"
            ));
        }
    }
    totals
}

/// An amount that can be read back as `Money`.
fn within_limit(amount: Option<Money>) -> Option<Money> {
    amount.filter(|amount| validate::amount("amount", *amount).is_ok())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;
    use crate::model::PriceBreak;

    fn id<T: std::str::FromStr<Err = Error>>(number: usize) -> T {
        format!("0193f1c0-0000-7000-8000-{number:012}")
            .parse()
            .unwrap()
    }

    fn currency(code: &str) -> Currency {
        code.parse().unwrap()
    }

    fn money(text: &str) -> Money {
        text.parse().unwrap()
    }

    /// An offer with `(min_qty, pack_price)` breaks.
    fn offer(number: usize, code: &str, pack_qty: i64, moq: i64, breaks: &[(i64, &str)]) -> Offer {
        Offer {
            id: id(number),
            supplier: format!("Shop {number}"),
            sku: Some(format!("S{number}")),
            url: None,
            currency: currency(code),
            pack_qty,
            moq,
            prices: breaks
                .iter()
                .map(|(min_qty, price)| PriceBreak {
                    min_qty: *min_qty,
                    pack_price: money(price),
                    // Never read: the unit price is derived from the pack price.
                    unit_price: Money::default(),
                })
                .collect(),
            notes: String::new(),
            checked_at: None,
            retired: false,
        }
    }

    fn retired(offer: Offer) -> Offer {
        Offer {
            retired: true,
            ..offer
        }
    }

    #[derive(Debug, Clone, Default)]
    struct Case {
        quantity: i64,
        on_hand: i64,
        allocated: i64,
        pin: Option<usize>,
        offers: Vec<Offer>,
    }

    fn try_cost(
        cases: &[Case],
        builds: Option<i64>,
        asked: Option<&str>,
        project: Option<&str>,
    ) -> Result<CostedBom> {
        let bom_lines: Vec<_> = cases
            .iter()
            .enumerate()
            .map(|(index, case)| BomLine {
                part_id: id(900 + index),
                quantity: case.quantity,
                refs: String::new(),
                offer_id: case.pin.map(id),
                notes: String::new(),
            })
            .collect();
        let lines: Vec<_> = cases
            .iter()
            .zip(&bom_lines)
            .map(|(case, line)| LineRequest {
                line,
                name: "10k",
                manufacturer: None,
                mpn: None,
                package: None,
                stock_unit: "pcs",
                on_hand: case.on_hand,
                allocated: case.allocated,
                offers: &case.offers,
            })
            .collect();
        cost(&BomRequest {
            builds,
            currency: asked.map(currency).as_ref(),
            project_currency: project.map(currency).as_ref(),
            lines: &lines,
        })
    }

    fn one(case: Case) -> CostedLine {
        try_cost(&[case], None, None, None).unwrap().lines.remove(0)
    }

    /// `(unit_price, line_cost, buy_qty, buy_cost)`
    fn amounts(line: &CostedLine) -> (String, String, i64, String) {
        let text = |amount: Option<Money>| amount.map_or("none".to_owned(), |a| a.to_string());
        (
            text(line.unit_price),
            text(line.line_cost),
            line.buy_qty,
            text(line.buy_cost),
        )
    }

    fn selected(line: &CostedLine, number: usize) -> bool {
        line.offer_id == Some(id(number))
    }

    fn totals(totals: &BTreeMap<Currency, Money>) -> serde_json::Value {
        json!(totals)
    }

    #[test]
    fn the_documented_example() {
        let line = one(Case {
            quantity: 1,
            offers: vec![offer(1, "USD", 10, 12, &[(10, "1.20")])],
            ..Case::default()
        });
        let expected = ("0.12".to_owned(), "0.12".to_owned(), 20, "2.4".to_owned());
        assert_eq!(amounts(&line), expected);
    }

    #[test]
    fn prices_follow_the_order_quantity() {
        let volume = [(1, "1"), (10, "0.8"), (100, "0.5")];
        let reversed = [(100, "0.5"), (10, "0.8"), (1, "1")];
        // pack, moq, breaks, quantity → unit price, line cost, buy quantity, buy cost
        for (pack_qty, moq, breaks, quantity, unit, line_cost, buy_qty, buy_cost) in [
            // A minimum order above the quantity.
            (1, 50, &[(1, "0.1")][..], 3, "0.1", "0.3", 50, "5"),
            // Rounded up to whole packs; the exact number of packs is not rounded.
            (100, 1, &[(1, "2")], 101, "0.02", "2.02", 200, "4"),
            (100, 1, &[(1, "2")], 200, "0.02", "4", 200, "4"),
            // Each break from its first unit on, in any input order.
            (1, 1, &volume, 9, "1", "9", 9, "9"),
            (1, 1, &volume, 10, "0.8", "8", 10, "8"),
            (1, 1, &reversed, 99, "0.8", "79.2", 99, "79.2"),
            (1, 1, &reversed, 100, "0.5", "50", 100, "50"),
            // The minimum order and the pack reach a cheaper break.
            (1, 10, &volume, 2, "0.8", "1.6", 10, "8"),
            (
                100,
                1,
                &[(1, "10"), (100, "7")],
                5,
                "0.07",
                "0.35",
                100,
                "7",
            ),
            // The smallest break is a minimum order too.
            (1, 1, &[(25, "0.2")], 5, "0.2", "1", 25, "5"),
            // One rounding from exact integers: three of a pack of three cost the pack.
            (3, 1, &[(1, "1")], 3, "0.333333", "1", 3, "1"),
            (3, 1, &[(1, "1")], 2, "0.333333", "0.666667", 3, "1"),
            (
                2,
                1,
                &[(1, "0.000001")],
                1,
                "0.000001",
                "0.000001",
                2,
                "0.000001",
            ),
            // A free sample.
            (1, 1, &[(1, "0")], 5, "0", "0", 5, "0"),
            // Zeros cannot be stored, and count as one.
            (0, 0, &[(0, "2")], 3, "2", "6", 3, "6"),
        ] {
            let line = one(Case {
                quantity,
                offers: vec![offer(1, "USD", pack_qty, moq, breaks)],
                ..Case::default()
            });
            let expected = (
                unit.to_owned(),
                line_cost.to_owned(),
                buy_qty,
                buy_cost.to_owned(),
            );
            assert_eq!(
                amounts(&line),
                expected,
                "{quantity} of {pack_qty} {breaks:?}"
            );
        }
    }

    #[test]
    fn availability_per_line() {
        // quantity, builds, allocated, on hand → required, shortage
        for (quantity, builds, allocated, on_hand, required, shortage) in [
            (4, None, 0, 0, 4, 4),
            (4, Some(1), 0, 0, 4, 4),
            (4, Some(3), 0, 0, 12, 12),
            (4, Some(3), 5, 0, 12, 7),
            (4, Some(3), 5, 6, 12, 1),
            (4, Some(3), 5, 7, 12, 0),
            (4, Some(3), 12, 0, 12, 0),
            (4, Some(3), 20, 100, 12, 0),
        ] {
            let case = Case {
                quantity,
                allocated,
                on_hand,
                ..Case::default()
            };
            let bom = try_cost(&[case], builds, None, None).unwrap();
            let line = &bom.lines[0];
            assert_eq!((line.required, line.shortage), (required, shortage));
            assert_eq!((line.allocated, line.on_hand), (allocated, on_hand));
            assert_eq!(bom.short_lines, usize::from(shortage > 0));
        }
    }

    #[test]
    fn prices_are_for_all_builds() {
        let case = Case {
            quantity: 4,
            offers: vec![
                offer(1, "USD", 1, 1, &[(1, "1"), (10, "0.8")]),
                // Cheaper for the 4 of one build, not for the 12 of three.
                offer(2, "USD", 1, 1, &[(1, "0.9")]),
            ],
            ..Case::default()
        };
        let bom = try_cost(&[case], Some(3), None, None).unwrap();
        let line = &bom.lines[0];
        assert_eq!(line.required, 12);
        assert!(selected(line, 1));
        let expected = ("0.8".to_owned(), "9.6".to_owned(), 12, "9.6".to_owned());
        assert_eq!(amounts(line), expected);
        assert_eq!(line.alternatives[0].line_cost, money("10.8"));
        assert_eq!(totals(&bom.material_cost), json!({"USD": "9.6"}));
        assert_eq!(totals(&bom.buy_cost), json!({"USD": "9.6"}));
    }

    #[test]
    fn the_shortage_is_priced_at_its_own_break() {
        let offers = vec![offer(1, "USD", 1, 1, &[(1, "1"), (100, "0.5")])];
        let case = Case {
            quantity: 100,
            on_hand: 90,
            offers,
            ..Case::default()
        };
        let expected = ("0.5".to_owned(), "50".to_owned(), 10, "10".to_owned());
        assert_eq!(amounts(&one(case.clone())), expected);

        let stocked = Case {
            on_hand: 100,
            ..case
        };
        let expected = ("0.5".to_owned(), "50".to_owned(), 0, "0".to_owned());
        assert_eq!(amounts(&one(stocked)), expected);
    }

    #[test]
    fn the_cheapest_order_wins() {
        let line = one(Case {
            quantity: 3,
            offers: vec![
                // The lowest unit price, but a whole reel costs 10.
                offer(1, "USD", 1000, 1, &[(1, "10")]),
                offer(2, "USD", 1, 1, &[(1, "0.5")]),
                offer(3, "USD", 1, 1, &[(1, "0.6")]),
            ],
            ..Case::default()
        });
        assert!(selected(&line, 2));
        let alternatives: Vec<_> = line.alternatives.iter().map(|q| q.offer_id).collect();
        assert_eq!(alternatives, [id(1), id(3)]);
    }

    #[test]
    fn ties_go_to_the_unit_price_then_the_earliest() {
        let single = |number| offer(number, "USD", 1, 1, &[(1, "1")]);
        // Two cost 2 either way; a pack of four has the lower unit price.
        let pack = |number| offer(number, "USD", 4, 1, &[(1, "2")]);
        for (offers, expected) in [
            (vec![single(1), pack(2)], 2),
            (vec![pack(2), single(1)], 2),
            // Input order decides, not the id.
            (vec![single(5), single(4)], 5),
        ] {
            let line = one(Case {
                quantity: 2,
                offers,
                ..Case::default()
            });
            assert!(selected(&line, expected), "{line:?}");
        }
    }

    #[test]
    fn alternatives_are_quoted_for_the_same_quantities() {
        let line = one(Case {
            quantity: 10,
            on_hand: 8,
            offers: vec![
                offer(1, "USD", 1, 1, &[(1, "0.1")]),
                offer(2, "EUR", 5, 1, &[(1, "4"), (10, "3")]),
                retired(offer(3, "USD", 1, 1, &[(1, "0.01")])),
                offer(4, "USD", 1, 1, &[]),
            ],
            pin: Some(1),
            ..Case::default()
        });
        assert_eq!(
            json!(line.alternatives),
            json!([{
                "offer_id": id::<OfferId>(2), "supplier": "Shop 2", "sku": "S2", "currency": "EUR",
                "unit_price": "0.6", "line_cost": "6", "buy_qty": 5, "buy_cost": "4",
            }])
        );
    }

    #[test]
    fn a_pinned_offer_is_used_when_it_can_be() {
        let offers = vec![
            offer(1, "USD", 1, 1, &[(1, "1")]),
            offer(2, "EUR", 1, 1, &[(1, "9")]),
            retired(offer(3, "USD", 1, 1, &[(1, "0.1")])),
            offer(4, "USD", 1, 1, &[]),
            retired(offer(5, "USD", 1, 1, &[])),
        ];
        let pin = |pin| {
            let case = Case {
                quantity: 2,
                pin: Some(pin),
                offers: offers.clone(),
                ..Case::default()
            };
            try_cost(&[case], None, Some("USD"), None).unwrap()
        };

        // More expensive and in another currency, but pinned.
        let bom = pin(2);
        assert!(selected(&bom.lines[0], 2));
        assert_eq!(totals(&bom.material_cost), json!({"EUR": "18"}));
        assert!(bom.warnings.is_empty());

        // Retired, with or without a price, or not among the offers.
        for number in [3, 5, 6] {
            let bom = pin(number);
            let line = &bom.lines[0];
            assert!(selected(line, 1) && !line.unpriced);
            let [warning] = &line.warnings[..] else {
                panic!("{:?}", line.warnings);
            };
            assert!(warning.contains(&id::<OfferId>(number).to_string()));
            assert_eq!(bom.warnings, [format!("10k: {warning}")]);
        }

        // Without a price the line is unpriced, although others have one.
        let bom = pin(4);
        let line = &bom.lines[0];
        assert!(selected(line, 4) && line.unpriced);
        assert_eq!(
            amounts(line),
            ("none".into(), "none".into(), 2, "none".into())
        );
        assert_eq!(line.alternatives.len(), 2);
        assert_eq!((bom.unpriced_lines, bom.short_lines), (1, 1));
        assert!(bom.material_cost.is_empty() && bom.buy_cost.is_empty());
    }

    #[test]
    fn the_pin_is_reported_beside_the_selected_offer() {
        let offers = vec![
            offer(1, "USD", 1, 1, &[(1, "1")]),
            offer(2, "USD", 1, 1, &[(1, "9")]),
            retired(offer(3, "USD", 1, 1, &[(1, "0.1")])),
            offer(4, "USD", 1, 1, &[]),
        ];
        for (pin, selected) in [(None, 1), (Some(2), 2), (Some(3), 1), (Some(4), 4)] {
            let line = one(Case {
                quantity: 1,
                pin,
                offers: offers.clone(),
                ..Case::default()
            });
            assert_eq!(line.pinned_offer_id, pin.map(id));
            assert_eq!(line.offer_id, Some(id(selected)), "{pin:?}");
            let has_pin = json!(line).get("pinned_offer_id").is_some();
            assert_eq!(has_pin, pin.is_some());
        }
    }

    #[test]
    fn lines_without_a_priced_offer_are_unpriced() {
        for offers in [
            vec![],
            vec![offer(1, "USD", 100, 100, &[])],
            vec![retired(offer(1, "USD", 1, 1, &[(1, "1")]))],
        ] {
            let case = Case {
                quantity: 5,
                on_hand: 2,
                offers,
                ..Case::default()
            };
            let bom = try_cost(&[case], None, None, None).unwrap();
            assert_eq!(bom.currency, None);
            assert_eq!(bom.unpriced_lines, 1);
            let line = &bom.lines[0];
            assert!(line.unpriced && line.offer_id.is_none() && line.alternatives.is_empty());
            assert_eq!(
                amounts(line),
                ("none".into(), "none".into(), 3, "none".into())
            );
        }
    }

    #[test]
    fn the_costing_currency() {
        let price = &[(1, "1")][..];
        let line = |offers| Case {
            quantity: 1,
            offers,
            ..Case::default()
        };
        // EUR is on the most priced offers; the USD ones are unpriced or retired.
        let most_eur = [
            line(vec![
                offer(1, "USD", 1, 1, price),
                offer(2, "EUR", 1, 1, price),
            ]),
            line(vec![
                offer(3, "EUR", 1, 1, price),
                offer(4, "USD", 1, 1, &[]),
                retired(offer(5, "USD", 1, 1, price)),
            ]),
        ];
        let tied = [line(vec![
            offer(1, "USD", 1, 1, price),
            offer(2, "GBP", 1, 1, price),
        ])];
        for (cases, asked, project, expected) in [
            (&most_eur[..], Some("USD"), Some("GBP"), Some("USD")),
            (&most_eur, None, Some("GBP"), Some("GBP")),
            (&most_eur, None, None, Some("EUR")),
            (&tied, None, None, Some("GBP")),
            (&[], None, None, None),
            (&[], None, Some("USD"), Some("USD")),
        ] {
            let bom = try_cost(cases, None, asked, project).unwrap();
            assert_eq!(bom.currency, expected.map(currency));
        }
    }

    #[test]
    fn a_part_without_the_costing_currency_falls_back() {
        let bom = try_cost(
            &[
                Case {
                    quantity: 2,
                    offers: vec![
                        offer(1, "USD", 1, 1, &[(1, "1")]),
                        offer(2, "GBP", 1, 1, &[(1, "5")]),
                        offer(3, "GBP", 1, 1, &[(1, "4")]),
                    ],
                    ..Case::default()
                },
                Case {
                    quantity: 3,
                    on_hand: 1,
                    offers: vec![
                        // Cheaper, but not in the costing currency.
                        offer(4, "GBP", 1, 1, &[(1, "0.1")]),
                        offer(5, "EUR", 1, 1, &[(1, "2")]),
                    ],
                    ..Case::default()
                },
                Case {
                    quantity: 1,
                    offers: vec![offer(6, "EUR", 1, 1, &[(1, "0.5")])],
                    ..Case::default()
                },
            ],
            None,
            Some("EUR"),
            None,
        )
        .unwrap();
        assert!(selected(&bom.lines[0], 3));
        assert!(selected(&bom.lines[1], 5));
        // Never added across currencies.
        assert_eq!(
            totals(&bom.material_cost),
            json!({"EUR": "6.5", "GBP": "8"})
        );
        assert_eq!(totals(&bom.buy_cost), json!({"EUR": "4.5", "GBP": "8"}));
    }

    /// The warning for an offer of this shop.
    fn too_expensive(number: usize) -> String {
        format!(
            "the cost with the offer of Shop {number} is too large and was left out; \
             lower the quantity or builds, or correct the price"
        )
    }

    #[test]
    fn builds_out_of_range_is_an_error() {
        let huge = Case {
            quantity: i64::MAX,
            ..Case::default()
        };
        for (cases, builds) in [
            (vec![], 0),
            (vec![], -1),
            (vec![], 1_000_000_001),
            (vec![huge.clone()], 2),
        ] {
            let error = try_cost(&cases, Some(builds), None, None).unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput);
            assert_eq!(json!(error)["details"]["field"], "builds");
        }
        let error = try_cost(std::slice::from_ref(&huge), Some(2), None, None).unwrap_err();
        assert!(error.to_string().contains("10k"));
        assert_eq!(one(huge).required, i64::MAX);
    }

    #[test]
    fn an_offer_out_of_range_is_left_out_of_the_line() {
        let price = |number, code, price| offer(number, code, 1, 1, &[(1, price)]);
        let reel = |price| offer(1, "USD", 1000, 5000, &[(1, price)]);
        // quantity, on hand, offers, selected, alternatives, left out
        for (quantity, on_hand, offers, expected, others, left_out) in [
            // Its line cost, with nothing to buy.
            (
                2,
                2,
                vec![price(1, "USD", "600000000")],
                None,
                &[][..],
                &[1][..],
            ),
            // Only its buy cost.
            (1, 0, vec![reel("600000000")], None, &[], &[1]),
            // Only its buy quantity.
            (
                i64::MAX,
                0,
                vec![offer(1, "USD", 1_000_000_000, 1, &[(1, "0")])],
                None,
                &[],
                &[1],
            ),
            // It is the cheapest for what is required, but not for what is missing.
            (
                10,
                5,
                vec![
                    offer(1, "USD", 1, 1, &[(1, "1000000000"), (10, "0.1")]),
                    price(2, "USD", "1"),
                    price(3, "USD", "2"),
                ],
                Some(2),
                &[3],
                &[1],
            ),
            // The part has no other offer in the costing currency.
            (
                2,
                0,
                vec![
                    price(1, "USD", "600000000"),
                    price(2, "GBP", "1"),
                    price(3, "EUR", "9"),
                ],
                Some(3),
                &[2],
                &[1],
            ),
            // One warning for each.
            (
                2,
                0,
                vec![price(1, "USD", "600000000"), price(2, "EUR", "700000000")],
                None,
                &[],
                &[1, 2],
            ),
        ] {
            let case = Case {
                quantity,
                on_hand,
                offers,
                ..Case::default()
            };
            let bom = try_cost(&[case], None, Some("USD"), None).unwrap();
            let line = &bom.lines[0];
            assert_eq!(line.offer_id, expected.map(id));
            assert_eq!(line.unpriced, expected.is_none());
            assert_eq!(bom.unpriced_lines, usize::from(expected.is_none()));
            let alternatives: Vec<OfferId> = line.alternatives.iter().map(|q| q.offer_id).collect();
            let others: Vec<OfferId> = others.iter().map(|number| id(*number)).collect();
            assert_eq!(alternatives, others);
            let warnings: Vec<_> = left_out
                .iter()
                .map(|number| too_expensive(*number))
                .collect();
            assert_eq!(line.warnings, warnings);
            let named: Vec<_> = warnings.iter().map(|text| format!("10k: {text}")).collect();
            assert_eq!(bom.warnings, named);
            if expected.is_none() {
                assert_eq!((line.buy_qty, &line.currency), (line.shortage, &None));
                assert!(bom.material_cost.is_empty() && bom.buy_cost.is_empty());
            }
        }
        // At the limit is fine.
        let line = one(Case {
            quantity: 1,
            offers: vec![price(1, "USD", "1000000000")],
            ..Case::default()
        });
        assert_eq!(line.line_cost, Some(Money::MAX_INPUT));
        assert!(line.warnings.is_empty());
    }

    #[test]
    fn an_offer_out_of_range_still_counts_for_the_costing_currency() {
        let case = Case {
            quantity: 2,
            offers: vec![
                offer(1, "EUR", 1, 1, &[(1, "600000000")]),
                offer(2, "GBP", 1, 1, &[(1, "1")]),
            ],
            ..Case::default()
        };
        let bom = try_cost(&[case], None, None, None).unwrap();
        assert_eq!(bom.currency, Some(currency("EUR")));
        assert!(selected(&bom.lines[0], 2));
        assert_eq!(bom.lines[0].warnings, [too_expensive(1)]);
    }

    #[test]
    fn a_pinned_offer_out_of_range_makes_the_line_unpriced() {
        let line = one(Case {
            quantity: 2,
            pin: Some(1),
            offers: vec![
                offer(1, "USD", 1, 1, &[(1, "600000000")]),
                offer(2, "USD", 1, 1, &[(1, "1")]),
            ],
            ..Case::default()
        });
        assert!(line.unpriced);
        assert_eq!((line.offer_id, line.pinned_offer_id), (None, Some(id(1))));
        assert_eq!(line.alternatives.len(), 1);
        assert!(line.alternatives[0].offer_id == id(2));
        assert_eq!(line.warnings, [too_expensive(1)]);
    }

    #[test]
    fn a_total_out_of_range_is_left_out() {
        let case = |code, on_hand, price| Case {
            quantity: 1,
            on_hand,
            offers: vec![offer(1, code, 1, 1, &[(1, price)])],
            ..Case::default()
        };
        let warning = |field| {
            format!(
                "the total `{field}` in USD is too large and was left out; \
                 lower the quantities or builds, or correct the prices"
            )
        };
        // The last line fits again, but the total is still that of all lines.
        let cases = |on_hand| {
            [
                case("USD", 0, "600000000"),
                case("EUR", 0, "2"),
                case("USD", on_hand, "600000000"),
                case("USD", 0, "1"),
            ]
        };
        let bom = try_cost(&cases(0), None, None, None).unwrap();
        assert_eq!(totals(&bom.material_cost), json!({"EUR": "2"}));
        assert_eq!(totals(&bom.buy_cost), json!({"EUR": "2"}));
        assert_eq!(
            bom.warnings,
            [warning("material_cost"), warning("buy_cost")]
        );
        assert_eq!(bom.unpriced_lines, 0);

        // Each total for itself.
        let bom = try_cost(&cases(1), None, None, None).unwrap();
        assert_eq!(totals(&bom.material_cost), json!({"EUR": "2"}));
        let expected = json!({"EUR": "2", "USD": "600000001"});
        assert_eq!(totals(&bom.buy_cost), expected);
        assert_eq!(bom.warnings, [warning("material_cost")]);

        // Past the integer too, the last line does not start the sum again.
        let mut cases = vec![case("USD", 0, "1000000000"); 9224];
        cases.push(case("USD", 0, "1"));
        let bom = try_cost(&cases, None, None, None).unwrap();
        assert!(bom.material_cost.is_empty() && bom.buy_cost.is_empty());
        assert_eq!(
            bom.warnings,
            [warning("material_cost"), warning("buy_cost")]
        );
    }

    #[test]
    fn output_omits_what_is_empty() {
        let bom = try_cost(&[], None, None, None).unwrap();
        assert_eq!(json!(bom), json!({"unpriced_lines": 0, "short_lines": 0}));

        let bom = try_cost(
            &[Case {
                quantity: 1,
                ..Case::default()
            }],
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            json!(bom.lines),
            json!([{
                "part_id": id::<PartId>(900), "name": "10k", "stock_unit": "pcs", "quantity": 1,
                "required": 1, "allocated": 0, "on_hand": 0, "shortage": 1, "buy_qty": 1,
                "unpriced": true,
            }])
        );
        let read: CostedBom = serde_json::from_value(json!(bom)).unwrap();
        assert_eq!(read, bom);
    }

    /// Amounts stay far below the limit, so that costing always succeeds.
    fn any_offer() -> impl Strategy<Value = Offer> {
        (
            prop::sample::select(vec!["EUR", "GBP", "USD"]),
            1..200_i64,
            1..200_i64,
            prop::collection::btree_map(1..200_i64, 0..5_000_000_i64, 0..4),
            prop::bool::weighted(0.2),
        )
            .prop_map(|(code, pack_qty, moq, breaks, retired)| Offer {
                prices: breaks
                    .into_iter()
                    .map(|(min_qty, micros)| PriceBreak {
                        min_qty,
                        pack_price: Money::from_micros(micros).unwrap(),
                        unit_price: Money::default(),
                    })
                    .collect(),
                retired,
                ..offer(0, code, pack_qty, moq, &[])
            })
    }

    fn any_case() -> impl Strategy<Value = Case> {
        (
            1..500_i64,
            0..300_i64,
            0..300_i64,
            prop::option::of(1..6_usize),
            prop::collection::vec(any_offer(), 0..5),
        )
            .prop_map(|(quantity, on_hand, allocated, pin, mut offers)| {
                for (index, offer) in offers.iter_mut().enumerate() {
                    offer.id = id(index + 1);
                }
                Case {
                    quantity,
                    on_hand,
                    allocated,
                    pin,
                    offers,
                }
            })
    }

    /// `cost(n)` as SPEC section 7 words it, by trying one pack more at a time where it is short.
    fn spec_cost(offer: &Offer, n: i64) -> (i128, i64) {
        let smallest = offer.prices.iter().map(|p| p.min_qty).min().unwrap();
        let least = n.max(offer.moq).max(smallest);
        let mut packs = least / offer.pack_qty;
        while packs * offer.pack_qty < least {
            packs += 1;
        }
        let mut breaks = offer.prices.clone();
        breaks.sort_by_key(|p| p.min_qty);
        breaks.retain(|p| p.min_qty <= packs * offer.pack_qty);
        let price = breaks.last().unwrap().pack_price.micros();
        (
            i128::from(packs) * i128::from(price),
            packs * offer.pack_qty,
        )
    }

    proptest! {
        #[test]
        fn the_rule_holds(
            cases in prop::collection::vec(any_case(), 0..4),
            builds in 1..4_i64,
            asked in prop::option::of(prop::sample::select(vec!["EUR", "USD", "JPY"])),
        ) {
            let bom = try_cost(&cases, Some(builds), asked, None).unwrap();
            let mut material = BTreeMap::<Currency, i64>::new();
            let mut buy = BTreeMap::<Currency, i64>::new();
            for (line, case) in bom.lines.iter().zip(&cases) {
                let Some(line_cost) = line.line_cost else {
                    prop_assert!(line.unpriced);
                    prop_assert_eq!(line.buy_qty, line.shortage);
                    continue;
                };
                let code = line.currency.clone().unwrap();
                let buy_cost = line.buy_cost.unwrap();
                prop_assert!(line_cost.micros() >= 0 && buy_cost.micros() >= 0);
                *material.entry(code.clone()).or_default() += line_cost.micros();
                *buy.entry(code.clone()).or_default() += buy_cost.micros();

                let offer = case.offers.iter().find(|o| Some(o.id) == line.offer_id).unwrap();
                if line.shortage > 0 {
                    let smallest = offer.prices.iter().map(|p| p.min_qty).min().unwrap();
                    prop_assert_eq!(line.buy_qty % offer.pack_qty, 0);
                    prop_assert!(line.buy_qty >= line.shortage.max(offer.moq).max(smallest));
                    let expected = (i128::from(buy_cost.micros()), line.buy_qty);
                    prop_assert_eq!(expected, spec_cost(offer, line.shortage));
                } else {
                    prop_assert_eq!((line.buy_qty, buy_cost.micros()), (0, 0));
                }
                if line.offer_id != case.pin.map(id) {
                    let (cost, _) = spec_cost(offer, line.required);
                    for other in &case.offers {
                        if !other.retired && !other.prices.is_empty() && other.currency == code {
                            prop_assert!(cost <= spec_cost(other, line.required).0);
                        }
                    }
                }
            }
            let micros = |totals: &BTreeMap<Currency, Money>| -> BTreeMap<Currency, i64> {
                totals.iter().map(|(c, m)| (c.clone(), m.micros())).collect()
            };
            prop_assert_eq!(micros(&bom.material_cost), material);
            prop_assert_eq!(micros(&bom.buy_cost), buy);

            let read: CostedBom = serde_json::from_value(json!(bom)).unwrap();
            prop_assert_eq!(read, bom);
        }

        #[test]
        fn extreme_numbers_never_panic(
            numbers in prop::array::uniform7(prop_oneof![0..=1_000_000_000_i64, any::<i64>()]),
            builds in prop_oneof![1..=1_000_000_000_i64, any::<i64>()],
        ) {
            let [quantity, on_hand, allocated, pack_qty, moq, min_qty, price] = numbers;
            let mut odd = offer(1, "USD", pack_qty, moq, &[(1, "1"), (2, "1")]);
            odd.prices[0].min_qty = min_qty;
            odd.prices[0].pack_price = Money::from_micros(price).unwrap_or_default();
            let offers = vec![odd];
            let case = Case { quantity, on_hand, allocated, offers, ..Case::default() };
            let _ = try_cost(std::slice::from_ref(&case), Some(builds), None, None);
            let _ = try_cost(&[case], None, None, None);
        }
    }
}

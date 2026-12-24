//! Stock.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::id::{OfferId, PartId, ProjectId};
use crate::model::{Movement, MovementReason};
use crate::money::{Currency, Money};
use crate::op::{Idempotency, Op, OpKind, Paths, Tx};
use crate::store::ledger;
use crate::store::projects::resolve_project;
use crate::text::text_enum;
use crate::validate;

text_enum! {
    /// Why stock is added.
    AddReason {
        /// Bought.
        Purchase = "purchase",
        /// Came back from a project.
        Return = "return",
        /// Found or miscounted.
        Adjust = "adjust",
    }
}

text_enum! {
    /// Why stock is removed.
    RemoveReason {
        /// Taken for a project.
        Use = "use",
        /// Damaged.
        Broken = "broken",
        /// Missing.
        Lost = "lost",
        /// Miscounted.
        Adjust = "adjust",
    }
}

/// The recorded change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StockChangeOutput {
    /// The new entry of the ledger.
    pub movement: Movement,
    /// The stock on hand now.
    pub on_hand: i64,
}

/// Adds stock.
pub struct StockAdd;

/// The stock to add.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StockAddInput {
    /// The part.
    pub part_id: PartId,
    /// The number of stock units to add.
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub quantity: i64,
    /// `purchase`: bought. `return`: a project gives back what it used. `adjust`: a correction.
    pub reason: AddReason,
    /// Id or slug of the project. Required for `return`.
    #[serde(default)]
    pub project: Option<String>,
    /// The offer of this part it was bought from.
    #[serde(default)]
    pub offer_id: Option<OfferId>,
    /// What one stock unit cost. Needs `currency`.
    #[serde(default)]
    pub unit_cost: Option<Money>,
    /// The currency of `unit_cost`.
    #[serde(default)]
    pub currency: Option<Currency>,
    /// A remark for the ledger.
    #[serde(default)]
    pub note: String,
}

impl Op for StockAdd {
    const NAME: &'static str = "stock_add";
    const DESCRIPTION: &'static str = "Add stock of a part and record why: `purchase`, `return` \
        from a project (at most what the project used), or `adjust` for a correction.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Required,
    };
    const PATHS: Paths = Paths::None;
    type Input = StockAddInput;
    type Output = StockChangeOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        validate::quantity("quantity", input.quantity)?;
        post(
            tx,
            ledger::Movement {
                part_id: input.part_id,
                quantity: input.quantity,
                reason: match input.reason {
                    AddReason::Purchase => MovementReason::Purchase,
                    AddReason::Return => MovementReason::Return,
                    AddReason::Adjust => MovementReason::Adjust,
                },
                project_id: project_id(tx, input.project.as_deref())?,
                offer_id: input.offer_id,
                unit_cost: input.unit_cost,
                currency: input.currency.clone(),
                note: input.note.clone(),
            },
        )
    }
}

/// Removes stock.
pub struct StockRemove;

/// The stock to remove.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StockRemoveInput {
    /// The part.
    pub part_id: PartId,
    /// The number of stock units to remove.
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub quantity: i64,
    /// `use`: taken for a project. `broken`, `lost`: gone. `adjust`: a correction.
    pub reason: RemoveReason,
    /// Id or slug of the project. Required for `use`.
    #[serde(default)]
    pub project: Option<String>,
    /// A remark for the ledger.
    #[serde(default)]
    pub note: String,
}

impl Op for StockRemove {
    const NAME: &'static str = "stock_remove";
    const DESCRIPTION: &'static str = "Take stock of a part and record why: `use` for a project, \
        `broken`, `lost`, or `adjust` for a correction. Fails and changes nothing when there is \
        less stock than requested.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Required,
    };
    const PATHS: Paths = Paths::None;
    type Input = StockRemoveInput;
    type Output = StockChangeOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        validate::quantity("quantity", input.quantity)?;
        post(
            tx,
            ledger::Movement {
                part_id: input.part_id,
                quantity: -input.quantity,
                reason: match input.reason {
                    RemoveReason::Use => MovementReason::Use,
                    RemoveReason::Broken => MovementReason::Broken,
                    RemoveReason::Lost => MovementReason::Lost,
                    RemoveReason::Adjust => MovementReason::Adjust,
                },
                project_id: project_id(tx, input.project.as_deref())?,
                offer_id: None,
                unit_cost: None,
                currency: None,
                note: input.note.clone(),
            },
        )
    }
}

fn project_id(tx: &Tx<'_>, id_or_slug: Option<&str>) -> Result<Option<ProjectId>> {
    id_or_slug
        .map(|text| resolve_project(tx, text).map(|project| project.id))
        .transpose()
}

fn post(tx: &Tx<'_>, movement: ledger::Movement) -> Result<StockChangeOutput> {
    let movement = ledger::post(tx, movement)?;
    Ok(StockChangeOutput {
        on_hand: movement.balance_after,
        movement,
    })
}

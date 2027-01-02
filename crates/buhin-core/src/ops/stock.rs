//! Stock.

use dodai::text_enum;
use rusqlite::{Row, ToSql, params_from_iter};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::id::{OfferId, PartId, ProjectId};
use crate::model::{Movement, MovementReason};
use crate::money::{Currency, Money};
use crate::op::{Idempotency, Op, OpKind, Paths};
use crate::store::ledger;
use crate::store::projects::resolve_project;
use crate::validate;
use crate::{Env, Tx};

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

impl Op<Env> for StockAdd {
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

impl Op<Env> for StockRemove {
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

/// Sets the stock to a count.
pub struct StockSet;

/// The count.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StockSetInput {
    /// The part.
    pub part_id: PartId,
    /// The number of stock units counted.
    #[schemars(range(min = 0, max = 1_000_000_000))]
    pub quantity: i64,
    /// A remark for the ledger. Not kept when the count equals the stock.
    #[serde(default)]
    pub note: String,
}

/// What the count changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StockSetOutput {
    /// The stock on hand now.
    pub on_hand: i64,
    /// Whether the count differed from the stock.
    pub changed: bool,
    /// The new entry of the ledger, if the count differed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub movement: Option<Movement>,
}

impl Op<Env> for StockSet {
    const NAME: &'static str = "stock_set";
    const DESCRIPTION: &'static str = "Set the stock of a part to what was counted. The \
        difference is recorded as one `adjust` movement, or nothing when the count equals the \
        stock. Use it after counting, when you know the total. When you know how many came or \
        went and why, use `stock_add` or `stock_remove`: a count records no purchase, project or \
        loss.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Required,
    };
    const PATHS: Paths = Paths::None;
    type Input = StockSetInput;
    type Output = StockSetOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        validate::quantity_or_zero("quantity", input.quantity)?;
        validate::long_text("note", &input.note)?;
        let on_hand = ledger::writable_stock(tx, input.part_id)?;
        let difference = input.quantity - on_hand;
        if difference == 0 {
            return Ok(StockSetOutput {
                on_hand,
                changed: false,
                movement: None,
            });
        }
        let size = difference.abs();
        if validate::quantity("quantity", size).is_err() {
            let message = format!(
                "the count differs from the stock on hand by {size}, more than the 1000000000 one \
                 movement can record"
            );
            // Only a lower count can be that far off: a count is at most the limit itself.
            return Err(Error::invalid_input("quantity", message).with_hint(
                "Take stock away with `stock_remove`, reason `adjust`, in steps of at most \
                 1000000000, then send the count again.",
            ));
        }
        let StockChangeOutput { movement, on_hand } = post(
            tx,
            ledger::Movement {
                part_id: input.part_id,
                quantity: difference,
                reason: MovementReason::Adjust,
                project_id: None,
                offer_id: None,
                unit_cost: None,
                currency: None,
                note: input.note.clone(),
            },
        )?;
        Ok(StockSetOutput {
            on_hand,
            changed: true,
            movement: Some(movement),
        })
    }
}

/// Reads the ledger.
pub struct StockLog;

/// Which movements to list. Every filter given has to match.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StockLogInput {
    /// Only movements of this part.
    #[serde(default)]
    pub part_id: Option<PartId>,
    /// Only movements for the project with this id or slug.
    #[serde(default)]
    pub project: Option<String>,
    /// Only movements with this reason.
    #[serde(default)]
    pub reason: Option<MovementReason>,
    /// The largest number of movements to return.
    #[serde(default = "super::default_limit")]
    #[schemars(range(min = 1, max = validate::MAX_LIMIT))]
    pub limit: u32,
    /// The number of movements to skip.
    #[serde(default)]
    pub offset: u32,
}

/// A page of the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StockLogOutput {
    /// The movements, newest first.
    pub items: Vec<StockLogEntry>,
    /// The number of movements that match, on all pages.
    pub total: i64,
}

/// A movement with what its ids stand for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StockLogEntry {
    /// The movement.
    #[serde(flatten)]
    pub movement: Movement,
    /// The name of the part.
    pub part_name: String,
    /// The unit the part is counted in.
    pub stock_unit: String,
    /// The slug of the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
}

impl Op<Env> for StockLog {
    const NAME: &'static str = "stock_log";
    const DESCRIPTION: &'static str = "Read the audit trail of the stock, newest first: who took \
        or added how many of which part, when, why and for which project. Filter by part, project \
        and reason. `quantity` is negative when stock was taken; `balance_after` is the stock \
        after the movement. To see only what a project still holds, use `project_get`.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = StockLogInput;
    type Output = StockLogOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        validate::limit("limit", input.limit)?;
        if let Some(part_id) = input.part_id {
            // An archived part keeps its log.
            let exists = tx
                .conn()
                .prepare_cached("SELECT 1 FROM parts WHERE id = ?1")?
                .exists([part_id])?;
            if !exists {
                return Err(Error::not_found("part", part_id));
            }
        }
        let project_id = project_id(tx, input.project.as_deref())?;

        // Only the filters given, so that the indexes on part and project are used.
        let mut filter = "WHERE true".to_owned();
        let mut values: Vec<&dyn ToSql> = Vec::new();
        if let Some(part_id) = &input.part_id {
            filter += " AND m.part_id = ?";
            values.push(part_id);
        }
        if let Some(project_id) = &project_id {
            filter += " AND m.project_id = ?";
            values.push(project_id);
        }
        if let Some(reason) = &input.reason {
            filter += " AND m.reason = ?";
            values.push(reason);
        }
        let total = tx
            .conn()
            .prepare_cached(&format!("SELECT count(*) FROM stock_movements m {filter}"))?
            .query_row(params_from_iter(&values), |row| row.get(0))?;
        values.extend([&input.limit as &dyn ToSql, &input.offset]);
        let items = tx
            .conn()
            .prepare_cached(&format!(
                "SELECT m.*, parts.name AS part_name, parts.stock_unit, projects.slug AS project_slug
                 FROM stock_movements m
                 JOIN parts ON parts.id = m.part_id
                 LEFT JOIN projects ON projects.id = m.project_id
                 {filter} ORDER BY m.seq DESC LIMIT ? OFFSET ?"
            ))?
            .query_map(params_from_iter(&values), log_entry)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(StockLogOutput { items, total })
    }
}

fn log_entry(row: &Row<'_>) -> rusqlite::Result<StockLogEntry> {
    let unit_cost: Option<i64> = row.get("unit_cost_micros")?;
    Ok(StockLogEntry {
        movement: Movement {
            seq: row.get("seq")?,
            id: row.get("id")?,
            part_id: row.get("part_id")?,
            quantity: row.get("delta")?,
            reason: row.get("reason")?,
            project_id: row.get("project_id")?,
            offer_id: row.get("offer_id")?,
            // The schema keeps the cost at zero or more.
            unit_cost: unit_cost.and_then(Money::from_micros),
            currency: row.get("currency")?,
            balance_after: row.get("balance_after")?,
            note: row.get("note")?,
            actor: row.get("actor")?,
            created_at: row.get("created_at")?,
        },
        part_name: row.get("part_name")?,
        stock_unit: row.get("stock_unit")?,
        project_slug: row.get("project_slug")?,
    })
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

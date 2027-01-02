//! The stock ledger: the only code that changes stock.

use rusqlite::{OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::offers::offer_part;
use super::projects::resolve_project;
use crate::Tx;
use crate::error::{self, ConflictReason, Error, Result};
use crate::id::{MovementId, OfferId, PartId, ProjectId};
use crate::model::{self, Allocation, MovementReason, ProjectStatus};
use crate::money::{Currency, Money};
use crate::validate;

/// A change of stock to be recorded.
#[derive(Debug, Clone)]
pub(crate) struct Movement {
    pub(crate) part_id: PartId,
    /// Positive to add stock, negative to take it.
    pub(crate) quantity: i64,
    pub(crate) reason: MovementReason,
    pub(crate) project_id: Option<ProjectId>,
    pub(crate) offer_id: Option<OfferId>,
    pub(crate) unit_cost: Option<Money>,
    pub(crate) currency: Option<Currency>,
    pub(crate) note: String,
}

/// A recorded change of stock.
pub(crate) type Posted = model::Movement;

/// What a request takes and the stock does not have (`details.shortages`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Shortage {
    pub(crate) part_id: PartId,
    pub(crate) requested: i64,
    pub(crate) on_hand: i64,
    pub(crate) shortage: i64,
}

/// Records a movement, or fails and changes nothing.
pub(crate) fn post(tx: &Tx<'_>, movement: Movement) -> Result<Posted> {
    check_shape(&movement)?;
    let Movement {
        part_id,
        quantity,
        reason,
        project_id,
        offer_id,
        unit_cost,
        currency,
        note,
    } = movement;

    let on_hand = writable_stock(tx, part_id)?;
    if let Some(project_id) = project_id {
        let project = resolve_project(tx, &project_id.to_string())?;
        if project.status == ProjectStatus::Archived {
            return Err(archived("project", &project.name));
        }
    }
    if let Some(offer_id) = offer_id {
        check_offer(tx, offer_id, part_id)?;
    }
    if let (MovementReason::Return, Some(project_id)) = (reason, project_id) {
        let used = net_use(tx, project_id, part_id)?;
        if quantity > used {
            return Err(Error::conflict(
                ConflictReason::ReturnExceedsUse.as_str(),
                format!("the project has {used} of this part to return, not {quantity}"),
            )
            .with_hint("Return at most that many; record other found stock as `adjust`."));
        }
    }
    let balance_after = on_hand.checked_add(quantity).ok_or_else(|| {
        Error::invalid_input(
            "quantity",
            format!("the stock of {on_hand} cannot grow by {quantity}: the sum is too large"),
        )
        .with_hint(
            "Read the part with part_get and check its stock, then record a smaller quantity.",
        )
    })?;
    if balance_after < 0 {
        return Err(error::insufficient_stock([Shortage {
            part_id,
            requested: -quantity,
            on_hand,
            shortage: -balance_after,
        }]));
    }

    let id: MovementId = tx.new_id();
    tx.conn()
        .prepare_cached(
            "INSERT INTO stock_movements (id, part_id, delta, reason, project_id, offer_id,
               unit_cost_micros, currency, balance_after, note, actor, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )?
        .execute(params![
            id,
            part_id,
            quantity,
            reason,
            project_id,
            offer_id,
            unit_cost.map(Money::micros),
            currency,
            balance_after,
            note,
            tx.actor(),
            tx.now(),
        ])?;
    Ok(Posted {
        seq: tx.conn().last_insert_rowid(),
        id,
        part_id,
        quantity,
        reason,
        project_id,
        offer_id,
        unit_cost,
        currency,
        balance_after,
        note,
        actor: tx.actor().to_owned(),
        created_at: tx.now(),
    })
}

/// What a project has used of a part minus what it returned.
pub(crate) fn net_use(tx: &Tx<'_>, project: ProjectId, part: PartId) -> Result<i64> {
    let used = tx
        .conn()
        .prepare_cached(
            "SELECT -coalesce(sum(delta), 0) FROM stock_movements
             WHERE project_id = ?1 AND part_id = ?2 AND reason IN ('use', 'return')",
        )?
        .query_row(params![project, part], |row| row.get(0))?;
    Ok(used)
}

/// The projects that hold stock of a part, by slug.
pub(crate) fn allocations(tx: &Tx<'_>, part: PartId) -> Result<Vec<Allocation>> {
    let allocations = tx
        .conn()
        .prepare_cached(
            "SELECT p.id, p.slug, -sum(m.delta) AS quantity
             FROM stock_movements m JOIN projects p ON p.id = m.project_id
             WHERE m.part_id = ?1 AND m.reason IN ('use', 'return')
             GROUP BY p.id HAVING quantity > 0 ORDER BY p.slug",
        )?
        .query_map([part], |row| {
            Ok(Allocation {
                project_id: row.get(0)?,
                slug: row.get(1)?,
                quantity: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(allocations)
}

/// The stock of a part that the project has used and not returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectAllocation {
    /// The part.
    pub part_id: PartId,
    /// The name of the part.
    pub name: String,
    /// The number of stock units.
    pub quantity: i64,
    /// The unit the part is counted in.
    pub stock_unit: String,
}

/// The parts of which a project holds stock, by name.
pub(crate) fn project_allocations(
    tx: &Tx<'_>,
    project: ProjectId,
) -> Result<Vec<ProjectAllocation>> {
    let allocations = tx
        .conn()
        .prepare_cached(
            "SELECT p.id, p.name, -sum(m.delta) AS quantity, p.stock_unit
             FROM stock_movements m JOIN parts p ON p.id = m.part_id
             WHERE m.project_id = ?1 AND m.reason IN ('use', 'return')
             GROUP BY p.id HAVING quantity > 0 ORDER BY p.name_key, p.seq",
        )?
        .query_map([project], |row| {
            Ok(ProjectAllocation {
                part_id: row.get(0)?,
                name: row.get(1)?,
                quantity: row.get(2)?,
                stock_unit: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(allocations)
}

/// The rules that need no database.
fn check_shape(movement: &Movement) -> Result<()> {
    use MovementReason::{Adjust, Broken, Import, Lost, Purchase, Return, Use};

    validate::quantity("quantity", movement.quantity.saturating_abs())?;
    let sign_fits = match movement.reason {
        Purchase | Return | Import => movement.quantity > 0,
        Use | Broken | Lost => movement.quantity < 0,
        Adjust => true,
    };
    if !sign_fits {
        return Err(Error::invalid_input(
            "quantity",
            format!(
                "`{}` cannot change the stock by {}",
                movement.reason.as_str(),
                movement.quantity
            ),
        ));
    }
    validate::long_text("note", &movement.note)?;
    match (&movement.unit_cost, &movement.currency) {
        (Some(_), None) => {
            return Err(Error::invalid_input(
                "currency",
                "`unit_cost` needs a `currency`",
            ));
        }
        (None, Some(_)) => {
            return Err(Error::invalid_input(
                "unit_cost",
                "`currency` needs a `unit_cost`",
            ));
        }
        _ => {}
    }
    if matches!(movement.reason, Use | Return) && movement.project_id.is_none() {
        return Err(Error::invalid_input(
            "project",
            format!("`{}` needs a project", movement.reason.as_str()),
        )
        .with_hint("Send the id or slug of the project; project_create makes a new one."));
    }
    Ok(())
}

/// The stock of a part that accepts writes; for operations that write to a part without posting a movement.
pub(crate) fn writable_stock(tx: &Tx<'_>, part_id: PartId) -> Result<i64> {
    let (name, on_hand, is_archived): (String, i64, bool) = tx
        .conn()
        .prepare_cached("SELECT name, on_hand, archived_at IS NOT NULL FROM parts WHERE id = ?1")?
        .query_row([part_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional()?
        .ok_or_else(|| Error::not_found("part", part_id))?;
    if is_archived {
        return Err(archived("part", &name));
    }
    Ok(on_hand)
}

/// Whether an offer exists and is for this part.
pub(crate) fn check_offer(tx: &Tx<'_>, offer_id: OfferId, part_id: PartId) -> Result<()> {
    if offer_part(tx, offer_id)? != part_id {
        return Err(
            Error::invalid_input("offer_id", "this offer is for another part")
                .with_hint("part_get lists the offers of a part."),
        );
    }
    Ok(())
}

/// The refusal of an archived record; for operations that write to one without posting a movement.
pub(crate) fn archived(kind: &str, name: &str) -> Error {
    Error::conflict(
        ConflictReason::Archived.as_str(),
        format!("the {kind} `{name}` is archived"),
    )
    .with_hint(format!("Restore the {kind} before changing it."))
}

#[cfg(test)]
mod tests {
    use rusqlite::TransactionBehavior;
    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;
    use crate::testkit::{
        TestHome, add_offer, add_part, add_project, assert_store_consistent, movement, with_tx,
    };
    use MovementReason::{Adjust, Broken, Import, Lost, Purchase, Return, Use};

    fn movement_count(tx: &Tx<'_>) -> i64 {
        tx.conn()
            .query_row("SELECT count(*) FROM stock_movements", [], |row| row.get(0))
            .unwrap()
    }

    /// Runs the test in one write transaction on a new store that stays consistent.
    fn in_store(test: impl FnOnce(&Tx<'_>)) {
        let home = TestHome::new();
        with_tx(&home.open(), test);
        assert_store_consistent(home.home());
    }

    #[test]
    fn every_reason_posts_with_its_sign() {
        in_store(|tx| {
            let part = add_part(tx, "a");
            let project = add_project(tx, "lamp");
            let mut balance = 0;
            for (quantity, reason) in [
                (10, Purchase),
                (5, Import),
                (-4, Use),
                (3, Return),
                (-2, Broken),
                (-1, Lost),
                (7, Adjust),
                (-7, Adjust),
            ] {
                balance += quantity;
                let posted = post(tx, movement(part, quantity, reason, Some(project))).unwrap();
                assert_eq!((posted.quantity, posted.reason), (quantity, reason));
                assert_eq!(posted.balance_after, balance);
                assert_eq!(posted.seq, movement_count(tx));
                assert_eq!(writable_stock(tx, part).unwrap(), balance);
            }
        });
    }

    #[test]
    fn malformed_movements_are_invalid_input() {
        in_store(|tx| {
            let part = add_part(tx, "a");
            let project = add_project(tx, "lamp");
            let valid = movement(part, 1, Purchase, Some(project));
            let cost: Money = "0.5".parse().unwrap();
            let mut cases: Vec<(&str, Movement)> = [
                (0, Adjust),
                (0, Purchase),
                (-1, Purchase),
                (-1, Return),
                (-1, Import),
                (1, Use),
                (1, Broken),
                (1, Lost),
                (1_000_000_001, Purchase),
                (i64::MIN, Adjust),
            ]
            .into_iter()
            .map(|(quantity, reason)| ("quantity", movement(part, quantity, reason, Some(project))))
            .collect();
            cases.extend([
                ("project", movement(part, -1, Use, None)),
                ("project", movement(part, 1, Return, None)),
                (
                    "currency",
                    Movement {
                        unit_cost: Some(cost),
                        ..valid.clone()
                    },
                ),
                (
                    "unit_cost",
                    Movement {
                        currency: Some("USD".parse().unwrap()),
                        ..valid.clone()
                    },
                ),
                (
                    "note",
                    Movement {
                        note: "a".repeat(10_001),
                        ..valid
                    },
                ),
            ]);
            for (field, case) in cases {
                let error = post(tx, case.clone()).unwrap_err();
                assert_eq!(error.code(), ErrorCode::INVALID_INPUT, "{case:?}");
                assert_eq!(error.details()["field"], field, "{case:?}");
            }
            assert_eq!(movement_count(tx), 0);
        });
    }

    #[test]
    fn unknown_records_are_not_found() {
        in_store(|tx| {
            let part = add_part(tx, "a");
            let other_offer = add_offer(tx, add_part(tx, "b"), "LCSC", "1");
            let cases = [
                ("part", movement(tx.new_id(), 1, Adjust, None)),
                ("project", movement(part, 1, Purchase, Some(tx.new_id()))),
                (
                    "offer",
                    Movement {
                        offer_id: Some(tx.new_id()),
                        ..movement(part, 1, Purchase, None)
                    },
                ),
            ];
            for (kind, case) in cases {
                let error = post(tx, case).unwrap_err();
                assert_eq!(error.code(), ErrorCode::NOT_FOUND);
                assert_eq!(error.details()["kind"], kind);
            }
            let error = post(
                tx,
                Movement {
                    offer_id: Some(other_offer),
                    ..movement(part, 1, Purchase, None)
                },
            )
            .unwrap_err();
            assert_eq!(error.code(), ErrorCode::INVALID_INPUT);
            assert_eq!(error.details()["field"], "offer_id");
            assert_eq!(movement_count(tx), 0);
        });
    }

    #[test]
    fn a_purchase_keeps_its_offer_and_cost() {
        in_store(|tx| {
            let part = add_part(tx, "a");
            let purchase = Movement {
                offer_id: Some(add_offer(tx, part, "LCSC", "1")),
                unit_cost: Some("0.0021".parse().unwrap()),
                currency: Some("USD".parse().unwrap()),
                note: "n".to_owned(),
                ..movement(part, 5, Purchase, None)
            };
            let posted = post(tx, purchase).unwrap();
            let stored: (OfferId, i64, Currency, String) = tx
                .conn()
                .query_row(
                    "SELECT offer_id, unit_cost_micros, currency, note FROM stock_movements",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .unwrap();
            assert_eq!(
                stored,
                (
                    posted.offer_id.unwrap(),
                    2_100,
                    posted.currency.unwrap(),
                    posted.note
                )
            );
        });
    }

    #[test]
    fn archived_records_accept_nothing() {
        in_store(|tx| {
            let (open_part, closed_part) = (add_part(tx, "a"), add_part(tx, "b"));
            let project = add_project(tx, "lamp");
            tx.conn()
                .execute(
                    "UPDATE parts SET archived_at = created_at WHERE id = ?1",
                    [closed_part],
                )
                .unwrap();
            tx.conn()
                .execute("UPDATE projects SET status = 'archived'", [])
                .unwrap();
            for case in [
                movement(closed_part, 1, Adjust, None),
                movement(open_part, 1, Purchase, Some(project)),
            ] {
                let error = post(tx, case).unwrap_err();
                assert_eq!(error.code(), ErrorCode::CONFLICT);
                assert_eq!(error.details()["reason"], "archived");
            }
            assert_eq!(movement_count(tx), 0);
        });
    }

    #[test]
    fn a_shortfall_is_reported_and_changes_nothing() {
        in_store(|tx| {
            let part = add_part(tx, "a");
            post(tx, movement(part, 3, Adjust, None)).unwrap();
            let error = post(tx, movement(part, -5, Lost, None)).unwrap_err();
            assert_eq!(error.code(), error::INSUFFICIENT_STOCK);
            assert_eq!(
                error.details()["shortages"],
                json!([{"part_id": part, "requested": 5, "on_hand": 3, "shortage": 2}])
            );
            assert_eq!(writable_stock(tx, part).unwrap(), 3);
            assert_eq!(
                post(tx, movement(part, -3, Lost, None))
                    .unwrap()
                    .balance_after,
                0
            );
        });
    }

    #[test]
    fn a_balance_that_is_no_number_is_invalid_input() {
        let home = TestHome::new();
        let buhin = home.open();
        {
            // Dropped without a commit: no store has this stock.
            let scope = buhin
                .begin(TransactionBehavior::Immediate, "tester")
                .unwrap();
            let tx = scope.tx();
            let part = add_part(tx, "a");
            tx.conn()
                .execute("UPDATE parts SET on_hand = ?1", [i64::MAX])
                .unwrap();
            let error = post(tx, movement(part, 1, Adjust, None)).unwrap_err();
            assert_eq!(error.code(), ErrorCode::INVALID_INPUT);
            assert_eq!(error.details()["field"], "quantity");
            assert!(error.hint().unwrap().contains("record a smaller quantity"));
            assert_eq!(movement_count(tx), 0);
            assert_eq!(writable_stock(tx, part).unwrap(), i64::MAX);
        }
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_return_is_limited_to_the_net_use() {
        in_store(|tx| {
            let part = add_part(tx, "a");
            let (lamp, robot) = (add_project(tx, "lamp"), add_project(tx, "robot"));
            post(tx, movement(part, 20, Adjust, None)).unwrap();
            post(tx, movement(part, -5, Use, Some(lamp))).unwrap();
            post(tx, movement(part, -3, Use, Some(robot))).unwrap();
            // Damage and corrections noted for a project are not its use.
            post(tx, movement(part, -2, Broken, Some(lamp))).unwrap();
            post(tx, movement(part, 1, Adjust, Some(lamp))).unwrap();
            assert_eq!(net_use(tx, lamp, part).unwrap(), 5);
            assert_eq!(net_use(tx, lamp, add_part(tx, "b")).unwrap(), 0);

            post(tx, movement(part, 1, Return, Some(lamp))).unwrap();
            let error = post(tx, movement(part, 5, Return, Some(lamp))).unwrap_err();
            assert_eq!(error.code(), ErrorCode::CONFLICT);
            assert_eq!(error.details()["reason"], "return_exceeds_use");
            post(tx, movement(part, 4, Return, Some(lamp))).unwrap();
            assert_eq!(net_use(tx, lamp, part).unwrap(), 0);

            let allocated = allocations(tx, part).unwrap();
            assert_eq!(
                json!(allocated),
                json!([{"project_id": robot, "slug": "robot", "quantity": 3}])
            );
        });
    }
}

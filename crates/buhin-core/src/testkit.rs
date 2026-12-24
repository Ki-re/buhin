//! Support for tests: temporary stores and the consistency assertion.

use tempfile::TempDir;

use crate::buhin::Buhin;
use crate::home::Home;
use crate::op::CallMeta;
use crate::ops::store::{StoreCheck, StoreCheckInput};

/// A directory for a store, removed on drop.
#[derive(Debug)]
pub struct TestHome {
    home: Home,
    _dir: TempDir,
}

impl TestHome {
    /// An empty directory: the first `Buhin::open` creates the store.
    #[allow(
        clippy::new_without_default,
        reason = "creating a directory is no default"
    )]
    pub fn new() -> Self {
        let dir = TempDir::new().expect("a temporary directory");
        let home = Home::resolve(Some(dir.path().to_owned())).expect("a home");
        Self { home, _dir: dir }
    }

    /// The paths of the store.
    pub fn home(&self) -> &Home {
        &self.home
    }

    /// A handle on the store.
    pub fn open(&self) -> Buhin {
        Buhin::open(&self.home).expect("the store opens")
    }
}

/// Panics when `store_check` reports a violation.
#[track_caller]
pub fn assert_store_consistent(home: &Home) {
    let input = StoreCheckInput {
        verify_hashes: true,
    };
    let report = Buhin::open(home)
        .and_then(|buhin| buhin.run::<StoreCheck>(input, &CallMeta::default()))
        .expect("the store can be checked")
        .output;
    assert!(report.ok, "{:#?}", report.violations);
}

#[cfg(test)]
pub(crate) use rows::*;

/// Rows for unit tests, written below the operations.
#[cfg(test)]
mod rows {
    use rusqlite::{TransactionBehavior, params};

    use super::Buhin;
    use crate::id::{OfferId, PartId, ProjectId, SupplierId};
    use crate::model::MovementReason;
    use crate::normalize::{name_key, sku_key};
    use crate::op::Tx;
    use crate::store::ledger::Movement;
    use crate::store::parts::{NewPart, insert_part};
    use crate::store::search::reindex_part;

    /// Runs `test` in a write transaction and commits it.
    pub(crate) fn with_tx(buhin: &Buhin, test: impl FnOnce(&Tx<'_>)) {
        let transaction = buhin.store().begin(TransactionBehavior::Immediate).unwrap();
        test(&Tx::new(&transaction, buhin.env(), "tester"));
        transaction.commit().unwrap();
    }

    /// A part with nothing but a name.
    pub(crate) fn new_part(name: &str) -> NewPart {
        NewPart {
            name: name.to_owned(),
            category: "other".to_owned(),
            description: String::new(),
            manufacturer: None,
            mpn: None,
            package: None,
            stock_unit: "pcs".to_owned(),
            location: None,
            tags: Vec::new(),
            dimensions: Default::default(),
            extra: Default::default(),
            notes: String::new(),
        }
    }

    pub(crate) fn add(tx: &Tx<'_>, part: &NewPart) -> PartId {
        let id = tx.new_id();
        insert_part(tx, id, part).unwrap();
        reindex_part(tx, id).unwrap();
        id
    }

    pub(crate) fn add_part(tx: &Tx<'_>, name: &str) -> PartId {
        add(tx, &new_part(name))
    }

    pub(crate) fn add_param(tx: &Tx<'_>, part: PartId, key: &str, text: &str, num: Option<f64>) {
        tx.conn()
            .execute(
                "INSERT INTO part_params (part_id, key, text, num, unit) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![part, key, text, num, num.map(|_| "Ω")],
            )
            .unwrap();
        reindex_part(tx, part).unwrap();
    }

    /// A movement without offer, cost and note.
    pub(crate) fn movement(
        part_id: PartId,
        quantity: i64,
        reason: MovementReason,
        project_id: Option<ProjectId>,
    ) -> Movement {
        Movement {
            part_id,
            quantity,
            reason,
            project_id,
            offer_id: None,
            unit_cost: None,
            currency: None,
            note: String::new(),
        }
    }

    pub(crate) fn add_project(tx: &Tx<'_>, slug: &str) -> ProjectId {
        let id = tx.new_id();
        tx.conn()
            .execute(
                "INSERT INTO projects (id, slug, name, created_at, updated_at)
                 VALUES (?1, ?2, ?2, ?3, ?3)",
                params![id, slug, tx.now()],
            )
            .unwrap();
        id
    }

    /// An offer in USD without prices.
    pub(crate) fn add_offer(tx: &Tx<'_>, part: PartId, supplier: &str, sku: &str) -> OfferId {
        let new_supplier: SupplierId = tx.new_id();
        tx.conn()
            .execute(
                "INSERT INTO suppliers (id, name, name_key, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4) ON CONFLICT DO NOTHING",
                params![new_supplier, supplier, name_key(supplier), tx.now()],
            )
            .unwrap();
        let id = tx.new_id();
        tx.conn()
            .execute(
                "INSERT INTO offers (id, part_id, supplier_id, sku, sku_key, ident_key, currency,
                   created_at, updated_at)
                 SELECT ?1, ?2, id, ?3, ?4, 's:' || ?4, 'USD', ?5, ?5
                 FROM suppliers WHERE name_key = ?6",
                params![id, part, sku, sku_key(sku), tx.now(), name_key(supplier)],
            )
            .unwrap();
        reindex_part(tx, part).unwrap();
        id
    }
}

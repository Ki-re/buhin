//! The operations, one module per group.

use std::sync::LazyLock;

use crate::op::{Operation, Registry};

pub mod catalog;
pub mod offers;
pub mod parts;
pub mod projects;
pub mod stock;
pub mod store;

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
    Registry::new(vec![
        Operation::of::<catalog::CatalogDescribe>(),
        Operation::of::<parts::PartGet>(),
        Operation::of::<parts::PartCreate>(),
        Operation::of::<offers::SupplierList>(),
        Operation::of::<offers::OfferSet>(),
        Operation::of::<offers::OfferRemove>(),
        Operation::of::<stock::StockAdd>(),
        Operation::of::<stock::StockRemove>(),
        Operation::of::<projects::ProjectCreate>(),
        Operation::of::<store::StoreInfo>(),
        Operation::of::<store::StoreCheck>(),
    ])
});

pub(crate) fn registry() -> &'static Registry {
    &REGISTRY
}

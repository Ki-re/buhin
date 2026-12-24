//! The operations, one module per group.

use std::sync::LazyLock;

use crate::op::{Operation, Registry};

pub mod attachments;
pub mod catalog;
mod files;
pub mod parts;
pub mod projects;
pub mod stock;
pub mod store;

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
    Registry::new(vec![
        Operation::of::<catalog::CatalogDescribe>(),
        Operation::of::<parts::PartGet>(),
        Operation::of::<parts::PartCreate>(),
        Operation::of::<stock::StockAdd>(),
        Operation::of::<stock::StockRemove>(),
        Operation::of::<projects::ProjectCreate>(),
        Operation::of::<attachments::AttachmentAdd>(),
        Operation::of::<attachments::AttachmentExport>(),
        Operation::of::<attachments::AttachmentRemove>(),
        Operation::of::<store::StoreInfo>(),
        Operation::of::<store::StoreCheck>(),
    ])
});

pub(crate) fn registry() -> &'static Registry {
    &REGISTRY
}

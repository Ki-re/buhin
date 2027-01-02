//! The operations, one module per group.

use std::sync::LazyLock;

use crate::Env;
use crate::op::{Operation, Registry};

pub mod attachments;
pub mod bom;
pub mod catalog;
mod import;
pub mod offers;
pub mod package;
pub mod parts;
pub mod projects;
#[cfg(feature = "registry")]
pub mod registry;
pub mod stock;
pub mod store;

static REGISTRY: LazyLock<Registry<Env>> = LazyLock::new(|| {
    #[allow(unused_mut)]
    let mut operations = vec![
        Operation::of::<catalog::CatalogDescribe>(),
        Operation::of::<parts::PartSearch>(),
        Operation::of::<parts::PartGet>(),
        Operation::of::<parts::PartCreate>(),
        Operation::of::<parts::PartUpdate>(),
        Operation::of::<parts::PartArchive>(),
        Operation::of::<offers::SupplierList>(),
        Operation::of::<offers::OfferSet>(),
        Operation::of::<offers::OfferRemove>(),
        Operation::of::<stock::StockAdd>(),
        Operation::of::<stock::StockRemove>(),
        Operation::of::<stock::StockSet>(),
        Operation::of::<stock::StockLog>(),
        Operation::of::<projects::ProjectCreate>(),
        Operation::of::<projects::ProjectList>(),
        Operation::of::<projects::ProjectGet>(),
        Operation::of::<projects::ProjectUpdate>(),
        Operation::of::<attachments::AttachmentAdd>(),
        Operation::of::<attachments::AttachmentExport>(),
        Operation::of::<attachments::AttachmentRemove>(),
        Operation::of::<package::PackageExport>(),
        Operation::of::<package::PackageInspect>(),
        Operation::of::<package::PackageImport>(),
        Operation::of::<bom::BomSetLines>(),
        Operation::of::<bom::BomRemoveLines>(),
        Operation::of::<bom::BomGet>(),
        Operation::of::<bom::BomExport>(),
        Operation::of::<bom::BomAllocate>(),
        Operation::of::<store::StoreInfo>(),
        Operation::of::<store::StoreCheck>(),
    ];
    #[cfg(feature = "registry")]
    {
        operations.extend([
            Operation::of::<registry::RegistryList>(),
            Operation::of::<registry::RegistrySet>(),
            Operation::of::<registry::RegistryRemove>(),
            Operation::of::<registry::RegistrySearch>(),
            Operation::of::<registry::RegistryPull>(),
            Operation::of::<registry::RegistryPush>(),
        ]);
    }
    Registry::new(operations)
});

/// Every operation, with its schemas.
pub fn registry() -> &'static Registry<Env> {
    &REGISTRY
}

/// How many items a list returns when `limit` is absent.
fn default_limit() -> u32 {
    50
}

#[cfg(test)]
mod tests {
    use super::registry;

    #[test]
    fn every_output_can_be_read_back() {
        for operation in registry().iter() {
            let name = operation.name;
            assert_eq!(operation.unreadable_outputs, [""; 0], "{name}");
        }
    }
}

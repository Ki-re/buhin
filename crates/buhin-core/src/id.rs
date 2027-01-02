//! Typed ids. Each is a UUID, version 7 when Buhin creates it.

dodai::ids! {
    /// Identifies a part.
    PartId = "part_id";
    /// Identifies an offer.
    OfferId = "offer_id";
    /// Identifies a supplier.
    SupplierId = "supplier_id";
    /// Identifies a project.
    ProjectId = "project_id";
    /// Identifies an attachment.
    AttachmentId = "attachment_id";
    /// Identifies a stock movement.
    MovementId = "movement_id";
}

//! Bringing a package into the store (docs/FORMAT.md, "Import semantics").

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::{io, thread};

use super::files;
use super::package::{
    ConflictingPart, ImportAction, ImportReason, LocalPart, OnConflict, PackageImportInput,
    PackageImportOutput, SkippedPart, StockMode,
};
use super::parts::{MAX_CANDIDATES, descriptive_fields};
use crate::error::{Error, ErrorCode, Result};
use crate::id::{AttachmentId, OfferId, PartId};
use crate::model::{Attachment, MovementReason, Offer, ParamValue, Part};
use crate::normalize::{name_key, offer_key};
use crate::op::{Env, Tx};
use crate::package::listing::{read_params, to_part};
use crate::package::{ManifestPart, ManifestStock, Package};
use crate::store::attachments::{self, NewAttachment};
use crate::store::ledger::{self, Movement};
use crate::store::offers::{NewOffer, NewPrice, set_offer_as};
use crate::store::parts::{
    DuplicateKeys, NewPart, find_duplicates, find_hard_duplicate, identity_value, insert_part,
    load_part, update_part, write_params,
};
use crate::store::search::reindex_part;
use crate::validate;

/// Options shared by `package_inspect`, `package_import`, and `registry_pull`.
#[derive(Debug, Clone, Copy)]
pub(super) struct ImportOptions {
    pub(super) on_conflict: OnConflict,
    pub(super) allow_duplicates: bool,
    pub(super) stock: StockMode,
}

impl From<&PackageImportInput> for ImportOptions {
    fn from(input: &PackageImportInput) -> Self {
        Self {
            on_conflict: input.on_conflict,
            allow_duplicates: input.allow_duplicates,
            stock: input.stock,
        }
    }
}

/// A package in which everything has been checked.
pub struct Opened {
    pub(super) package: Package<File>,
    /// The parameters of each part as the store keeps them. They are read before the
    /// transaction, because reading them can take long.
    params: Vec<BTreeMap<String, ParamValue>>,
}

/// Checked parts whose blobs have already been copied into the store, with no open file handle.
pub struct PreparedImport {
    parts: Vec<ManifestPart>,
    params: Vec<BTreeMap<String, ParamValue>>,
    warnings: Vec<String>,
}

impl Opened {
    /// Retains only the parts listed in `part_ids` (in package order). Fails with `not_found`
    /// for `part` if any requested id is absent from the package.
    #[cfg(feature = "registry")]
    pub(super) fn retain_parts(&mut self, part_ids: &[PartId]) -> Result<()> {
        let present: HashSet<PartId> = self
            .package
            .manifest
            .parts
            .iter()
            .map(|part| part.id)
            .collect();
        for id in part_ids {
            if !present.contains(id) {
                return Err(Error::not_found("part", id.to_string()));
            }
        }
        let wanted: HashSet<PartId> = part_ids.iter().copied().collect();
        let mut kept_parts = Vec::with_capacity(wanted.len());
        let mut kept_params = Vec::with_capacity(wanted.len());
        for (part, params) in self
            .package
            .manifest
            .parts
            .drain(..)
            .zip(self.params.drain(..))
        {
            if wanted.contains(&part.id) {
                kept_parts.push(part);
                kept_params.push(params);
            }
        }
        self.package.manifest.parts = kept_parts;
        self.params = kept_params;
        Ok(())
    }

    /// Stores the blobs of all remaining parts and drops the underlying archive file handle.
    pub(super) fn into_prepared(mut self, env: &Env) -> Result<PreparedImport> {
        store_blobs(env, &mut self.package)?;
        Ok(PreparedImport {
            parts: self.package.manifest.parts,
            params: self.params,
            warnings: self.package.warnings,
        })
    }
}

/// Opens a package file at `path` and checks everything in it. Stores nothing.
pub(super) fn open(env: &Env, path: &str) -> Result<Opened> {
    // The limits of the format are on what the file contains.
    let file = files::open_source(env.home(), "path", path, |_, _| Ok(()))?;
    open_file(file)
}

/// Opens an already-readable package `file` and checks everything in it. Stores nothing.
pub(super) fn open_file(file: File) -> Result<Opened> {
    let mut package = Package::open(file)?;
    let mut params = Vec::new();
    for (index, part) in package.manifest.parts.iter().enumerate() {
        let (values, warning) = read_params(part, &format!("/parts/{index}"))?;
        params.push(values);
        package.warnings.extend(warning);
    }
    for sha256 in hashes(&package) {
        package.blobs.copy(&sha256, &mut io::sink())?;
    }
    Ok(Opened { package, params })
}

/// Copies every content that `open` has checked into the blob store.
pub(super) fn store_blobs(env: &Env, package: &mut Package<File>) -> Result<()> {
    let failed = |error: io::Error| Error::io(format!("cannot copy an attachment: {error}"));
    for sha256 in hashes(package) {
        // The package gives a content by writing it, and the store takes one by reading it.
        let (reader, mut writer) = io::pipe().map_err(failed)?;
        let blobs = &mut package.blobs;
        let (stored, copied) = thread::scope(|scope| {
            let copying = scope.spawn(|| {
                let copied = blobs.copy(&sha256, &mut writer);
                // The reader waits for more until the writer is closed.
                drop(writer);
                copied
            });
            let stored = env.blobs().put(reader, "path");
            let died = |_| Err(Error::internal("copying an attachment failed"));
            (stored, copying.join().unwrap_or_else(died))
        });
        // First, because the copy then fails too, for the only reason that nobody reads it.
        stored?;
        copied?;
    }
    Ok(())
}

/// The distinct contents of the package.
fn hashes(package: &Package<File>) -> BTreeSet<String> {
    let parts = package.manifest.parts.iter();
    parts
        .flat_map(|part| &part.attachments)
        .map(|attachment| attachment.sha256.clone())
        .collect()
}

fn new_offer(offer: &Offer) -> NewOffer {
    let prices = offer.prices.iter().map(|price| NewPrice {
        min_qty: price.min_qty,
        pack_price: price.pack_price,
    });
    NewOffer {
        supplier: offer.supplier.clone(),
        sku: offer.sku.clone(),
        url: offer.url.clone(),
        currency: offer.currency.clone(),
        pack_qty: offer.pack_qty,
        moq: offer.moq,
        prices: prices.collect(),
        notes: offer.notes.clone(),
        checked_at: offer.checked_at,
    }
}

/// What an import does with one part.
pub(super) struct Planned {
    pub(super) action: ImportAction,
    /// The only stored part with its id or its hard key. There is one when the action is `skip`
    /// or `replace`.
    pub(super) target: Option<PartId>,
    /// The stored parts it matches; at most `MAX_CANDIDATES` when they are only similar.
    pub(super) local: Vec<LocalPart>,
    pub(super) reason: Option<ImportReason>,
}

/// The stored parts that an incoming one matches.
struct Matches {
    /// Those with its id or its hard key, each with what forbids to replace it.
    targets: Vec<(LocalPart, Option<ImportReason>)>,
    /// At most `MAX_CANDIDATES` that share only a soft key; not looked up when nothing depends on
    /// them.
    similar: Vec<LocalPart>,
}

/// Decides for every part, in the order of the package and from the store as it is now.
pub(super) fn plan(
    tx: &Tx<'_>,
    Opened { package, params }: &Opened,
    options: ImportOptions,
) -> Result<Vec<Planned>> {
    plan_parts(tx, &package.manifest.parts, params, options)
}

fn plan_parts(
    tx: &Tx<'_>,
    parts: &[ManifestPart],
    params: &[BTreeMap<String, ParamValue>],
    options: ImportOptions,
) -> Result<Vec<Planned>> {
    let mut all = Vec::new();
    let mut claims: HashMap<PartId, u32> = HashMap::new();
    // A stranger decides how many parts of a package match one stored part.
    let mut loaded = HashMap::new();
    for (part, params) in parts.iter().zip(params) {
        let part = to_part(part, params, tx.now())?;
        let matches = find_matches(tx, &part, options, &mut loaded)?;
        for (target, _) in &matches.targets {
            *claims.entry(target.part_id).or_default() += 1;
        }
        all.push(matches);
    }
    let is_shared = |target: &LocalPart| claims.get(&target.part_id) > Some(&1);
    Ok(all
        .into_iter()
        .map(|matches| decide(matches, is_shared, options))
        .collect())
}

/// The stored part without its `extra`; reads it from the store only the first time. A stranger
/// decides how many are kept, and a parsed `extra` takes many times the memory of its text.
fn stored_part<'a>(
    tx: &Tx<'_>,
    id: PartId,
    loaded: &'a mut HashMap<PartId, Part>,
) -> Result<&'a Part> {
    Ok(match loaded.entry(id) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => entry.insert(Part {
            extra: serde_json::Map::new(),
            ..load_part(tx, id)?
        }),
    })
}

fn find_matches(
    tx: &Tx<'_>,
    part: &Part,
    options: ImportOptions,
    loaded: &mut HashMap<PartId, Part>,
) -> Result<Matches> {
    let keys = descriptive_fields(part).keys();
    let hard = find_hard_duplicate(tx, &keys)?;
    let mut matches = Matches {
        targets: Vec::new(),
        similar: Vec::new(),
    };
    for id in [part.id]
        .into_iter()
        .chain(hard.filter(|id| *id != part.id))
    {
        match stored_part(tx, id, loaded) {
            Ok(stored) => matches
                .targets
                .push((local_part(stored), refusal(part, stored))),
            Err(error) if error.code() == ErrorCode::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if matches.targets.is_empty() && !options.allow_duplicates {
        let keys = DuplicateKeys {
            identity: identity_value(&part.category, &part.params),
            offers: part.offers.iter().map(|o| new_offer(o).keys()).collect(),
            ..keys
        };
        // Whoever writes a package decides how many parts look alike.
        let similar = find_duplicates(tx, &keys, Some(MAX_CANDIDATES))?;
        // One part can share several keys; its entries are neighbours.
        let mut ids: Vec<PartId> = similar.into_iter().map(|(id, _)| id).collect();
        ids.dedup();
        for id in ids {
            matches
                .similar
                .push(local_part(stored_part(tx, id, loaded)?));
        }
    }
    Ok(matches)
}

fn local_part(part: &Part) -> LocalPart {
    LocalPart {
        part_id: part.id,
        name: part.name.clone(),
    }
}

/// Why the stored part cannot be replaced, if so.
fn refusal(incoming: &Part, stored: &Part) -> Option<ImportReason> {
    let added_offers = match_offers(&incoming.offers, &stored.offers)
        .iter()
        .filter(|id| id.is_none())
        .count();
    let added_files = incoming
        .attachments
        .iter()
        .filter(|file| same_name(file, &stored.attachments).is_none())
        .count();
    if stored.archived {
        Some(ImportReason::Archived)
    } else if stored.stock_unit != incoming.stock_unit {
        Some(ImportReason::StockUnit)
    } else if validate::offer_count("offers", stored.offers.len() + added_offers).is_err() {
        Some(ImportReason::OfferLimit)
    } else if validate::attachment_count("attachments", stored.attachments.len() + added_files)
        .is_err()
    {
        Some(ImportReason::AttachmentLimit)
    } else {
        None
    }
}

/// The four cases of FORMAT.md.
fn decide(
    Matches { targets, similar }: Matches,
    is_shared: impl Fn(&LocalPart) -> bool,
    options: ImportOptions,
) -> Planned {
    use ImportAction::{Conflict, Create, Replace, Skip};

    let (action, reason) = match targets.as_slice() {
        [] if similar.is_empty() => (Create, None),
        [] => (Conflict, Some(ImportReason::Similar)),
        [(target, _)] if is_shared(target) => (Conflict, Some(ImportReason::SharedTarget)),
        [(_, refusal)] => match (options.on_conflict, refusal) {
            (OnConflict::Skip, _) => (Skip, Some(ImportReason::Exists)),
            (OnConflict::Replace, None) => (Replace, None),
            (OnConflict::Replace, Some(refusal)) => (Conflict, Some(*refusal)),
        },
        _ => (Conflict, Some(ImportReason::SeveralTargets)),
    };
    let target = match targets.as_slice() {
        [(target, _)] => Some(target.part_id),
        _ => None,
    };
    let targets = targets.into_iter().map(|(target, _)| target);
    Planned {
        action,
        target,
        local: targets.chain(similar).collect(),
        reason,
    }
}

/// The stored offer that each incoming one updates; `None` for one that is added.
fn match_offers(incoming: &[Offer], stored: &[Offer]) -> Vec<Option<OfferId>> {
    let identity = |offer: &Offer| {
        let key = offer_key(offer.sku.as_deref(), offer.url.as_deref());
        (name_key(&offer.supplier), key)
    };
    // Every identity goes first: an incoming offer can have the id of a stored one that is the
    // same listing as another incoming offer.
    let mut free: HashMap<_, _> = stored.iter().map(|o| (identity(o), o.id)).collect();
    let mut matched: Vec<_> = incoming.iter().map(|o| free.remove(&identity(o))).collect();
    let mut free: HashSet<OfferId> = free.into_values().collect();
    for (offer, matched) in incoming.iter().zip(&mut matched) {
        if matched.is_none() && free.remove(&offer.id) {
            *matched = Some(offer.id);
        }
    }
    matched
}

/// The stored file that an incoming one replaces. Compares like the unique index of the store.
fn same_name(file: &Attachment, stored: &[Attachment]) -> Option<AttachmentId> {
    let is_same = |other: &&Attachment| other.filename.eq_ignore_ascii_case(&file.filename);
    stored.iter().find(is_same).map(|other| other.id)
}

/// Decides for every part and does it.
pub(super) fn import(
    tx: &Tx<'_>,
    prepared: &PreparedImport,
    options: ImportOptions,
) -> Result<PackageImportOutput> {
    let planned = plan_parts(tx, &prepared.parts, &prepared.params, options)?;
    let mut output = PackageImportOutput {
        warnings: prepared.warnings.clone(),
        ..PackageImportOutput::default()
    };
    let given = prepared.parts.iter().zip(&prepared.params);
    for ((given, params), planned) in given.zip(planned) {
        let name = given.name.clone();
        let target = || {
            let missing = || Error::internal("a stored part was matched and is not known");
            planned.target.ok_or_else(missing)
        };
        let unexplained = || Error::internal("a part is not imported for no reason");
        match planned.action {
            ImportAction::Create => {
                let part = to_part(given, params, tx.now())?;
                let is_applied = options.stock == StockMode::Apply;
                create(tx, &part, given.stock.as_ref().filter(|_| is_applied))?;
                let part_id = part.id;
                output.created.push(LocalPart { part_id, name });
            }
            ImportAction::Replace => {
                let part_id = target()?;
                replace(tx, &to_part(given, params, tx.now())?, part_id)?;
                output.replaced.push(LocalPart { part_id, name });
            }
            ImportAction::Skip => output.skipped.push(SkippedPart {
                part_id: target()?,
                name,
                reason: planned.reason.ok_or_else(unexplained)?,
            }),
            ImportAction::Conflict => output.conflicts.push(ConflictingPart {
                part_id: planned.target,
                name,
                reason: planned.reason.ok_or_else(unexplained)?,
                local: planned.local,
            }),
        }
    }
    Ok(output)
}

fn create(tx: &Tx<'_>, part: &Part, stock: Option<&ManifestStock>) -> Result<()> {
    let fields = NewPart {
        location: stock.and_then(|stock| stock.location.clone()),
        ..descriptive_fields(part)
    };
    insert_part(tx, part.id, &fields)?;
    write_params(tx, part.id, &part.params)?;
    for offer in &part.offers {
        set_offer_as(tx, part.id, None, offer.id, &new_offer(offer))?;
    }
    for file in &part.attachments {
        attachments::insert(tx, file.id, new_attachment(part.id, file))?;
    }
    if let Some(stock) = stock.filter(|stock| stock.on_hand > 0) {
        ledger::post(
            tx,
            Movement {
                part_id: part.id,
                quantity: stock.on_hand,
                reason: MovementReason::Import,
                project_id: None,
                offer_id: None,
                unit_cost: None,
                currency: None,
                note: String::new(),
            },
        )?;
    }
    reindex_part(tx, part.id)
}

/// Gives the stored part `id` what the package says about `part`.
fn replace(tx: &Tx<'_>, part: &Part, id: PartId) -> Result<()> {
    let stored = load_part(tx, id)?;
    let before = descriptive_fields(&stored);
    let fields = NewPart {
        location: stored.location.clone(),
        ..descriptive_fields(part)
    };
    // A call that changes nothing keeps the revision.
    if fields != before || part.params != stored.params {
        update_part(tx, id, &fields)?;
        write_params(tx, id, &part.params)?;
    }
    let matched = match_offers(&part.offers, &stored.offers);
    for (offer, matched) in part.offers.iter().zip(matched) {
        set_offer_as(tx, id, matched, offer.id, &new_offer(offer))?;
    }
    for file in &part.attachments {
        let new = new_attachment(id, file);
        match same_name(file, &stored.attachments) {
            Some(existing) => attachments::replace(tx, existing, new)?,
            None => {
                attachments::insert(tx, file.id, new)?;
            }
        }
    }
    reindex_part(tx, id)
}

fn new_attachment(part_id: PartId, file: &Attachment) -> NewAttachment {
    NewAttachment {
        part_id,
        sha256: file.sha256.clone(),
        size: file.size,
        filename: file.filename.clone(),
        kind: file.kind,
        media_type: file.media_type.clone(),
        notes: file.notes.clone(),
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::StatementStatus;
    use serde_json::json;

    use super::*;
    use crate::op::CallMeta;
    use crate::package::ManifestPart;
    use crate::store::parts::summary;
    use crate::store::search::body;
    use crate::testkit::{TestHome, add_part, assert_store_consistent, with_tx};

    #[test]
    fn a_prepared_part_shows_what_the_store_then_holds() {
        let (from, to) = (TestHome::new(), TestHome::new());
        let part = json!({
            "name": "4k7", "category": "resistor", "description": "d", "manufacturer": "Yageo",
            "mpn": "RC-1", "package": "0805", "tags": ["smd"], "notes": "n", "location": "A3",
            "params": {"R": "4k7", "gain": 100, "colour": "blue"}, "initial_stock": 3,
            "dimensions": {"length_mm": 2},
            "offers": [
                {
                    "supplier": "LCSC", "sku": "C1", "currency": "USD", "pack_qty": 3,
                    "prices": [
                        {"min_qty": 3, "pack_price": "1"}, {"min_qty": 9, "pack_price": "0.5"},
                    ],
                },
                {"supplier": "Mouser", "currency": "EUR"},
            ],
            "idempotency_key": "k",
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.buhin");
        let sender = from.open();
        let created = sender.call("part_create", part, &CallMeta::default());
        let file = dir.path().join("a.step");
        std::fs::write(&file, "step").unwrap();
        let add = json!({"part_id": created.unwrap()["part"]["id"], "path": file});
        sender
            .call("attachment_add", add, &CallMeta::default())
            .unwrap();
        let export = json!({"all": true, "dest": path});
        sender
            .call("package_export", export, &CallMeta::default())
            .unwrap();

        let receiver = to.open();
        let mut opened = open(receiver.env(), path.to_str().unwrap()).unwrap();
        let part = &mut opened.package.manifest.parts[0];
        // The transaction must not read them again.
        part.params.clear();
        // Another writer may use another order.
        part.offers.reverse();
        for offer in &mut part.offers {
            offer.prices.reverse();
        }
        let prepared = opened.into_prepared(receiver.env()).unwrap();
        let options: PackageImportInput = serde_json::from_value(json!({"path": path})).unwrap();
        with_tx(&receiver, |tx| {
            import(tx, &prepared, ImportOptions::from(&options)).unwrap();
            let given = &prepared.parts[0];
            let expected = to_part(given, &prepared.params[0], tx.now()).unwrap();
            assert_eq!(expected.params.len(), 3);
            let stored = load_part(tx, given.id).unwrap();
            assert_eq!(body(&expected), body(&stored));
            assert_eq!(expected, stored);
            assert_eq!(summary(expected), summary(stored));
        });
        assert_store_consistent(from.home());
        assert_store_consistent(to.home());
    }

    #[test]
    fn a_plan_loads_each_stored_part_once() {
        const STORED: i32 = 3;
        let home = TestHome::new();
        let buhin = home.open();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.buhin");
        let mut ids = Vec::new();
        for number in 0..STORED {
            let part = json!({
                "name": "lamp", "category": "other", "manufacturer": "m",
                "mpn": format!("L{number}"), "allow_duplicate": true,
            });
            let meta = CallMeta {
                idempotency_key: Some(number.to_string()),
                ..CallMeta::default()
            };
            let output = buhin.call("part_create", part, &meta).unwrap();
            ids.push(output["part"]["id"].clone());
        }
        let export = json!({"all": true, "dest": path});
        buhin
            .call("package_export", export, &CallMeta::default())
            .unwrap();
        let mut opened = open(buhin.env(), path.to_str().unwrap()).unwrap();
        let options: PackageImportInput = serde_json::from_value(json!({"path": path})).unwrap();
        let given = opened.package.manifest.parts.clone();

        with_tx(&buhin, |tx| {
            let new = |part: &ManifestPart| ManifestPart {
                id: tx.new_id(),
                ..part.clone()
            };
            let without_mpn = |part: &ManifestPart| ManifestPart {
                mpn: None,
                ..part.clone()
            };
            // Similar to every stored part, by the name.
            let similar = given.iter().map(|part| new(&without_mpn(part)));
            // A target of two parts, one by the id and one by the hard key: the most there can be.
            let by_id = given.iter().map(&without_mpn);
            let by_hard_key = given.iter().map(&new);
            opened.package.manifest.parts = similar.chain(by_id).chain(by_hard_key).collect();
            opened.params = vec![BTreeMap::new(); opened.package.manifest.parts.len()];

            // A lookup of an id that no stored part has does not come this far.
            let loads = || {
                let statement = tx
                    .conn()
                    .prepare_cached(
                        "SELECT * FROM attachments WHERE part_id = ?1 ORDER BY created_at, id",
                    )
                    .unwrap();
                statement.reset_status(StatementStatus::Run)
            };
            loads();
            let planned = plan(tx, &opened, ImportOptions::from(&options)).unwrap();
            assert_eq!(loads(), STORED);
            let reasons: Vec<_> = planned.iter().map(|part| part.reason).collect();
            let expected = [
                [Some(ImportReason::Similar); STORED as usize],
                [Some(ImportReason::SharedTarget); STORED as usize],
                [Some(ImportReason::SharedTarget); STORED as usize],
            ];
            assert_eq!(reasons, expected.concat());
            assert_eq!(planned[0].local.len(), ids.len());
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_plan_keeps_a_stored_part_without_its_extra() {
        let home = TestHome::new();
        let buhin = home.open();
        let part = json!({"name": "lamp", "category": "other", "extra": {"a": [{"b": 1}]}});
        let meta = CallMeta {
            idempotency_key: Some("k".to_owned()),
            ..CallMeta::default()
        };
        let output = buhin.call("part_create", part, &meta).unwrap();
        let id = serde_json::from_value(output["part"]["id"].clone()).unwrap();
        with_tx(&buhin, |tx| {
            let mut loaded = HashMap::new();
            stored_part(tx, id, &mut loaded).unwrap();
            let mut expected = load_part(tx, id).unwrap();
            assert!(!expected.extra.is_empty());
            expected.extra.clear();
            assert_eq!(loaded, HashMap::from([(id, expected)]));
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_content_that_changed_since_it_was_checked_is_an_error() {
        let home = TestHome::new();
        let buhin = home.open();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.buhin");
        // Longer than a pipe holds, so that both sides have to work at the same time.
        let content: Vec<u8> = (0..300_000_u32)
            .map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let file = dir.path().join("a.bin");
        std::fs::write(&file, &content).unwrap();
        let mut part = String::new();
        with_tx(&buhin, |tx| part = add_part(tx, "a").to_string());
        for (op, input) in [
            ("attachment_add", json!({"part_id": part, "path": file})),
            ("package_export", json!({"all": true, "dest": path})),
        ] {
            buhin.call(op, input, &CallMeta::default()).unwrap();
        }

        let mut package = open(buhin.env(), path.to_str().unwrap()).unwrap().package;
        store_blobs(buhin.env(), &mut package).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        let error = store_blobs(buhin.env(), &mut package).unwrap_err();
        assert_eq!(error.code(), ErrorCode::PackageInvalid);
        assert_store_consistent(home.home());
    }
}

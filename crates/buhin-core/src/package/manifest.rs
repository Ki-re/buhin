//! The manifest: its types and every rule that needs no archive.

use std::collections::{BTreeMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};

use super::json::Json;
use crate::catalog;
use crate::error::{Error, Result};
use crate::id::{AttachmentId, OfferId, PartId};
use crate::model::{AttachmentKind, Dimensions, MountingHole};
use crate::money::{Currency, Money};
use crate::normalize::{mfr_key, mpn_key, name_key, offer_key, safe_filename};
use crate::time::Timestamp;
use crate::validate;

/// The value of `format`.
pub const FORMAT: &str = "buhin-package";
/// The version of the format that is written, and the newest one that is read.
pub const VERSION: u32 = 1;

/// The most parts a package can have.
pub(super) const MAX_PARTS: usize = 10_000;
const MAX_BLOB_BYTES: u64 = 2 * 1024 * 1024 * 1024;

// What a value has to be. An error gives this text and nothing of the value itself.
const TEXT: &str = "must be text";
const WHOLE_NUMBER: &str = "must be a whole number, not negative and not too large";
const NUMBER: &str = "must be a finite number, zero or more";
const ID: &str = "must be a UUID in lowercase with hyphens";
const TIME: &str = "must be an RFC 3339 date and time such as 2026-12-24T10:00:00.000Z";
const CURRENCY: &str = "must be three capital letters such as USD";
const AMOUNT: &str = "must be an amount such as \"0.0021\": from 0 to 1000000000, with at most six digits after the decimal point";
const EXTRA: &str =
    "must be a JSON object of valid text and numbers in range, nested at most 32 levels deep";

/// The contents of `manifest.json`. To read one, open the package.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Manifest {
    /// Always [`FORMAT`].
    pub format: String,
    /// Always [`VERSION`].
    pub version: u32,
    /// What the package says about itself.
    pub package: PackageInfo,
    /// The parts.
    pub parts: Vec<ManifestPart>,
}

/// What a package says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PackageInfo {
    /// A UUID.
    pub id: String,
    /// What the package is called.
    pub name: String,
    /// What it contains.
    pub description: String,
    /// Who made it; empty unless the exporter was told.
    pub author: String,
    /// When it was made.
    pub created_at: Timestamp,
    /// The program that made it.
    pub generator: String,
}

/// A part in a package.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManifestPart {
    /// The same on every machine.
    pub id: PartId,
    /// What the part is called.
    pub name: String,
    /// A category of the catalog.
    pub category: String,
    /// What the part is.
    pub description: String,
    /// Who makes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    /// Manufacturer part number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mpn: Option<String>,
    /// Case or package such as `0805`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// The unit stock is counted in.
    pub stock_unit: String,
    /// Free labels.
    pub tags: Vec<String>,
    /// Its size.
    pub dimensions: Dimensions,
    /// Canonical text by parameter key.
    pub params: BTreeMap<String, String>,
    /// Free-form data.
    pub extra: Extra,
    /// Remarks.
    pub notes: String,
    /// What suppliers ask for it.
    pub offers: Vec<ManifestOffer>,
    /// Its files.
    pub attachments: Vec<ManifestAttachment>,
    /// Present only when the package was exported with stock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stock: Option<ManifestStock>,
}

/// The free-form data of a part, kept as the text of a JSON object.
///
/// Parsed, a few bytes can take hundreds, and a package can have ten thousand parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extra(String);

impl Extra {
    /// The compact JSON text of the object.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the object has no entries.
    pub fn is_empty(&self) -> bool {
        self.0 == "{}"
    }
}

impl From<Map<String, Value>> for Extra {
    fn from(extra: Map<String, Value>) -> Self {
        Self(Value::Object(extra).to_string())
    }
}

impl Serialize for Extra {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde_json::from_str::<Value>(&self.0)
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
}

/// An offer in a package; it is never a retired one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestOffer {
    /// The offer.
    pub id: OfferId,
    /// The name of the supplier.
    pub supplier: String,
    /// The supplier's order number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    /// The listing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The currency of the prices.
    pub currency: Currency,
    /// Stock units in one pack.
    pub pack_qty: i64,
    /// Minimum order quantity in stock units.
    pub moq: i64,
    /// Price breaks.
    pub prices: Vec<ManifestPrice>,
    /// Remarks.
    pub notes: String,
    /// When the price was last checked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<Timestamp>,
}

/// A price break in a package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestPrice {
    /// The smallest order in stock units that gets this price.
    pub min_qty: i64,
    /// The price of one pack.
    pub pack_price: Money,
}

/// An attachment in a package; its content is the blob named by its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestAttachment {
    /// The attachment.
    pub id: AttachmentId,
    /// What the file is.
    pub kind: AttachmentKind,
    /// The name of the file.
    pub filename: String,
    /// Media type such as `model/step`.
    pub media_type: String,
    /// Bytes.
    pub size: u64,
    /// The SHA-256 of the content in lowercase hexadecimal.
    pub sha256: String,
    /// Remarks.
    pub notes: String,
}

/// The stock the exporter had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestStock {
    /// Stock on hand.
    pub on_hand: i64,
    /// Where it is stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

/// What a sender should look at before sharing: free text and URLs that may say too much.
pub fn privacy_warnings(manifest: &Manifest) -> Vec<String> {
    let parts = &manifest.parts;
    let with_text = parts
        .iter()
        .filter(|part| {
            let offers = part.offers.iter().map(|offer| &offer.notes);
            let attachments = part.attachments.iter().map(|file| &file.notes);
            let mut notes = offers
                .chain(attachments)
                .chain([&part.notes, &part.dimensions.notes]);
            !part.extra.is_empty() || notes.any(|notes| !notes.is_empty())
        })
        .count();
    let with_query = parts
        .iter()
        .flat_map(|part| &part.offers)
        .filter_map(|offer| offer.url.as_deref())
        .filter(|url| url.split('#').next().is_some_and(|url| url.contains('?')))
        .count();
    let mut warnings = Vec::new();
    if with_text > 0 {
        warnings.push(format!(
            "{with_text} of the parts have notes or extra data; check them before sharing the package"
        ));
    }
    if with_query > 0 {
        warnings.push(format!(
            "{with_query} of the listing URLs have a query string, which can identify you; check them before sharing the package"
        ));
    }
    warnings
}

/// A valid manifest and what was found while reading it.
#[derive(Debug)]
pub(super) struct Parsed {
    pub(super) manifest: Manifest,
    /// The distinct blobs by hash.
    pub(super) blobs: BTreeMap<String, BlobRef>,
    pub(super) warnings: Vec<String>,
}

/// A blob that at least one attachment refers to.
#[derive(Debug)]
pub(super) struct BlobRef {
    pub(super) size: u64,
    /// The JSON pointer of the first attachment that refers to it.
    pub(super) pointer: String,
}

/// Reads and validates `manifest.json`. Every error is `package_invalid` with a pointer.
pub(super) fn parse(bytes: &[u8], max_parts: usize) -> Result<Parsed> {
    let document = Json::document(bytes)?;
    let [format, version, package, parts] =
        document.fields(["format", "version", "package", "parts"])?;
    // Before anything else is looked at: another version can look different everywhere.
    if format.parse::<String>(TEXT)? != FORMAT {
        return Err(format.invalid("must be \"buhin-package\""));
    }
    match version.parse::<u64>(WHOLE_NUMBER)? {
        1 => {}
        0 => return Err(version.invalid("must be 1")),
        _ => {
            return Err(version
                .invalid("is newer than this version of Buhin can read")
                .with_hint("Upgrade Buhin, then open the package again."));
        }
    }

    let mut parser = Parser::default();
    let package = package_info(&package)?;
    parts.require()?;
    limit_parts(&parts, max_parts)?;
    let parts = parts.list(|_, _| Ok(()), |part| parser.part(part))?;
    Ok(Parsed {
        manifest: Manifest {
            format: FORMAT.to_owned(),
            version: VERSION,
            package,
            parts,
        },
        blobs: parser.blobs,
        warnings: parser.warnings,
    })
}

/// What has to be unique in the whole package, and what is collected from all of it.
#[derive(Default)]
struct Parser {
    part_ids: HashSet<PartId>,
    offer_ids: HashSet<OfferId>,
    attachment_ids: HashSet<AttachmentId>,
    part_numbers: HashSet<(String, String)>,
    blobs: BTreeMap<String, BlobRef>,
    blob_bytes: u64,
    warnings: Vec<String>,
}

impl Parser {
    fn part(&mut self, json: &Json) -> Result<ManifestPart> {
        let [
            id,
            name,
            category,
            description,
            manufacturer,
            mpn,
            package,
            stock_unit,
            tags,
            dimensions,
            params,
            extra,
            notes,
            offers,
            attachments,
            stock,
        ] = json.fields([
            "id",
            "name",
            "category",
            "description",
            "manufacturer",
            "mpn",
            "package",
            "stock_unit",
            "tags",
            "dimensions",
            "params",
            "extra",
            "notes",
            "offers",
            "attachments",
            "stock",
        ])?;

        let part_id = id.parse(ID)?;
        unique(&id, self.part_ids.insert(part_id), "part id")?;

        let mut category_id: String = category.parse(TEXT)?;
        if catalog::find_category(&category_id).is_none() {
            category_id = "other".to_owned();
            self.warn(&category, "is not a known category and became `other`");
        }
        let unit: String = stock_unit.parse(TEXT)?;
        if !catalog::is_stock_unit(&unit) {
            let units = catalog::STOCK_UNITS.join(", ");
            return Err(stock_unit.invalid(&format!("must be one of {units}")));
        }

        let manufacturer = optional_line(&manufacturer)?;
        let part_number = optional_line(&mpn)?;
        let mfr = manufacturer.as_deref().map(mfr_key).unwrap_or_default();
        if !mfr.is_empty()
            && let Some(key) = part_number.as_deref().and_then(mpn_key)
        {
            let is_new = self.part_numbers.insert((mfr, key));
            unique(&mpn, is_new, "manufacturer and MPN")?;
        }

        let mut identities = HashSet::new();
        let offers = offers.list(validate::offer_count, |json| {
            let offer = self.offer(json)?;
            let key = offer_key(offer.sku.as_deref(), offer.url.as_deref());
            let is_new = identities.insert((name_key(&offer.supplier), key));
            unique(json, is_new, "supplier and SKU or listing")?;
            Ok(offer)
        })?;

        let mut filenames = Vec::new();
        let mut attachments = attachments.list(validate::attachment_count, |json| {
            self.attachment(json, &mut filenames)
        })?;
        make_filenames_safe(&mut attachments);

        Ok(ManifestPart {
            id: part_id,
            name: text(&name, validate::name)?,
            category: category_id,
            description: long_text(&description)?,
            manufacturer,
            mpn: part_number,
            package: optional_line(&package)?,
            stock_unit: unit,
            tags: read_tags(&tags)?,
            dimensions: read_dimensions(&dimensions)?,
            params: read_params(&params)?,
            extra: read_extra(&extra)?,
            notes: long_text(&notes)?,
            offers,
            attachments,
            stock: read_stock(&stock)?,
        })
    }

    fn offer(&mut self, json: &Json) -> Result<ManifestOffer> {
        let [
            id,
            supplier,
            sku,
            url,
            currency,
            pack_qty,
            moq,
            prices,
            notes,
            checked_at,
        ] = json.fields([
            "id",
            "supplier",
            "sku",
            "url",
            "currency",
            "pack_qty",
            "moq",
            "prices",
            "notes",
            "checked_at",
        ])?;

        let offer_id = id.parse(ID)?;
        unique(&id, self.offer_ids.insert(offer_id), "offer id")?;

        let listing: Option<String> = url.parse_or_default(TEXT)?;
        if let Some(listing) = &listing {
            url.check(|pointer| validate::url(pointer, listing))?;
        }

        let mut quantities = HashSet::new();
        let prices = prices.list(validate::price_break_count, |json| {
            let [min_qty, pack_price] = json.fields(["min_qty", "pack_price"])?;
            let quantity = quantity(&min_qty, validate::quantity)?;
            unique(&min_qty, quantities.insert(quantity), "min_qty")?;
            Ok(ManifestPrice {
                min_qty: quantity,
                pack_price: pack_price.parse(AMOUNT)?,
            })
        })?;

        Ok(ManifestOffer {
            id: offer_id,
            supplier: text(&supplier, validate::name)?,
            sku: optional_line(&sku)?,
            url: listing,
            currency: currency.parse(CURRENCY)?,
            pack_qty: quantity(&pack_qty, validate::quantity)?,
            moq: quantity(&moq, validate::quantity)?,
            prices,
            notes: long_text(&notes)?,
            checked_at: checked_at.parse_or_default(TIME)?,
        })
    }

    fn attachment(
        &mut self,
        json: &Json,
        filenames: &mut Vec<String>,
    ) -> Result<ManifestAttachment> {
        let [id, kind, filename, media_type, size, sha256, notes] = json.fields([
            "id",
            "kind",
            "filename",
            "media_type",
            "size",
            "sha256",
            "notes",
        ])?;

        let attachment_id = id.parse(ID)?;
        unique(
            &id,
            self.attachment_ids.insert(attachment_id),
            "attachment id",
        )?;

        let file: String = filename.parse(TEXT)?;
        unique(
            &filename,
            !has_filename(filenames.iter(), &file),
            "filename",
        )?;
        filenames.push(file.clone());

        let mut media = text(&media_type, validate::line)?;
        if !is_media_type(&media) {
            media = "application/octet-stream".to_owned();
            self.warn(
                &media_type,
                "is not of the form type/subtype and became `application/octet-stream`",
            );
        }

        let bytes: u64 = size.parse(WHOLE_NUMBER)?;
        size.check(|pointer| validate::file_size(pointer, bytes))?;
        let hash = text(&sha256, validate::sha256)?;
        self.add_blob(json, &size, bytes, &hash)?;

        Ok(ManifestAttachment {
            id: attachment_id,
            kind: read_kind(&kind)?,
            filename: file,
            media_type: media,
            size: bytes,
            sha256: hash,
            notes: long_text(&notes)?,
        })
    }

    fn add_blob(&mut self, attachment: &Json, size: &Json, bytes: u64, hash: &str) -> Result<()> {
        if let Some(blob) = self.blobs.get(hash) {
            if blob.size == bytes {
                return Ok(());
            }
            return Err(size.invalid("must be the same wherever the same sha256 is listed"));
        }
        self.blob_bytes = self
            .blob_bytes
            .checked_add(bytes)
            .filter(|total| *total <= MAX_BLOB_BYTES)
            .ok_or_else(|| size.invalid("takes all attachments together over 2 GiB"))?;
        let blob = BlobRef {
            size: bytes,
            pointer: attachment.pointer().to_owned(),
        };
        self.blobs.insert(hash.to_owned(), blob);
        Ok(())
    }

    fn warn(&mut self, json: &Json, what: &str) {
        self.warnings.push(format!("`{}` {what}", json.pointer()));
    }
}

fn package_info(json: &Json) -> Result<PackageInfo> {
    let [id, name, description, author, created_at, generator] = json.fields([
        "id",
        "name",
        "description",
        "author",
        "created_at",
        "generator",
    ])?;
    Ok(PackageInfo {
        // The ids share one text form, and there is no type for this one.
        id: id.parse::<PartId>(ID)?.to_string(),
        name: text(&name, validate::name)?,
        description: long_text(&description)?,
        author: line(&author)?,
        created_at: created_at.parse(TIME)?,
        generator: line(&generator)?,
    })
}

fn read_kind(json: &Json) -> Result<AttachmentKind> {
    let name: String = json.parse(TEXT)?;
    AttachmentKind::from_name(&name).ok_or_else(|| {
        let names: Vec<_> = AttachmentKind::ALL.iter().map(|k| k.as_str()).collect();
        json.invalid(&format!("must be one of {}", names.join(", ")))
    })
}

fn read_stock(json: &Json) -> Result<Option<ManifestStock>> {
    if json.is_null_or_absent() {
        return Ok(None);
    }
    let [on_hand, location] = json.fields(["on_hand", "location"])?;
    Ok(Some(ManifestStock {
        on_hand: quantity(&on_hand, validate::quantity_or_zero)?,
        location: optional_line(&location)?,
    }))
}

// Field by field, because the model rejects unknown fields and a package may have them.
fn read_dimensions(json: &Json) -> Result<Dimensions> {
    let [
        length_mm,
        width_mm,
        height_mm,
        diameter_mm,
        pin_pitch_mm,
        pin_count,
        row_spacing_mm,
        weight_g,
        mounting_holes,
        notes,
    ] = json.fields([
        "length_mm",
        "width_mm",
        "height_mm",
        "diameter_mm",
        "pin_pitch_mm",
        "pin_count",
        "row_spacing_mm",
        "weight_g",
        "mounting_holes",
        "notes",
    ])?;
    Ok(Dimensions {
        length_mm: optional_measure(&length_mm)?,
        width_mm: optional_measure(&width_mm)?,
        height_mm: optional_measure(&height_mm)?,
        diameter_mm: optional_measure(&diameter_mm)?,
        pin_pitch_mm: optional_measure(&pin_pitch_mm)?,
        pin_count: pin_count.parse_or_default(WHOLE_NUMBER)?,
        row_spacing_mm: optional_measure(&row_spacing_mm)?,
        weight_g: optional_measure(&weight_g)?,
        mounting_holes: mounting_holes.list(validate::mounting_hole_count, |hole| {
            let [x_mm, y_mm, diameter_mm] = hole.fields(["x_mm", "y_mm", "diameter_mm"])?;
            Ok(MountingHole {
                x_mm: measure(&x_mm)?,
                y_mm: measure(&y_mm)?,
                diameter_mm: measure(&diameter_mm)?,
            })
        })?,
        notes: long_text(&notes)?,
    })
}

fn optional_measure(json: &Json) -> Result<Option<f64>> {
    if json.is_null_or_absent() {
        return Ok(None);
    }
    measure(json).map(Some)
}

fn measure(json: &Json) -> Result<f64> {
    let value = json.parse(NUMBER)?;
    json.check(|pointer| validate::measure(pointer, value))?;
    Ok(value)
}

fn read_params(json: &Json) -> Result<BTreeMap<String, String>> {
    let mut params = BTreeMap::new();
    json.entries(|key, value| {
        json.check(|pointer| validate::param_count(pointer, params.len() + 1))?;
        if validate::param_key(json.pointer(), &key).is_err() {
            return Err(json.invalid("has a key that is not a lowercase letter followed by at most 63 lowercase letters, digits and underscores"));
        }
        // A pointer repeats only keys of the dictionary: any other can be written as an instruction.
        let known = catalog::resolve_param(&key).map(|_| json.entry(&key, value));
        let text = match &known {
            Some(value) => text(value, validate::param_text)?,
            None => serde_json::from_str::<String>(value)
                .ok()
                .filter(|text| validate::param_text(json.pointer(), text).is_ok())
                .ok_or_else(|| {
                    json.invalid("has a key with a value that is not text of at most 200 characters")
                })?,
        };
        let is_new = params.insert(key, text).is_none();
        unique(known.as_ref().unwrap_or(json), is_new, "key")
    })?;
    Ok(params)
}

fn read_extra(json: &Json) -> Result<Extra> {
    // A few bytes of text can take hundreds in memory, so the values are counted first: more of
    // them than bytes allowed cannot fit.
    if count_values(json.text()) > validate::MAX_EXTRA_BYTES {
        return Err(json.invalid("must be at most 64 KiB of JSON"));
    }
    let extra = json.parse_or_default(EXTRA)?;
    json.check(|pointer| validate::extra(pointer, &extra))?;
    Ok(Extra::from(extra))
}

/// Counts what starts another value in JSON text, each of which takes at least one byte.
fn count_values(text: &str) -> usize {
    let mut in_string = false;
    let mut escaped = false;
    text.bytes()
        .filter(|byte| {
            if in_string {
                in_string = escaped || *byte != b'"';
                escaped = !escaped && *byte == b'\\';
                return false;
            }
            in_string = *byte == b'"';
            matches!(byte, b'{' | b'[' | b',')
        })
        .count()
}

/// Gives every attachment of a part a safe name that no other one has.
fn make_filenames_safe(attachments: &mut [ManifestAttachment]) {
    for attachment in &mut *attachments {
        attachment.filename = safe_filename(&attachment.filename);
    }
    // Every name in use, also of later files, which a suffixed name must not take.
    let mut names: Vec<String> = attachments
        .iter()
        .map(|attachment| attachment.filename.clone())
        .collect();
    // The last number tried for names that are shortened to the same start. Starting over at 2
    // for each file would let a hostile list take cubic time.
    let mut numbers: Vec<(String, u32)> = Vec::new();
    for (index, attachment) in attachments.iter_mut().enumerate() {
        let name = &attachment.filename;
        if !has_filename(names.iter().take(index), name) {
            continue;
        }
        let start = with_suffix(name, 0);
        let known = numbers
            .iter()
            .position(|(other, _)| other.eq_ignore_ascii_case(&start));
        let mut number = known.map_or(1, |at| numbers.swap_remove(at).1);
        let suffixed = loop {
            number += 1;
            let suffixed = with_suffix(name, number);
            if !has_filename(&names, &suffixed) {
                break suffixed;
            }
        };
        numbers.push((start, number));
        names.push(suffixed.clone());
        attachment.filename = suffixed;
    }
}

/// Whether `names` has `name`. The store ignores ASCII letter case in filenames.
fn has_filename<'a>(names: impl IntoIterator<Item = &'a String>, name: &str) -> bool {
    names
        .into_iter()
        .any(|other| other.eq_ignore_ascii_case(name))
}

/// `lamp.step` with the number 2 is `lamp-2.step`. The result is safe when `name` is.
pub(super) fn with_suffix(name: &str, number: u32) -> String {
    let (stem, extension) = name
        .rfind('.')
        .and_then(|dot| name.split_at_checked(dot))
        .unwrap_or((name, ""));
    let suffixed = shorten_stem(stem, &format!("-{number}{extension}"));
    if safe_filename(&suffixed) == suffixed {
        return suffixed;
    }
    // The extension alone is too long to be kept whole.
    shorten_stem(name, &format!("-{number}"))
}

/// Joins both, without as much of the stem as `safe_filename` would cut from the end.
fn shorten_stem(stem: &str, suffix: &str) -> String {
    let whole = format!("{stem}{suffix}");
    let excess = whole.len().saturating_sub(safe_filename(&whole).len());
    let end = stem.floor_char_boundary(stem.len().saturating_sub(excess));
    format!("{}{suffix}", stem.split_at(end).0)
}

/// Whether `text` is `type/subtype`, both tokens of RFC 9110.
fn is_media_type(text: &str) -> bool {
    let is_token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
    };
    text.split_once('/')
        .is_some_and(|(kind, subtype)| is_token(kind) && is_token(subtype))
}

fn unique(json: &Json, is_new: bool, what: &str) -> Result<()> {
    if is_new {
        return Ok(());
    }
    Err(json.invalid(&format!("repeats a {what} that must be unique")))
}

fn text(json: &Json, rule: fn(&str, &str) -> Result<()>) -> Result<String> {
    let text: String = json.parse(TEXT)?;
    json.check(|pointer| rule(pointer, &text))?;
    Ok(text)
}

fn line(json: &Json) -> Result<String> {
    Ok(optional_line(json)?.unwrap_or_default())
}

fn optional_line(json: &Json) -> Result<Option<String>> {
    let text: Option<String> = json.parse_or_default(TEXT)?;
    if let Some(text) = &text {
        json.check(|pointer| validate::line(pointer, text))?;
    }
    Ok(text)
}

fn long_text(json: &Json) -> Result<String> {
    let text: String = json.parse_or_default(TEXT)?;
    json.check(|pointer| validate::long_text(pointer, &text))?;
    Ok(text)
}

fn quantity(json: &Json, rule: fn(&str, i64) -> Result<()>) -> Result<i64> {
    let quantity = json.parse(WHOLE_NUMBER)?;
    json.check(|pointer| rule(pointer, quantity))?;
    Ok(quantity)
}

fn read_tags(json: &Json) -> Result<Vec<String>> {
    // `validate` counts tags only together with their texts.
    let limit = |field: &str, count| validate::tags(field, &vec![String::new(); count]);
    let tags = json.list(limit, |tag| tag.parse(TEXT))?;
    json.check(|pointer| validate::tags(pointer, &tags))?;
    Ok(tags)
}

/// Counts the parts before any of them is validated.
fn limit_parts(parts: &Json, max: usize) -> Result<()> {
    let mut count = 0;
    parts.list(
        |_, _| Ok(()),
        |_| {
            count += 1;
            if count <= max {
                return Ok(());
            }
            let rule = format!("must have at most {max} entries");
            Err(over_limit(parts.invalid(&rule), "max_package_parts", max))
        },
    )?;
    Ok(())
}

/// Names the field of `ReadLimits` that was exceeded, and its value.
pub(super) fn over_limit(error: Error, limit: &str, max: impl Serialize) -> Error {
    error.with_detail("limit", limit).with_detail("max", max)
}

use std::cell::Cell;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};

use proptest::prelude::*;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::blob::sha256_hex;
use super::*;
use crate::error::{Error, ErrorCode, Result};
use crate::normalize::safe_filename;

const MODEL: &[u8] = b"solid lamp";
const SHEET: &[u8] = b"%PDF-1.7 datasheet";

fn uuid(number: usize) -> String {
    format!("0193f1c0-0000-7000-8000-{number:012}")
}

fn blob_name(content: &[u8]) -> String {
    blob_entry(&sha256_hex(content))
}

/// The example of FORMAT.md with a second attachment and a second part.
fn sample() -> Value {
    json!({
        "format": "buhin-package",
        "version": 1,
        "package": {
            "id": uuid(1),
            "name": "Desk lamp parts",
            "description": "",
            "author": "",
            "created_at": "2026-12-24T10:00:00.000Z",
            "generator": "buhin 0.1.0"
        },
        "parts": [
            {
                "id": uuid(2),
                "name": "10k 0805 1% resistor",
                "category": "resistor",
                "description": "",
                "manufacturer": "Yageo",
                "mpn": "RC0805FR-0710KL",
                "package": "0805",
                "stock_unit": "pcs",
                "tags": ["smd"],
                "dimensions": {
                    "length_mm": 2.0, "width_mm": 1.25, "height_mm": 0.5, "pin_count": 2,
                    "mounting_holes": [{ "x_mm": 0.0, "y_mm": 1.0, "diameter_mm": 3.2 }]
                },
                "params": { "resistance": "10 kΩ", "tolerance": "1 %" },
                "extra": { "bin": [1, null, { "a, \"b\"": 1.5 }] },
                "notes": "",
                "offers": [{
                    "id": uuid(3),
                    "supplier": "LCSC",
                    "sku": "C17414",
                    "url": "https://www.example.com/C17414.html",
                    "currency": "USD",
                    "pack_qty": 100,
                    "moq": 100,
                    "prices": [{ "min_qty": 100, "pack_price": "0.21" }],
                    "notes": "",
                    "checked_at": "2026-12-20T00:00:00.000Z"
                }],
                "attachments": [
                    {
                        "id": uuid(4),
                        "kind": "model3d",
                        "filename": "R_0805.step",
                        "media_type": "model/step",
                        "size": MODEL.len(),
                        "sha256": sha256_hex(MODEL),
                        "notes": "origin at body centre"
                    },
                    {
                        "id": uuid(5),
                        "kind": "datasheet",
                        "filename": "R_0805.pdf",
                        "media_type": "application/pdf",
                        "size": SHEET.len(),
                        "sha256": sha256_hex(SHEET),
                        "notes": ""
                    }
                ],
                "stock": { "on_hand": 250, "location": "Drawer A3" }
            },
            minimal_part(6)
        ]
    })
}

fn minimal_part(number: usize) -> Value {
    json!({ "id": uuid(number), "name": "Part", "category": "other", "stock_unit": "pcs" })
}

/// The sample with one value replaced or added; the pointer may end in `-` to append.
fn sample_with(pointer: &str, value: Value) -> Value {
    let mut manifest = sample();
    set(&mut manifest, pointer, value);
    manifest
}

#[track_caller]
fn set(manifest: &mut Value, pointer: &str, value: Value) {
    let (parent, name) = pointer.rsplit_once('/').unwrap();
    match manifest.pointer_mut(parent).unwrap() {
        Value::Object(object) => {
            object.insert(name.to_owned(), value);
        }
        Value::Array(list) if name == "-" => list.push(value),
        Value::Array(list) => list[name.parse::<usize>().unwrap()] = value,
        other => panic!("{other} has no children"),
    }
}

fn zip_entries<'a>(entries: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in entries {
        archive
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(method(content)),
            )
            .unwrap();
        archive.write_all(content).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

/// Starting a compressor is slow, and there are tests with many empty entries.
fn method(content: &[u8]) -> CompressionMethod {
    if content.is_empty() {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    }
}

/// A package with this manifest text and the two sample blobs.
fn package_of(manifest: &[u8]) -> Vec<u8> {
    zip_entries([
        ("manifest.json", manifest),
        (&blob_name(MODEL), MODEL),
        (&blob_name(SHEET), SHEET),
    ])
}

fn open(bytes: Vec<u8>) -> Result<Package<Cursor<Vec<u8>>>> {
    Package::open(Cursor::new(bytes))
}

fn open_manifest(manifest: &Value) -> Result<Package<Cursor<Vec<u8>>>> {
    open(package_of(manifest.to_string().as_bytes()))
}

#[track_caller]
fn assert_invalid(error: &Error, pointer: &str) {
    assert_eq!(error.code(), ErrorCode::PackageInvalid, "{error}");
    assert_eq!(error.details()["pointer"], pointer, "{error}");
}

#[track_caller]
fn assert_rejected(manifest: &Value, pointer: &str) -> Error {
    let error = open_manifest(manifest).unwrap_err();
    assert_invalid(&error, pointer);
    error
}

fn sample_blob(sha256: &str) -> Result<&'static [u8]> {
    [MODEL, SHEET]
        .into_iter()
        .find(|content| sha256_hex(content) == sha256)
        .ok_or_else(|| Error::internal("no such blob"))
}

fn write(manifest: &Manifest) -> (Vec<u8>, String) {
    let mut to = Cursor::new(Vec::new());
    let digest = write_package(manifest, sample_blob, &mut to).unwrap();
    (to.into_inner(), digest)
}

/// Overwrites a header field of an entry in its local and its central header.
fn patch(bytes: &mut [u8], name: &str, local: usize, central: usize, value: &[u8]) {
    let mut patched = 0;
    for at in 0..bytes.len() {
        if !bytes[at..].starts_with(name.as_bytes()) {
            continue;
        }
        for (signature, header, field) in [(b"PK\x03\x04", 30, local), (b"PK\x01\x02", 46, central)]
        {
            if at >= header && bytes[at - header..].starts_with(signature) {
                let field = at - header + field;
                bytes[field..field + value.len()].copy_from_slice(value);
                patched += 1;
            }
        }
    }
    assert_eq!(patched, 2);
}

fn encrypt(bytes: &mut [u8], name: &str) {
    patch(bytes, name, 6, 8, &[1, 0]);
}

/// Compression method 12 is bzip2.
fn use_bzip2(bytes: &mut [u8], name: &str) {
    patch(bytes, name, 8, 10, &[12, 0]);
}

fn declare_size(bytes: &mut [u8], name: &str, size: u32) {
    patch(bytes, name, 22, 24, &size.to_le_bytes());
}

#[test]
fn a_written_package_reads_back() {
    let mut read = open_manifest(&sample()).unwrap();
    assert_eq!(read.warnings, Vec::<String>::new());
    let (bytes, digest) = write(&read.manifest);

    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let names: Vec<_> = archive.file_names_raw().map(<[u8]>::to_vec).collect();
    assert_eq!(names[0], b"manifest.json");
    assert_eq!(names.len(), 3);
    let mut manifest = Vec::new();
    archive
        .by_index(0)
        .unwrap()
        .read_to_end(&mut manifest)
        .unwrap();
    assert_eq!(digest, sha256_hex(&manifest));
    // The field names of FORMAT.md. The second part has defaults the input leaves out.
    let manifest: Value = serde_json::from_slice(&manifest).unwrap();
    let sample = sample();
    assert_eq!(manifest["parts"][0], sample["parts"][0]);
    assert_eq!(manifest["package"], sample["package"]);

    let mut again = open(bytes.clone()).unwrap();
    assert_eq!(again.manifest, read.manifest);
    assert_eq!(again.digest, digest);
    for content in [MODEL, SHEET] {
        for package in [&mut read, &mut again] {
            let mut copy = Vec::new();
            package.blobs.copy(&sha256_hex(content), &mut copy).unwrap();
            assert_eq!(copy, content);
        }
    }

    assert_eq!(write(&again.manifest), (bytes, digest));
}

#[test]
fn a_shared_blob_is_written_once() {
    let mut manifest = sample();
    let mut copy = manifest["parts"][0]["attachments"][0].clone();
    copy["id"] = json!(uuid(20));
    manifest["parts"][1]["attachments"] = json!([copy]);
    let read = open_manifest(&manifest).unwrap();
    let mut opened = Vec::new();
    write_package(
        &read.manifest,
        |sha256| {
            opened.push(sha256.to_owned());
            sample_blob(sha256)
        },
        Cursor::new(Vec::new()),
    )
    .unwrap();
    opened.sort();
    let mut expected = [sha256_hex(MODEL), sha256_hex(SHEET)];
    expected.sort();
    assert_eq!(opened, expected);
}

#[test]
fn values_that_break_a_rule_are_named() {
    let long = "a".repeat(201);
    let long_text = "a".repeat(10_001);
    for (pointer, value) in [
        ("/format", json!("other")),
        ("/format", json!(1)),
        ("/version", json!(0)),
        ("/version", json!(2)),
        ("/version", json!("1")),
        ("/package", json!([])),
        ("/package/id", json!("42")),
        ("/package/name", json!("")),
        ("/package/description", json!(long_text)),
        ("/package/author", json!(long)),
        ("/package/created_at", json!("yesterday")),
        ("/package/generator", json!("a\nb")),
        ("/parts", json!({})),
        ("/parts/0", json!("part")),
        ("/parts/0/id", json!("0193f1c0")),
        ("/parts/0/name", json!(" ")),
        ("/parts/0/name", json!(long)),
        ("/parts/0/category", json!(null)),
        ("/parts/0/description", json!(long_text)),
        ("/parts/0/manufacturer", json!(long)),
        ("/parts/0/mpn", json!(long)),
        ("/parts/0/package", json!("a\tb")),
        ("/parts/0/stock_unit", json!("furlong")),
        ("/parts/0/tags", json!(vec!["a"; 51])),
        ("/parts/0/tags/0", json!("a".repeat(51))),
        ("/parts/0/tags/0", json!(1)),
        ("/parts/0/dimensions/length_mm", json!(-1)),
        ("/parts/0/dimensions/width_mm", json!("1")),
        ("/parts/0/dimensions/pin_count", json!(-1)),
        ("/parts/0/dimensions/notes", json!(long_text)),
        (
            "/parts/0/dimensions/mounting_holes",
            json!(vec![json!({ "x_mm": 0, "y_mm": 0, "diameter_mm": 1 }); 201]),
        ),
        ("/parts/0/dimensions/mounting_holes/0/x_mm", json!(-0.5)),
        ("/parts/0/dimensions/mounting_holes/0/y_mm", json!(null)),
        (
            "/parts/0/params",
            (0..101).map(|n| (format!("k{n}"), json!("1"))).collect(),
        ),
        ("/parts/0/params/Bad", json!("1")),
        ("/parts/0/params/resistance", json!(10)),
        ("/parts/0/params/resistance", json!(long)),
        ("/parts/0/extra", json!([])),
        ("/parts/0/extra", json!({ "a": "b".repeat(65_536) })),
        ("/parts/0/extra", json!({ "a": vec![0; 65_536] })),
        ("/parts/0/notes", json!(long_text)),
        ("/parts/0/offers/0/id", json!("C17414")),
        ("/parts/0/offers/0/supplier", json!("")),
        ("/parts/0/offers/0/sku", json!(long)),
        ("/parts/0/offers/0/url", json!("javascript:alert(1)")),
        ("/parts/0/offers/0/url", json!("https://u:p@example.com")),
        ("/parts/0/offers/0/currency", json!("usd")),
        ("/parts/0/offers/0/pack_qty", json!(0)),
        ("/parts/0/offers/0/moq", json!(1_000_000_001)),
        ("/parts/0/offers/0/prices/0/min_qty", json!(1.5)),
        ("/parts/0/offers/0/prices/0/pack_price", json!("-1")),
        (
            "/parts/0/offers/0/prices",
            (1..=51)
                .map(|n| json!({ "min_qty": n, "pack_price": "1" }))
                .collect(),
        ),
        ("/parts/0/offers/0/notes", json!(long_text)),
        ("/parts/0/offers/0/checked_at", json!("2026-12-20")),
        ("/parts/0/attachments/0/id", json!(4)),
        ("/parts/0/attachments/0/kind", json!("virus")),
        ("/parts/0/attachments/0/filename", json!(null)),
        ("/parts/0/attachments/0/media_type", json!(long)),
        ("/parts/0/attachments/0/size", json!(-1)),
        ("/parts/0/attachments/0/size", json!(256 * 1024 * 1024 + 1)),
        ("/parts/0/attachments/0/sha256", json!("9f2c")),
        ("/parts/0/attachments/0/sha256", json!("0A".repeat(32))),
        ("/parts/0/attachments/0/notes", json!(long_text)),
        ("/parts/0/stock/on_hand", json!(-1)),
        ("/parts/0/stock/location", json!(long)),
    ] {
        assert_rejected(&sample_with(pointer, value), pointer);
    }
}

#[test]
fn missing_values_are_named() {
    for pointer in [
        "/format",
        "/version",
        "/package",
        "/package/id",
        "/package/name",
        "/package/created_at",
        "/parts",
        "/parts/0/id",
        "/parts/0/name",
        "/parts/0/category",
        "/parts/0/stock_unit",
        "/parts/0/dimensions/mounting_holes/0/diameter_mm",
        "/parts/0/offers/0/id",
        "/parts/0/offers/0/supplier",
        "/parts/0/offers/0/currency",
        "/parts/0/offers/0/pack_qty",
        "/parts/0/offers/0/moq",
        "/parts/0/offers/0/prices/0/min_qty",
        "/parts/0/offers/0/prices/0/pack_price",
        "/parts/0/attachments/0/id",
        "/parts/0/attachments/0/kind",
        "/parts/0/attachments/0/filename",
        "/parts/0/attachments/0/media_type",
        "/parts/0/attachments/0/size",
        "/parts/0/attachments/0/sha256",
        "/parts/0/stock/on_hand",
    ] {
        let mut manifest = sample();
        let (parent, name) = pointer.rsplit_once('/').unwrap();
        let parent = manifest.pointer_mut(parent).unwrap();
        parent.as_object_mut().unwrap().remove(name).unwrap();
        // An object without any known field is reported by its first missing one.
        let expected = if pointer == "/package" {
            "/package/id"
        } else {
            pointer
        };
        assert_rejected(&manifest, expected);
    }
}

#[test]
fn a_newer_version_asks_for_an_upgrade() {
    // Nothing else is looked at.
    let manifest = json!({ "format": "buhin-package", "version": 2, "parts": 7 });
    let error = assert_rejected(&manifest, "/version");
    assert!(error.hint().unwrap().contains("Upgrade"));
}

#[test]
fn text_that_is_not_json_is_rejected() {
    for text in [
        &b""[..],
        b"{",
        b"[]",
        b"null",
        b"{} {}",
        b"{\"a\":1,}",
        b"\xef\xbb\xbf{}",
        b"{\"\xff\":1}",
    ] {
        let error = open(package_of(text)).unwrap_err();
        assert_eq!(error.code(), ErrorCode::PackageInvalid);
    }
    let text = sample()
        .to_string()
        .replacen("\"version\":1", "\"version\":1,\"version\":1", 1);
    let error = open(package_of(text.as_bytes())).unwrap_err();
    assert_invalid(&error, "/version");
}

#[test]
fn whitespace_and_escapes_do_not_matter() {
    let text = serde_json::to_string_pretty(&sample()).unwrap();
    let text = format!("\r\n\t {} \n", text.replace("\"parts\"", "\"p\\u0061rts\""));
    let package = open(package_of(text.as_bytes())).unwrap();
    assert_eq!(package.manifest, open_manifest(&sample()).unwrap().manifest);
}

#[test]
fn error_pointers_are_escaped_and_messages_short() {
    let manifest = sample_with("/parts/0/params", json!({ "a/b~c": "1" }));
    assert_rejected(&manifest, "/parts/0/params/a~1b~0c");
    let manifest = sample_with("/version", json!("x".repeat(100_000)));
    let error = assert_rejected(&manifest, "/version");
    assert!(error.message().len() < 400);

    // A key is the only text of the file that a pointer repeats.
    for (key, length) in [("k".repeat(100_000), 100), ("/".repeat(100_000), 200)] {
        let manifest = sample_with("/parts/0/params", json!({ key: "1" }));
        let error = open_manifest(&manifest).unwrap_err();
        assert_eq!(error.code(), ErrorCode::PackageInvalid);
        let pointer = error.details()["pointer"].as_str().unwrap();
        assert!(pointer.starts_with("/parts/0/params/"), "{pointer}");
        assert!(pointer.len() <= "/parts/0/params/…".len() + length);
        assert!(error.message().len() < 400);
    }
}

#[test]
fn extra_is_kept_as_text() {
    // Each part is just within its own limit. Parsed, one takes about 100 times its text.
    let extra = format!("{{\"a\":[{}]}}", vec!["{\"\":0}"; 9_350].join(","));
    assert!((65_000..=65_536).contains(&extra.len()));
    let parts: Vec<String> = (0..200)
        .map(|n| {
            let part = minimal_part(n + 10).to_string();
            format!("{},\"extra\":{extra}}}", part.strip_suffix('}').unwrap())
        })
        .collect();
    let mut manifest = sample_with("/parts", json!([])).to_string();
    let at = manifest.find("\"parts\":[").unwrap() + "\"parts\":[".len();
    manifest.insert_str(at, &parts.join(","));
    let parsed = manifest::parse(manifest.as_bytes()).unwrap();
    assert_eq!(parsed.manifest.parts.len(), 200);
    for part in &parsed.manifest.parts {
        assert_eq!(part.extra.as_str(), extra);
    }
}

#[test]
fn values_of_extra_are_counted_before_they_are_parsed() {
    // The repeated key leaves one small value, so only the count can reject it.
    let with_values = |count: usize| {
        let extra = format!("{{{}}}", vec!["\"a\":0"; count].join(","));
        let text = sample_with("/parts/0/extra", json!("EXTRA")).to_string();
        manifest::parse(text.replace("\"EXTRA\"", &extra).as_bytes())
    };
    let parsed = with_values(65_536).unwrap();
    assert_eq!(parsed.manifest.parts[0].extra.as_str(), "{\"a\":0}");
    assert_invalid(&with_values(65_537).unwrap_err(), "/parts/0/extra");
}

#[test]
fn ids_are_unique_in_the_package() {
    let mut other_part = minimal_part(30);
    set(&mut other_part, "/offers", json!([]));
    set(&mut other_part, "/attachments", json!([]));

    let manifest = sample_with("/parts/1/id", json!(uuid(2)));
    assert_rejected(&manifest, "/parts/1/id");

    for list in ["offers", "attachments"] {
        let mut manifest = sample();
        let mut repeated = manifest["parts"][0][list][0].clone();
        // Only the id is the same.
        if list == "offers" {
            repeated["sku"] = json!("other");
        } else {
            repeated["filename"] = json!("other");
        }
        manifest["parts"][1][list] = json!([repeated]);
        assert_rejected(&manifest, &format!("/parts/1/{list}/0/id"));
    }
}

#[test]
fn manufacturer_and_mpn_are_unique_when_both_are_known() {
    let mut manifest = sample();
    set(&mut manifest, "/parts/1/manufacturer", json!(" YAGEO"));
    set(&mut manifest, "/parts/1/mpn", json!("rc0805fr-07 10kl"));
    assert_rejected(&manifest, "/parts/1/mpn");

    for (manufacturer, mpn) in [
        (json!("Yageo"), json!("n/a")),
        (json!("generic"), json!("RC0805FR-0710KL")),
        (json!(null), json!("RC0805FR-0710KL")),
        (json!("Vishay"), json!("RC0805FR-0710KL")),
    ] {
        for part in ["/parts/0", "/parts/1"] {
            set(
                &mut manifest,
                &format!("{part}/manufacturer"),
                manufacturer.clone(),
            );
        }
        set(&mut manifest, "/parts/1/mpn", mpn.clone());
        let is_same = manufacturer == "Vishay";
        assert_eq!(open_manifest(&manifest).is_err(), is_same, "{mpn}");
    }
}

#[test]
fn offer_identities_are_unique_within_a_part() {
    let offer = |number: usize, fields: Value| {
        let mut offer = json!({
            "id": uuid(number), "supplier": "LCSC", "currency": "USD", "pack_qty": 1, "moq": 1
        });
        offer
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        offer
    };
    for (first, second) in [
        (
            json!({ "sku": "C1", "url": "https://example.com/1" }),
            json!({ "sku": " c1", "supplier": "lcsc ", "url": "https://example.com/2" }),
        ),
        (
            json!({ "url": "https://example.com/1?ref=a" }),
            json!({ "url": "http://www.example.com/1" }),
        ),
        (json!({}), json!({ "sku": "n/a" })),
    ] {
        let offers = json!([offer(40, first.clone()), offer(41, second)]);
        let manifest = sample_with("/parts/0/offers", offers);
        assert_rejected(&manifest, "/parts/0/offers/1");

        // The same offer of another supplier, or on another part, is a different one.
        let mut elsewhere = first.clone();
        elsewhere["supplier"] = json!("Mouser");
        let offers = json!([offer(40, first.clone()), offer(41, elsewhere)]);
        let mut manifest = sample_with("/parts/0/offers", offers);
        manifest["parts"][1]["offers"] = json!([offer(42, first)]);
        open_manifest(&manifest).unwrap();
    }
}

#[test]
fn lists_inside_a_part_have_limits() {
    let offers: Value = (0..101)
        .map(|n| {
            json!({
                "id": uuid(100 + n), "supplier": format!("Shop {n}"),
                "currency": "USD", "pack_qty": 1, "moq": 1
            })
        })
        .collect();
    assert_rejected(&sample_with("/parts/0/offers", offers), "/parts/0/offers");

    let attachments: Value = (0..201)
        .map(|n| attachment(n, MODEL.len() as u64, &sha256_hex(MODEL)))
        .collect();
    let manifest = sample_with("/parts/0/attachments", attachments);
    assert_rejected(&manifest, "/parts/0/attachments");

    let price = json!({ "min_qty": 100, "pack_price": "0.2" });
    let manifest = sample_with("/parts/0/offers/0/prices/-", price);
    assert_rejected(&manifest, "/parts/0/offers/0/prices/1/min_qty");
}

fn attachment(number: usize, size: u64, sha256: &str) -> Value {
    json!({
        "id": uuid(1_000 + number), "kind": "other", "filename": format!("{number}.bin"),
        "media_type": "text/plain", "size": size, "sha256": sha256
    })
}

#[test]
fn a_package_has_at_most_ten_thousand_parts() {
    let parts = |count: usize| (0..count).map(|n| minimal_part(n + 10)).collect();
    open_manifest(&sample_with("/parts", parts(10_000))).unwrap();
    assert_rejected(&sample_with("/parts", parts(10_001)), "/parts");
}

#[test]
fn a_full_list_of_equal_filenames_is_numbered_in_any_letter_case() {
    let attachments: Value = (0..200)
        .map(|n| {
            let mut attachment = attachment(n, MODEL.len() as u64, &sha256_hex(MODEL));
            let name = if n % 2 == 0 { "lamp.step" } else { "LAMP.STEP" };
            attachment["filename"] = json!(format!("{n}/{name}"));
            attachment
        })
        .collect();
    let package = open_manifest(&sample_with("/parts/0/attachments", attachments)).unwrap();
    let attachments = &package.manifest.parts[0].attachments;
    assert_eq!(attachments[0].filename, "lamp.step");
    for (index, attachment) in attachments.iter().enumerate().skip(1) {
        let expected = format!("lamp-{}.step", index + 1);
        assert!(attachment.filename.eq_ignore_ascii_case(&expected));
    }
}

#[test]
fn filenames_are_unique_and_made_safe() {
    for name in ["R_0805.step", "r_0805.STEP"] {
        let pointer = "/parts/0/attachments/1/filename";
        assert_rejected(&sample_with(pointer, json!(name)), pointer);
    }

    let long = "a".repeat(120);
    let names = [
        "../lamp.step",
        "C:\\dir\\lamp.step",
        "x/LAMP.step",
        "lamp-2.step",
        "a?",
        "a*",
        &long,
        &format!("b/{long}"),
        "CON",
        // The store ignores the case of ASCII letters only.
        "é.step",
        "É.step",
    ];
    let attachments: Value = names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let mut attachment = attachment(n, MODEL.len() as u64, &sha256_hex(MODEL));
            attachment["filename"] = json!(name);
            attachment
        })
        .collect();
    let package = open_manifest(&sample_with("/parts/0/attachments", attachments)).unwrap();
    let safe: Vec<_> = package.manifest.parts[0]
        .attachments
        .iter()
        .map(|attachment| attachment.filename.as_str())
        .collect();
    let shortened = format!("{}-2", "a".repeat(118));
    assert_eq!(
        safe,
        [
            "lamp.step",
            "lamp-3.step",
            "LAMP-4.step",
            "lamp-2.step",
            "a_",
            "a_-2",
            &long,
            &shortened,
            "_CON",
            "é.step",
            "É.step",
        ]
    );
}

#[test]
fn unknown_values_are_tolerated_with_a_warning() {
    let mut manifest = sample();
    set(&mut manifest, "/parts/0/category", json!("flux capacitor"));
    set(
        &mut manifest,
        "/parts/0/attachments/0/media_type",
        json!("step file"),
    );
    let package = open_manifest(&manifest).unwrap();
    let part = &package.manifest.parts[0];
    assert_eq!(part.category, "other");
    assert_eq!(part.attachments[0].media_type, "application/octet-stream");
    assert_eq!(package.warnings.len(), 2);
    assert!(package.warnings[0].contains("/parts/0/category"));
    assert!(package.warnings[1].contains("/parts/0/attachments/0/media_type"));

    for media_type in ["", "a", "/a", "a/", "a/b/c", "a/b c"] {
        let pointer = "/parts/0/attachments/0/media_type";
        let package = open_manifest(&sample_with(pointer, json!(media_type))).unwrap();
        assert_eq!(package.warnings.len(), 1, "{media_type}");
    }
}

#[test]
fn unknown_fields_and_entries_are_ignored() {
    let mut manifest = sample();
    for object in [
        "",
        "/package",
        "/parts/0",
        "/parts/0/dimensions",
        "/parts/0/dimensions/mounting_holes/0",
        "/parts/0/offers/0",
        "/parts/0/offers/0/prices/0",
        "/parts/0/attachments/0",
        "/parts/0/stock",
    ] {
        let future = json!({ "id": 1, "list": [[], {}] });
        set(&mut manifest, &format!("{object}/future"), future);
    }
    let manifest = manifest.to_string();
    let names = ["../x", "C:\\x", "/etc/x", "blobs/../../x", "blobs/unused"];
    let bytes = zip_entries(
        [
            ("manifest.json", manifest.as_bytes()),
            (&*blob_name(MODEL), MODEL),
            (&*blob_name(SHEET), SHEET),
        ]
        .into_iter()
        .chain(names.map(|name| (name, &b"evil"[..]))),
    );
    for name in names {
        let is_there = bytes.windows(name.len()).any(|w| w == name.as_bytes());
        assert!(is_there, "{name}");
    }
    let mut package = open(bytes).unwrap();
    assert_eq!(package.manifest, open_manifest(&sample()).unwrap().manifest);
    // The reader never gets a path, and only listed hashes can be asked for.
    for name in ["../x", "unused", ""] {
        let error = package.blobs.copy(name, &mut Vec::new()).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Internal);
    }
}

#[test]
fn the_archive_must_be_sound() {
    let manifest = sample().to_string();
    let valid = package_of(manifest.as_bytes());
    let model = blob_name(MODEL);
    let model_at = "/parts/0/attachments/0/sha256";

    assert_invalid(&open(Vec::new()).unwrap_err(), "");
    assert_invalid(&open(b"not a zip".to_vec()).unwrap_err(), "");
    let error = open(zip_entries([("other.json", manifest.as_bytes())])).unwrap_err();
    assert_invalid(&error, "");
    let error = open(zip_entries([
        ("manifest.json", manifest.as_bytes()),
        (&*blob_name(SHEET), SHEET),
    ]))
    .unwrap_err();
    assert_invalid(&error, model_at);

    type Damage = fn(&mut [u8], &str);
    for damage in [encrypt as Damage, use_bzip2] {
        for (name, pointer) in [("manifest.json", ""), (model.as_str(), model_at)] {
            let mut bytes = valid.clone();
            damage(&mut bytes, name);
            assert_invalid(&open(bytes).unwrap_err(), pointer);
        }
        // What nothing refers to may be anything.
        let mut bytes = zip_entries([
            ("manifest.json", manifest.as_bytes()),
            (&*model, MODEL),
            (&*blob_name(SHEET), SHEET),
            ("extra.bin", b"x"),
        ]);
        damage(&mut bytes, "extra.bin");
        open(bytes).unwrap();
    }
}

#[test]
fn entry_names_are_unique() {
    let manifest = sample().to_string();
    for (first, second) in [("manifest.json", "manifest.jsoX"), ("same", "samX")] {
        let mut entries = vec![(first, manifest.as_bytes()), (second, manifest.as_bytes())];
        if first != "manifest.json" {
            entries.push(("manifest.json", manifest.as_bytes()));
        }
        let (model, sheet) = (blob_name(MODEL), blob_name(SHEET));
        entries.extend([(&*model, MODEL), (&*sheet, SHEET)]);
        let mut bytes = zip_entries(entries);
        open(bytes.clone()).unwrap();
        // The writer refuses to repeat a name, so it is changed afterwards.
        patch(&mut bytes, second, 30, 46, first.as_bytes());
        let error = open(bytes).unwrap_err();
        assert_invalid(&error, "");
        assert!(error.message().contains("same name"), "{error}");
    }
}

#[test]
fn an_archive_has_at_most_fifty_thousand_entries() {
    let manifest = json!({
        "format": "buhin-package", "version": 1, "parts": [],
        "package": { "id": uuid(1), "name": "p", "created_at": "2026-12-24T10:00:00Z" }
    })
    .to_string();
    let names: Vec<String> = (0..50_000).map(|n| n.to_string()).collect();
    let with_extra = |count: usize| {
        let extra = names[..count].iter().map(|name| (&**name, &b""[..]));
        zip_entries(
            [("manifest.json", manifest.as_bytes())]
                .into_iter()
                .chain(extra),
        )
    };
    open(with_extra(49_999)).unwrap();
    let error = open(with_extra(50_000)).unwrap_err();
    assert_invalid(&error, "");
    assert!(error.message().contains("50000"), "{error}");
}

#[test]
fn the_manifest_has_a_cap_whatever_size_is_declared() {
    let mut manifest = sample().to_string().into_bytes();
    manifest.resize(usize::try_from(MAX_MANIFEST_BYTES).unwrap() + 1, b' ');
    let mut bytes = package_of(&manifest);
    let error = open(bytes.clone()).unwrap_err();
    assert_invalid(&error, "");
    assert!(error.message().contains("64 MiB"), "{error}");

    declare_size(&mut bytes, "manifest.json", 100);
    assert_invalid(&open(bytes).unwrap_err(), "");
}

#[test]
fn all_blobs_together_are_limited() {
    let size = 256 * 1024 * 1024;
    let list = |count: usize| -> Value {
        (0..count)
            .map(|n| attachment(n, size, &format!("{n:064x}")))
            .collect()
    };
    let parse = |attachments: Value| {
        let manifest = sample_with("/parts/0/attachments", attachments);
        manifest::parse(manifest.to_string().as_bytes())
    };
    parse(list(8)).unwrap();
    let error = parse(list(9)).unwrap_err();
    assert_invalid(&error, "/parts/0/attachments/8/size");

    // One blob counts once, and has one size.
    let same = |count: usize| -> Value {
        (0..count)
            .map(|n| attachment(n, size, &"0".repeat(64)))
            .collect()
    };
    parse(same(9)).unwrap();
    let mut sizes = same(2);
    sizes[1]["size"] = json!(1);
    let error = parse(sizes).unwrap_err();
    assert_invalid(&error, "/parts/0/attachments/1/size");
}

/// Counts what is read from the archive.
struct Counting<'a>(Cursor<Vec<u8>>, &'a Cell<usize>);

impl Read for Counting<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.0.read(buffer)?;
        self.1.set(self.1.get() + count);
        Ok(count)
    }
}

impl Seek for Counting<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

#[test]
fn reading_stops_when_a_blob_exceeds_its_size() {
    let big = vec![7; 4 * 1024 * 1024];
    let mut manifest = sample_with("/parts/0/attachments/0/size", json!(100_000));
    set(
        &mut manifest,
        "/parts/0/attachments/0/sha256",
        json!(sha256_hex(&big)),
    );
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, content) in [
        ("manifest.json", manifest.to_string().as_bytes()),
        (&blob_name(&big), &big),
        (&blob_name(SHEET), SHEET),
    ] {
        archive.start_file(name, stored).unwrap();
        archive.write_all(content).unwrap();
    }
    let read = Cell::new(0);
    let mut package = Package::open(Counting(archive.finish().unwrap(), &read)).unwrap();
    read.set(0);
    let mut copy = Vec::new();
    let error = package
        .blobs
        .copy(&sha256_hex(&big), &mut copy)
        .unwrap_err();
    assert_invalid(&error, "/parts/0/attachments/0/size");
    assert!(copy.len() <= 100_000);
    assert!(read.get() < 1024 * 1024, "{}", read.get());
}

#[test]
fn blob_contents_are_verified() {
    let other = b"solid lamQ";
    let manifest = sample().to_string();
    for (content, field) in [(&other[..], "sha256"), (&MODEL[1..], "size")] {
        let bytes = zip_entries([
            ("manifest.json", manifest.as_bytes()),
            (&*blob_name(MODEL), content),
            (&*blob_name(SHEET), SHEET),
        ]);
        let error = open(bytes)
            .unwrap()
            .blobs
            .copy(&sha256_hex(MODEL), &mut Vec::new())
            .unwrap_err();
        assert_invalid(&error, &format!("/parts/0/attachments/0/{field}"));
    }

    // A data stream that does not decompress.
    let mut bytes = package_of(manifest.as_bytes());
    patch(&mut bytes, &blob_name(MODEL), 30 + 70, 38, &[0xff, 0xff]);
    let error = open(bytes)
        .unwrap()
        .blobs
        .copy(&sha256_hex(MODEL), &mut Vec::new())
        .unwrap_err();
    assert_invalid(&error, "/parts/0/attachments/0/sha256");
}

/// A destination that is full.
struct Full;

impl Write for Full {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("full"))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Seek for Full {
    fn seek(&mut self, _: SeekFrom) -> std::io::Result<u64> {
        Ok(0)
    }
}

#[test]
fn a_destination_that_fails_is_an_io_error() {
    let mut package = open_manifest(&sample()).unwrap();
    let error = package
        .blobs
        .copy(&sha256_hex(MODEL), &mut Full)
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Io);
    let error = write_package(&package.manifest, sample_blob, Full).unwrap_err();
    assert_eq!(error.code(), ErrorCode::Io);
}

#[test]
fn a_store_that_does_not_match_the_manifest_is_internal() {
    let manifest = open_manifest(&sample()).unwrap().manifest;
    for content in [&b"solid lamQ"[..], b"short", b"much longer than it was"] {
        let open_blob = |_: &str| Ok(content);
        let error = write_package(&manifest, open_blob, Cursor::new(Vec::new())).unwrap_err();
        assert_eq!(error.code(), ErrorCode::Internal);
    }
}

#[test]
fn the_writer_refuses_what_a_reader_rejects() {
    #[track_caller]
    fn refused(field: &str, change: impl FnOnce(&mut Manifest)) {
        let mut manifest = open_manifest(&sample()).unwrap().manifest;
        change(&mut manifest);
        let mut to = Cursor::new(Vec::new());
        let open_blob = |_: &str| -> Result<&[u8]> { panic!("a blob was opened") };
        let error = write_package(&manifest, open_blob, &mut to).unwrap_err();
        assert_eq!(error.code(), ErrorCode::InvalidInput, "{error}");
        assert_eq!(error.details()["field"], field, "{error}");
        assert!(error.message().contains(field) || field == "attachments");
        assert!(to.into_inner().is_empty());
    }

    refused("manifest.json", |manifest| {
        manifest.package.description = "a".repeat(64 * 1024 * 1024);
    });
    refused("/parts", |manifest| {
        let part = manifest.parts.remove(1);
        manifest.parts = (0..10_001)
            .map(|n| ManifestPart {
                id: uuid(n).parse().unwrap(),
                ..part.clone()
            })
            .collect();
    });
    // 250 parts with 200 different files each, and the manifest.
    refused("attachments", |manifest| {
        let mut part = manifest.parts.remove(0);
        part.mpn = None;
        part.offers.clear();
        let file = part.attachments.remove(0);
        manifest.parts = (0..250)
            .map(|p| ManifestPart {
                id: uuid(p).parse().unwrap(),
                attachments: (0..200)
                    .map(|a| ManifestAttachment {
                        id: uuid(p * 200 + a).parse().unwrap(),
                        filename: a.to_string(),
                        sha256: format!("{:064x}", p * 200 + a),
                        ..file.clone()
                    })
                    .collect(),
                ..part.clone()
            })
            .collect();
    });
    refused("/parts/0/attachments/0/size", |manifest| {
        manifest.parts[0].attachments[0].size = 256 * 1024 * 1024 + 1;
    });
    refused("/parts/0/attachments/8/size", |manifest| {
        let file = manifest.parts[0].attachments[0].clone();
        manifest.parts[0].attachments = (0..9)
            .map(|n| ManifestAttachment {
                id: uuid(n).parse().unwrap(),
                filename: n.to_string(),
                size: 256 * 1024 * 1024,
                sha256: format!("{n:064x}"),
                ..file.clone()
            })
            .collect();
    });
    refused("/version", |manifest| manifest.version = 2);
    refused("/package/id", |manifest| manifest.package.id.clear());
    refused("/parts/0/name", |manifest| manifest.parts[0].name.clear());
    refused("/parts/0/dimensions/length_mm", |manifest| {
        manifest.parts[0].dimensions.length_mm = Some(-1.0);
    });
    refused("/parts/1/id", |manifest| {
        manifest.parts[1].id = manifest.parts[0].id;
    });
}

#[test]
fn privacy_warnings_count_what_may_say_too_much() {
    let mut manifest = open_manifest(&sample()).unwrap().manifest;
    manifest.parts[0].extra = manifest.parts[1].extra.clone();
    assert_eq!(manifest.parts[0].extra.as_str(), "{}");
    assert_eq!(privacy_warnings(&manifest), Vec::<String>::new());

    manifest.parts[0].notes = "bought for Q3".to_owned();
    manifest.parts[1].extra = Extra::from(serde_json::Map::from_iter([("a".to_owned(), json!(1))]));
    manifest.parts[0].offers[0].url = Some("https://example.com/#a?b".to_owned());
    let warnings = privacy_warnings(&manifest);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].starts_with("2 of the parts"), "{warnings:?}");

    manifest.parts[0].offers[0].url = Some("https://example.com/?session=1".to_owned());
    let warnings = privacy_warnings(&manifest);
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings[1].starts_with("1 of the listing URLs"),
        "{warnings:?}"
    );
}

/// Reads all there is; anything but success must be `package_invalid`.
fn read_all(bytes: Vec<u8>) -> Result<(), TestCaseError> {
    let result = open(bytes).and_then(|mut package| {
        for part in &package.manifest.parts {
            for attachment in &part.attachments {
                package.blobs.copy(&attachment.sha256, &mut Vec::new())?;
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        prop_assert_eq!(error.code(), ErrorCode::PackageInvalid, "{}", error);
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        read_all([b"PK\x05\x06", &bytes[..]].concat())?;
        read_all(bytes)?;
    }

    #[test]
    fn damaged_packages_never_panic(
        stored in any::<bool>(),
        flips in prop::collection::vec((any::<prop::sample::Index>(), 1..=u8::MAX), 1..8),
    ) {
        let manifest = sample().to_string();
        // Stored, the damage reaches the manifest; deflated, mostly the decompressor.
        let method = if stored { CompressionMethod::Stored } else { CompressionMethod::Deflated };
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in [
            ("manifest.json", manifest.as_bytes()),
            (&blob_name(MODEL), MODEL),
            (&blob_name(SHEET), SHEET),
        ] {
            archive.start_file(name, SimpleFileOptions::default().compression_method(method)).unwrap();
            archive.write_all(content).unwrap();
        }
        let mut bytes = archive.finish().unwrap().into_inner();
        for (at, flip) in &flips {
            let at = at.index(bytes.len());
            bytes[at] ^= flip;
        }
        read_all(bytes)?;
    }

    // Otherwise the next export would cut the suffix off again.
    #[test]
    fn suffixed_names_are_safe(
        stem in "\\PC{0,130}",
        extension in "(\\.[a-z0-9 é部]{0,130})?",
        number in 2..=200_u32,
    ) {
        let name = safe_filename(&format!("{stem}{extension}"));
        let suffixed = manifest::with_suffix(&name, number);
        prop_assert_eq!(&safe_filename(&suffixed), &suffixed);
        let suffix = format!("-{number}");
        prop_assert!(suffixed.contains(&suffix), "{}", suffixed);
    }

    // Past the checksum of the archive, where a flip would end otherwise.
    #[test]
    fn damaged_manifests_never_panic(
        flips in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..4),
    ) {
        let mut bytes = sample().to_string().into_bytes();
        for (at, byte) in &flips {
            let at = at.index(bytes.len());
            bytes[at] = *byte;
        }
        if let Err(error) = manifest::parse(&bytes) {
            prop_assert_eq!(error.code(), ErrorCode::PackageInvalid);
        }
    }
}

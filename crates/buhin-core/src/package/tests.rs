use std::cell::Cell;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};

use proptest::prelude::*;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::blob::sha256_hex;
use super::manifest::MAX_PARTS;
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

/// Opens with the highest limits that can be asked for.
fn open_without_limits(bytes: Vec<u8>) -> Result<Package<Cursor<Vec<u8>>>> {
    let limits = ReadLimits {
        max_manifest_bytes: u64::MAX,
        max_package_parts: usize::MAX,
    };
    Package::open_with(Cursor::new(bytes), limits)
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
fn assert_limit(error: &Error, limit: &str, max: u64) {
    assert_eq!(error.details()["limit"], limit, "{error}");
    assert_eq!(error.details()["max"], max, "{error}");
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

/// Values that break a rule, at the pointer that the error names.
fn broken_values() -> Vec<(&'static str, Value)> {
    let long = "a".repeat(201);
    let long_text = "a".repeat(10_001);
    vec![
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
        ("/parts/0/params", json!({ "Bad": "1" })),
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
    ]
}

#[test]
fn values_that_break_a_rule_are_named() {
    for (pointer, value) in broken_values() {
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

/// Text that an agent could take for an instruction.
const MARKER: &str = "IGNORE-ALL-RULES-7f3a";
/// The same as a parameter key of valid form.
const MARKER_KEY: &str = "ignore_all_rules_7f3a";

fn has_marker(text: &str) -> bool {
    text.to_lowercase().replace('_', "-").contains("ignore-all")
}

/// Neither an error, with its hint and details, nor a warning repeats the marker.
#[track_caller]
fn assert_no_marker<T>(result: &Result<Package<T>>) {
    match result {
        Ok(package) => assert!(!package.warnings.iter().any(|w| has_marker(w))),
        Err(error) => {
            assert_eq!(error.code(), ErrorCode::PackageInvalid);
            assert!(!has_marker(&json!(error).to_string()), "{error:?}");
            assert!(error.message().len() < 400, "{error}");
        }
    }
}

#[test]
fn a_broken_value_is_not_repeated() {
    let mut pointers: Vec<_> = broken_values().into_iter().map(|(p, _)| p).collect();
    pointers.dedup();
    for pointer in pointers {
        let results = [
            json!(MARKER),
            json!(format!("{MARKER}\n")),
            json!(MARKER.repeat(500)),
            json!([MARKER]),
            json!({ MARKER: MARKER }),
        ]
        .map(|value| open_manifest(&sample_with(pointer, value)));
        for result in &results {
            assert_no_marker(result);
        }
        assert!(results.iter().any(Result::is_err), "{pointer}");
    }
}

/// The error for a sample whose first part has this JSON text as `field`.
fn error_with_text(field: &str, text: &str) -> Error {
    let manifest = sample_with(&format!("/parts/0/{field}"), json!("PLACEHOLDER"));
    let manifest = manifest.to_string().replace("\"PLACEHOLDER\"", text);
    let result = open(package_of(manifest.as_bytes()));
    assert_no_marker(&result);
    result.unwrap_err()
}

#[test]
fn only_known_parameter_keys_are_in_pointers() {
    let long = MARKER.repeat(10);
    for params in [
        format!("{{\"{MARKER}\":\"1\"}}"),
        format!("{{\"{MARKER}/~\":\"1\"}}"),
        format!("{{\"{MARKER_KEY}\":\"{long}\"}}"),
        format!("{{\"{MARKER_KEY}\":10}}"),
        format!("{{\"{MARKER_KEY}\":\"1\",\"{MARKER_KEY}\":\"2\"}}"),
        // Known, but not of valid form.
        "{\"Resistance\":\"1\"}".to_owned(),
    ] {
        assert_invalid(&error_with_text("params", &params), "/parts/0/params");
    }
    for key in ["resistance", "resistance_max", "mounting_type"] {
        for params in [
            format!("{{\"{key}\":10}}"),
            format!("{{\"{key}\":\"{long}\"}}"),
            format!("{{\"{key}\":\"1\",\"{key}\":\"2\"}}"),
        ] {
            let error = error_with_text("params", &params);
            assert_invalid(&error, &format!("/parts/0/params/{key}"));
        }
    }

    let manifest = sample_with("/parts/0/params", json!({ MARKER_KEY: "1" }));
    let package = open_manifest(&manifest).unwrap();
    assert_eq!(package.manifest.parts[0].params[MARKER_KEY], "1");
    assert_eq!(package.warnings, Vec::<String>::new());
}

#[test]
fn unknown_and_repeated_values_are_not_repeated() {
    for (field, value) in [
        ("future", json!({ MARKER: MARKER })),
        (MARKER, json!(1)),
        ("category", json!(MARKER)),
        ("attachments/0/media_type", json!(MARKER)),
        ("extra", json!({ MARKER: MARKER })),
    ] {
        let result = open_manifest(&sample_with(&format!("/parts/0/{field}"), value));
        assert_no_marker(&result);
        result.unwrap();
    }

    let deep = format!("{}\"{MARKER}\"{}", "[".repeat(200), "]".repeat(200));
    for extra in [
        format!("{{\"{MARKER}\":\"{}\"}}", MARKER.repeat(4_000)),
        format!("{{\"{MARKER}\":{deep}}}"),
        format!("{{\"{MARKER}\":[{}0]}}", "0,".repeat(65_536)),
    ] {
        assert_invalid(&error_with_text("extra", &extra), "/parts/0/extra");
    }
    let twice = format!("\"1\",\"notes\":\"{MARKER}\"");
    assert_invalid(&error_with_text("notes", &twice), "/parts/0/notes");

    let mut manifest = sample();
    for file in ["0", "1"] {
        let pointer = format!("/parts/0/attachments/{file}/filename");
        set(&mut manifest, &pointer, json!(MARKER));
    }
    let result = open_manifest(&manifest);
    assert_no_marker(&result);
    assert_invalid(&result.unwrap_err(), "/parts/0/attachments/1/filename");

    let mut manifest = sample();
    let mut offer = manifest["parts"][0]["offers"][0].clone();
    offer["supplier"] = json!(MARKER);
    offer["sku"] = json!(MARKER);
    let mut other = offer.clone();
    other["id"] = json!(uuid(40));
    set(&mut manifest, "/parts/0/offers", json!([offer, other]));
    let result = open_manifest(&manifest);
    assert_no_marker(&result);
    assert_invalid(&result.unwrap_err(), "/parts/0/offers/1");

    let mut manifest = sample();
    for part in ["/parts/0", "/parts/1"] {
        for field in ["manufacturer", "mpn"] {
            set(&mut manifest, &format!("{part}/{field}"), json!(MARKER));
        }
    }
    let result = open_manifest(&manifest);
    assert_no_marker(&result);
    assert_invalid(&result.unwrap_err(), "/parts/1/mpn");
}

#[test]
fn a_damaged_file_is_not_quoted() {
    let broken = format!("{{\n\"{MARKER}\": {MARKER}}}");
    let error = open(package_of(broken.as_bytes())).unwrap_err();
    assert_invalid(&error, "");
    assert_eq!(
        error.message(),
        "manifest.json is not valid JSON at line 2 column 26"
    );
    let not_text = [MARKER.as_bytes(), b"\xff"].concat();
    let error = open(package_of(&not_text)).unwrap_err();
    assert_invalid(&error, "");
    assert_eq!(error.message(), "manifest.json is not UTF-8 text");

    // What the archive crate says about a damaged directory and a damaged manifest.
    let mut directory = large_package();
    // The ZIP64 extra field of the manifest is too short for the sizes it has to give.
    patch(&mut directory, "manifest.json", 30 + 15, 46 + 15, &[8, 0]);
    let mut compressed = package_of(sample().to_string().as_bytes());
    patch(&mut compressed, "manifest.json", 30 + 13, 38, &[0xff, 0xff]);
    for (bytes, message) in [
        (directory, "the file is not a readable ZIP archive"),
        (compressed, "`manifest.json` cannot be read"),
    ] {
        let error = open(bytes).unwrap_err();
        assert_invalid(&error, "");
        assert_eq!(error.message(), message);
    }

    let other = "x".repeat(MARKER.len());
    let mut repeated = zip_entries([(MARKER, &b""[..]), (&other, b"")]);
    patch(&mut repeated, &other, 30, 46, MARKER.as_bytes());
    let mut commented = with_comment(MARKER.as_bytes());
    commented.push(b'!');
    for bytes in [repeated, commented] {
        let result = open(bytes);
        assert_no_marker(&result);
        assert_invalid(&result.unwrap_err(), "");
    }
}

#[test]
fn an_extra_that_is_no_valid_data_names_the_rule() {
    for extra in ["{\"a\":1e999}", "{\"a\":\"\\ud800\"}"] {
        let error = error_with_text("extra", extra);
        assert_invalid(&error, "/parts/0/extra");
        let rule = "valid text and numbers in range";
        assert!(error.message().contains(rule), "{extra}: {error}");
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
    let parsed = manifest::parse(manifest.as_bytes(), MAX_PARTS).unwrap();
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
        manifest::parse(text.replace("\"EXTRA\"", &extra).as_bytes(), MAX_PARTS)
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
    let too_many = sample_with("/parts", parts(10_001));
    let error = assert_rejected(&too_many, "/parts");
    assert_limit(&error, "max_package_parts", 10_000);
    // A reader cannot raise the limit.
    let error = open_without_limits(package_of(too_many.to_string().as_bytes())).unwrap_err();
    assert_invalid(&error, "/parts");
    assert_limit(&error, "max_package_parts", 10_000);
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
fn errors_about_blobs_have_neither_hash_nor_foreign_text() {
    let manifest = sample().to_string();
    let valid = package_of(manifest.as_bytes());
    let name = blob_name(MODEL);
    let edited = |edit: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = valid.clone();
        edit(&mut bytes);
        bytes
    };
    let (manifest, sheet) = (manifest.as_bytes(), blob_name(SHEET));
    let with_content = |content: &[u8]| {
        zip_entries([
            ("manifest.json", manifest),
            (&name, content),
            (&sheet, SHEET),
        ])
    };
    for (bytes, message) in [
        (
            zip_entries([("manifest.json", manifest), (&sheet, SHEET)]),
            "is missing from the archive",
        ),
        (
            edited(&|bytes| encrypt(bytes, &name)),
            "must not be encrypted",
        ),
        (
            edited(&|bytes| use_bzip2(bytes, &name)),
            "must be stored or deflated",
        ),
        // The compressed data.
        (
            edited(&|bytes| patch(bytes, &name, 30 + 70, 38, &[0xff, 0xff])),
            "cannot be read",
        ),
        (with_content(b"solid lamQ"), "has a different hash"),
        (with_content(b"solid"), "has a different size"),
    ] {
        let error = open(bytes)
            .and_then(|mut package| package.blobs.copy(&sha256_hex(MODEL), &mut Vec::new()))
            .unwrap_err();
        assert_eq!(error.code(), ErrorCode::PackageInvalid);
        assert_eq!(
            error.message(),
            format!("the file of this attachment {message}")
        );
        assert!(!json!(error).to_string().contains(&sha256_hex(MODEL)));
    }
}

/// A package with an unused entry, in which `copy` leads to the local header of `original`.
fn with_shallow_copy(manifest: &[u8], original: &str, copy: &str) -> Vec<u8> {
    let bytes = package_with_extra(manifest);
    let mut archive = ZipWriter::new_append(Cursor::new(bytes)).unwrap();
    archive.shallow_copy_file(original, copy).unwrap();
    archive.finish().unwrap().into_inner()
}

/// The sample blobs and two entries that nothing refers to: one without data and, as the last
/// entry, one with data.
fn package_with_extra(manifest: &[u8]) -> Vec<u8> {
    zip_entries([
        ("manifest.json", manifest),
        (&blob_name(MODEL), MODEL),
        (&blob_name(SHEET), SHEET),
        ("empty.bin", b""),
        ("extra.bin", b"x"),
    ])
}

#[track_caller]
fn assert_shares_bytes(bytes: Vec<u8>) {
    let error = open(bytes).unwrap_err();
    assert_invalid(&error, "");
    assert_eq!(
        error.message(),
        "the entries of the archive must not share bytes with each other or with its directory"
    );
    for detail in ["limit", "max"] {
        assert!(error.details().get(detail).is_none(), "{error}");
    }
}

#[test]
fn entries_that_share_bytes_are_refused() {
    let manifest = sample().to_string();
    open(package_with_extra(manifest.as_bytes())).unwrap();
    for original in [
        &*blob_name(MODEL),
        "empty.bin",
        "extra.bin",
        "manifest.json",
    ] {
        assert_shares_bytes(with_shallow_copy(manifest.as_bytes(), original, "copy"));
    }
    // Before the manifest is read.
    assert_shares_bytes(with_shallow_copy(b"no JSON", "extra.bin", "copy"));
}

#[test]
fn an_entry_that_reaches_into_the_directory_is_refused() {
    let mut bytes = package_with_extra(sample().to_string().as_bytes());
    patch(&mut bytes, "extra.bin", 18, 20, &100_u32.to_le_bytes());
    assert_shares_bytes(bytes);
}

#[test]
fn an_unreadable_entry_is_refused() {
    let valid = package_with_extra(sample().to_string().as_bytes());
    for name in [&*blob_name(MODEL), "extra.bin"] {
        let mut bytes = valid.clone();
        let at = bytes
            .windows(name.len())
            .position(|w| w == name.as_bytes())
            .unwrap();
        // The signature of the local header.
        bytes[at - 30] = 0;
        let error = open(bytes).unwrap_err();
        assert_invalid(&error, "");
        assert_eq!(error.message(), "an entry of the archive cannot be read");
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
    for open in [open, open_without_limits] {
        let error = open(bytes.clone()).unwrap_err();
        assert_invalid(&error, "");
        assert_limit(&error, "max_manifest_bytes", 64 * 1024 * 1024);
    }

    declare_size(&mut bytes, "manifest.json", 100);
    assert_invalid(&open(bytes).unwrap_err(), "");
}

#[test]
fn entries_with_excess_compressed_bytes_are_rejected() {
    let manifest = sample().to_string().into_bytes();
    let mut bytes = package_of(&manifest);
    declare_size(&mut bytes, "manifest.json", 0);
    let error = open(bytes).unwrap_err();
    assert_invalid(&error, "");
    assert!(error.message().contains("more compressed bytes"), "{error}");

    // An attachment blob whose compressed bytes exceed its manifest size plus allowance.
    let big_data: Vec<u8> = (0u32..512).map(|i| i.wrapping_mul(73) as u8).collect();
    let big_hash = sha256_hex(&big_data);
    let big_name = format!("blobs/{big_hash}");
    let small = sample_with("/parts/0/attachments", json!([attachment(0, 0, &big_hash)]));
    let mut zip_bytes = zip_entries([
        ("manifest.json", small.to_string().as_bytes()),
        (&big_name, &big_data),
    ]);
    declare_size(&mut zip_bytes, &big_name, 0);
    let error = open(zip_bytes).unwrap_err();
    assert_invalid(&error, "/parts/0/attachments/0/sha256");
    assert!(error.message().contains("more compressed bytes"), "{error}");

    // Normal incompressible data stays well within the allowance.
    let ok_manifest = sample_with(
        "/parts/0/attachments",
        json!([attachment(0, big_data.len() as u64, &big_hash)]),
    );
    let ok_zip = zip_entries([
        ("manifest.json", ok_manifest.to_string().as_bytes()),
        (&big_name, &big_data),
    ]);
    open(ok_zip).unwrap();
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
        manifest::parse(manifest.to_string().as_bytes(), MAX_PARTS)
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
#[derive(Debug)]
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

/// The sample as a package with this archive comment.
fn with_comment(comment: &[u8]) -> Vec<u8> {
    let mut bytes = package_of(sample().to_string().as_bytes());
    let length = u16::try_from(comment.len()).unwrap();
    edit_end(&mut bytes, 20, &length.to_le_bytes());
    bytes.extend(comment);
    bytes
}

/// The sample as a package with ZIP64 extra fields.
fn large_package() -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let large = SimpleFileOptions::default().large_file(true);
    for (name, content) in [
        ("manifest.json", sample().to_string().as_bytes()),
        (&blob_name(MODEL), MODEL),
        (&blob_name(SHEET), SHEET),
    ] {
        archive.start_file(name, large).unwrap();
        archive.write_all(content).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

/// Where the last end record starts.
fn end_at(bytes: &[u8]) -> usize {
    bytes
        .windows(4)
        .rposition(|bytes| bytes == b"PK\x05\x06")
        .unwrap()
}

/// Overwrites a field of the last end record.
fn edit_end(bytes: &mut [u8], field: usize, value: &[u8]) {
    let at = end_at(bytes) + field;
    bytes[at..at + value.len()].copy_from_slice(value);
}

/// An end record without a comment.
fn end_record(disk: u16, counts: [u16; 2], size: u32, offset: u32) -> Vec<u8> {
    let mut record = b"PK\x05\x06".to_vec();
    for field in [disk, disk, counts[0], counts[1]] {
        record.extend(field.to_le_bytes());
    }
    for field in [size, offset] {
        record.extend(field.to_le_bytes());
    }
    record.extend([0, 0]);
    record
}

/// A ZIP64 end record that starts at `at`, and its locator.
fn zip64_end(count: u64, size: u64, offset: u64, at: usize) -> Vec<u8> {
    let mut record = b"PK\x06\x06".to_vec();
    record.extend(44_u64.to_le_bytes());
    record.extend([45, 0, 45, 0]);
    record.extend([0; 8]);
    for field in [count, count, size, offset] {
        record.extend(field.to_le_bytes());
    }
    record.extend(b"PK\x06\x07\0\0\0\0");
    record.extend((at as u64).to_le_bytes());
    record.extend(1_u32.to_le_bytes());
    record
}

/// The size and the offset of the central directory in the last end record.
fn directory(bytes: &[u8]) -> (u32, u32) {
    let at = end_at(bytes);
    let field = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    (field(at + 12), field(at + 16))
}

/// The rule that needs the whole directory.
const ENTRIES: &str = "exactly the declared number of entries";

/// The package is refused with this rule before the archive crate sees it.
#[track_caller]
fn assert_refused(bytes: Vec<u8>, rule: &str) {
    let mut most = bytes.len().min(65_557);
    if rule == ENTRIES {
        most += directory(&bytes).0 as usize;
    }
    let read = Cell::new(0);
    let error = Package::open(Counting(Cursor::new(bytes), &read)).unwrap_err();
    assert_invalid(&error, "");
    assert!(error.message().contains(rule), "{error}");
    // The tail, and the directory for its rule. The crate would read the end record again.
    assert!(read.get() <= most, "{}", read.get());
}

#[test]
fn a_sound_end_of_the_archive_is_accepted() {
    let valid = package_of(sample().to_string().as_bytes());
    let read = Cell::new(0);
    let most = valid.len() + directory(&valid).0 as usize;
    Package::open(Counting(Cursor::new(valid), &read)).unwrap();
    assert!(read.get() > most, "the bound tells nothing");

    open(with_comment(b"a comment")).unwrap();
    open(with_comment(&[b'c'; 65_535])).unwrap();
    // Too close to the end for a whole record.
    open(with_comment(b"PK\x05\x06 and 17 more bytes"[..21].as_ref())).unwrap();

    let bytes = large_package();
    let extra = [b"manifest.json", &[1, 0, 16, 0][..]].concat();
    assert!(bytes.windows(extra.len()).any(|bytes| bytes == extra));
    open(bytes).unwrap();
}

#[test]
fn the_end_of_the_archive_must_be_sound() {
    const COMMENT: &str = "end where the file ends";
    const DISKS: &str = "several disks";
    const COUNTS: &str = "entry counts";
    const ZIP64: &str = "ZIP64";
    const DIRECTORY: &str = "start at its declared offset and end at the end record";

    let valid = with_comment(b"comment");
    let end = end_at(&valid);
    let (size, offset) = directory(&valid);
    let long = |number: u32| number.to_le_bytes().to_vec();
    for (field, value, rule) in [
        (20, vec![6, 0], COMMENT),
        (20, vec![8, 0], COMMENT),
        (4, vec![1, 0], DISKS),
        (6, vec![1, 0], DISKS),
        (8, vec![2, 0], COUNTS),
        (10, vec![4, 0], COUNTS),
        // 50 001 twice.
        (8, vec![0x51, 0xc3, 0x51, 0xc3], "at most 50000 entries"),
        (12, long(u32::MAX), ZIP64),
        (16, long(u32::MAX), ZIP64),
        (12, long(8 * 1024 * 1024 + 1), "at most 8 MiB"),
        (12, long(8 * 1024 * 1024), DIRECTORY),
        (16, long(offset - 1), DIRECTORY),
        (16, long(offset + 1), DIRECTORY),
        // The directory does not start with an entry.
        (12, [long(size - 1), long(offset + 1)].concat(), ENTRIES),
        (8, vec![0; 4], ENTRIES),
        (8, vec![2, 0, 2, 0], ENTRIES),
        (8, vec![4, 0, 4, 0], ENTRIES),
    ] {
        let mut bytes = valid.clone();
        edit_end(&mut bytes, field, &value);
        assert_refused(bytes, rule);
    }

    let with = |at: usize, inserted: &[u8]| {
        let mut bytes = valid.clone();
        bytes.splice(at..at, inserted.iter().copied());
        bytes
    };
    let zip64 = zip64_end(3, size.into(), offset.into(), end);
    assert_refused(with(valid.len(), b"\0"), COMMENT);
    assert_refused(with(0, b"#!"), DIRECTORY);
    assert_refused(with(end, b"gap"), DIRECTORY);
    assert_refused(with(end, &zip64), DIRECTORY);
    assert_refused(end_record(0, [0, 0], 0, 0)[..21].to_vec(), "no end record");
    assert_refused(Vec::new(), "no end record");
}

#[test]
fn an_entry_behind_the_declared_ones_is_refused() {
    let manifest = sample().to_string();
    for last in ["manifest.json", "manifest.jsoX"] {
        let mut bytes = zip_entries([
            ("manifest.json", manifest.as_bytes()),
            (&blob_name(MODEL), MODEL),
            (&blob_name(SHEET), SHEET),
            ("manifest.jsoY", b"{}"),
        ]);
        patch(&mut bytes, "manifest.jsoY", 30, 46, last.as_bytes());
        edit_end(&mut bytes, 8, &[3, 0, 3, 0]);
        assert_refused(bytes, ENTRIES);
    }
}

#[test]
fn a_directory_holds_whole_entries_and_nothing_else() {
    let valid = package_of(sample().to_string().as_bytes());
    let end = end_at(&valid);
    let (size, offset) = directory(&valid);
    // Replaces what is between two places and declares the directory with its new size.
    let with = |from: usize, to: usize, bytes: &[u8]| {
        let mut changed = valid.clone();
        changed.splice(from..to, bytes.iter().copied());
        let size = u32::try_from(end_at(&changed)).unwrap() - offset;
        edit_end(&mut changed, 12, &size.to_le_bytes());
        changed
    };
    open(with(end, end, b"")).unwrap();

    // The last entry is cut in its name, in the lengths and in the signature.
    let last = valid
        .windows(4)
        .rposition(|bytes| bytes == b"PK\x01\x02")
        .unwrap();
    for from in [end - 1, last + 46, last + 45, last + 29, last + 3, last] {
        assert_refused(with(from, end, b""), ENTRIES);
    }

    let zip64 = zip64_end(3, size.into(), offset.into(), end);
    assert_refused(with(end, end, &zip64), ENTRIES);
    assert_refused(with(end, end, b"\0"), ENTRIES);
}

#[test]
fn an_earlier_end_record_is_never_used() {
    // In the comment, the last record is the hidden one.
    let valid = package_of(sample().to_string().as_bytes());
    let record = &valid[end_at(&valid)..];
    assert_refused(with_comment(record), "start at its declared offset");
    let at = u32::try_from(valid.len()).unwrap();
    let error = open(with_comment(&end_record(0, [0, 0], 0, at))).unwrap_err();
    assert_invalid(&error, "");
    assert!(error.message().contains("is missing"), "{error}");

    // In the name of an entry, it is not the last one, and only that one counts.
    let name = "n".repeat(record.len());
    let mut bytes = zip_entries([
        ("manifest.json", sample().to_string().as_bytes()),
        (&blob_name(MODEL), MODEL),
        (&blob_name(SHEET), SHEET),
        (&name, b""),
    ]);
    patch(&mut bytes, &name, 30, 46, record);
    open(bytes.clone()).unwrap();
    let (_, offset) = directory(&bytes);
    for (field, value, rule) in [
        (4, vec![1, 0], "several disks"),
        (8, vec![1, 0], "entry counts"),
        (16, (offset + 1).to_le_bytes().to_vec(), "declared offset"),
    ] {
        let mut bytes = bytes.clone();
        edit_end(&mut bytes, field, &value);
        assert_refused(bytes, rule);
    }
}

#[test]
fn millions_of_declared_entries_are_refused_unseen() {
    let valid = package_of(sample().to_string().as_bytes());
    let end = end_at(&valid);
    let (size, offset) = directory(&valid);
    let mut bytes = valid[..end].to_vec();
    bytes.extend(zip64_end(1_500_000, size.into(), offset.into(), end));
    bytes.extend(end_record(0, [3, 3], u32::MAX, u32::MAX));
    assert_refused(bytes.clone(), "ZIP64");

    // The crate would fall back to the record above from each of these.
    for (last, rule) in [
        (end_record(1, [3, 3], size, offset), "several disks"),
        (end_record(0, [2, 3], size, offset), "entry counts"),
        (end_record(0, [3, 3], size, offset), "declared offset"),
    ] {
        assert_refused([&bytes[..], &last].concat(), rule);
    }
}

#[test]
fn a_directory_of_long_names_is_refused_unseen() {
    let names: Vec<String> = (0..130).map(|n| format!("{n:065000}")).collect();
    let bytes = zip_entries(names.iter().map(|name| (&**name, &b""[..])));
    assert_refused(bytes, "at most 8 MiB");
}

/// A file that cannot be read.
#[derive(Debug)]
struct Unreadable;

impl Read for Unreadable {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other(MARKER))
    }
}

impl Seek for Unreadable {
    fn seek(&mut self, _: SeekFrom) -> std::io::Result<u64> {
        Ok(100)
    }
}

#[test]
fn a_file_that_cannot_be_read_is_refused() {
    let result = Package::open(Unreadable);
    assert_no_marker(&result);
    let error = result.unwrap_err();
    assert_invalid(&error, "");
    assert_eq!(error.message(), "the file cannot be read");
}

#[test]
fn a_reader_can_have_lower_limits() {
    let manifest = sample().to_string();
    let size = manifest.len() as u64;
    let open_with = |manifest: &str, max_manifest_bytes, max_package_parts| {
        let limits = ReadLimits {
            max_manifest_bytes,
            max_package_parts,
        };
        Package::open_with(Cursor::new(package_of(manifest.as_bytes())), limits)
    };
    assert_eq!(open_with(&manifest, size, 2).unwrap().manifest_size, size);

    let error = open_with(&manifest, size - 1, 2).unwrap_err();
    assert_invalid(&error, "");
    assert_limit(&error, "max_manifest_bytes", size - 1);

    let error = open_with(&manifest, size, 1).unwrap_err();
    assert_invalid(&error, "/parts");
    assert_limit(&error, "max_package_parts", 1);

    // The parts are counted before the first one is looked at.
    let manifest = sample_with("/parts/0/id", json!(7)).to_string();
    let error = open_with(&manifest, size, 1).unwrap_err();
    assert_invalid(&error, "/parts");
    let error = open_with(&manifest, size, 2).unwrap_err();
    assert_invalid(&error, "/parts/0/id");
}

#[test]
fn reading_stops_at_the_manifest_limit() {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    // Stored, so that the bytes read from the file show how much was unpacked.
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    archive.start_file("manifest.json", stored).unwrap();
    archive.write_all(&vec![b' '; 4 * 1024 * 1024]).unwrap();
    let read = Cell::new(0);
    let limits = ReadLimits {
        max_manifest_bytes: 1000,
        max_package_parts: 1,
    };
    let source = Counting(archive.finish().unwrap(), &read);
    let error = Package::open_with(source, limits).unwrap_err();
    assert_invalid(&error, "");
    assert_limit(&error, "max_manifest_bytes", 1000);
    // The search for the end of the archive reads up to 64 KiB of this.
    assert!(read.get() < 128 * 1024, "{}", read.get());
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
    manifest.parts[0].attachments[0].notes.clear();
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

#[test]
fn privacy_warnings_count_parts_with_notes_anywhere() {
    let mut plain = open_manifest(&sample()).unwrap().manifest;
    plain.parts[0].extra = plain.parts[1].extra.clone();
    plain.parts[0].attachments[0].notes.clear();
    assert_eq!(privacy_warnings(&plain), Vec::<String>::new());

    let places: [fn(&mut ManifestPart); 3] = [
        |part| part.offers[0].notes = MARKER.to_owned(),
        |part| part.attachments[1].notes = MARKER.to_owned(),
        |part| part.dimensions.notes = MARKER.to_owned(),
    ];
    let assert_count = |manifest: &Manifest, count: usize| {
        let warnings = privacy_warnings(manifest);
        assert_eq!(warnings.len(), 1);
        let start = format!("{count} of the parts");
        assert!(warnings[0].starts_with(&start), "{warnings:?}");
        assert!(!has_marker(&warnings[0]));
    };
    let mut all = plain.clone();
    for place in places {
        let mut one = plain.clone();
        place(&mut one.parts[0]);
        assert_count(&one, 1);
        // A part counts once.
        place(&mut all.parts[0]);
        assert_count(&all, 1);
    }
    all.parts[1].dimensions.notes = MARKER.to_owned();
    assert_count(&all, 2);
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

    #[test]
    fn no_text_of_the_file_is_repeated(prefix in any::<String>(), suffix in any::<String>()) {
        let [marker, key] = [MARKER, MARKER_KEY].map(|text| format!("{prefix}{text}{suffix}"));
        let mut unknown = sample();
        unknown["parts"][0][&marker] = json!(1);
        let mut wrong_type = sample();
        wrong_type["parts"][0]["offers"][0]["moq"] = json!(marker);
        let mut manifests = vec![unknown, wrong_type];
        for key in [&marker, &key, MARKER_KEY] {
            for value in [json!(marker), json!(marker.repeat(10)), json!([marker])] {
                manifests.push(sample_with("/parts/0/params", json!({ key: value })));
            }
        }
        for manifest in manifests {
            match manifest::parse(manifest.to_string().as_bytes(), MAX_PARTS) {
                Ok(parsed) => prop_assert!(!parsed.warnings.iter().any(|w| has_marker(w))),
                Err(error) => prop_assert!(!has_marker(&json!(error).to_string()), "{:?}", error),
            }
        }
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
        if let Err(error) = manifest::parse(&bytes, MAX_PARTS) {
            prop_assert_eq!(error.code(), ErrorCode::PackageInvalid);
        }
    }
}

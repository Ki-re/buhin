#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use buhin_core::home;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use buhin_core::{Buhin, Error};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use common::{
    FOREIGN, add_part, add_project, call, call_standing_in, deepest_extra, fails, keyed,
    names_only, number, rejects, sql,
};

const MODEL: &[u8] = b"solid lamp";
const SHEET: &[u8] = b"%PDF-1.7 datasheet";
const MARKER: &str = "IGNORE-ALL-RULES-7f3a";
/// Sorts after every id that a store issues.
const LAST_ID: &str = "ffffffff-0000-7000-8000-000000000020";

/// A store.
struct Side {
    // Before `home`: an open database cannot be deleted on Windows.
    buhin: Buhin,
    home: TestHome,
}

impl Side {
    fn new() -> Self {
        let home = TestHome::new();
        let buhin = home.open();
        Self { home, buhin }
    }

    #[track_caller]
    fn call(&self, op: &str, input: Value) -> Value {
        call(&self.buhin, op, input).unwrap()
    }

    #[track_caller]
    fn part(&self, id: &str) -> Value {
        self.call("part_get", json!({"part_id": id}))["part"].take()
    }

    /// Everything the store says about its parts and their stock.
    fn dump(&self) -> Value {
        let conn = common::sqlite(&self.home);
        let mut statement = conn.prepare("SELECT id FROM parts ORDER BY seq").unwrap();
        let ids: Vec<String> = statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let parts: Vec<Value> = ids.iter().map(|id| self.part(id)).collect();
        json!([parts, self.call("stock_log", json!({}))])
    }

    fn blobs(&self) -> Vec<PathBuf> {
        let mut blobs: Vec<_> = fs::read_dir(home::blobs(self.home.home()))
            .unwrap()
            .flat_map(|dir| fs::read_dir(dir.unwrap().path()).unwrap())
            .map(|blob| blob.unwrap().path())
            .collect();
        blobs.sort();
        blobs
    }

    fn attach(&self, dir: &TempDir, part: &str, name: &str, content: &[u8], more: Value) {
        let path = dir.path().join(name);
        fs::write(&path, content).unwrap();
        let input = merged(json!({"part_id": part, "path": path}), more);
        self.call("attachment_add", input);
        fs::remove_file(path).unwrap();
    }

    /// Imports and checks that an inspection with the same input foretold it.
    #[track_caller]
    fn import(&self, path: &Path, more: Value) -> Value {
        let input = merged(json!({"path": path}), more);
        let (dump, blobs) = (self.dump(), self.blobs());
        let inspected = self.call("package_inspect", input.clone());
        assert_eq!((self.dump(), self.blobs()), (dump, blobs));

        let output = self.call("package_import", input);
        for (list, action) in [
            ("created", "create"),
            ("replaced", "replace"),
            ("skipped", "skip"),
            ("conflicts", "conflict"),
        ] {
            let foretold: Vec<_> = items(&inspected["parts"])
                .filter(|part| part["action"] == action)
                .map(|part| json!([part["name"], part["reason"]]))
                .collect();
            let done: Vec<_> = items(&output[list])
                .map(|part| json!([part["name"], part["reason"]]))
                .collect();
            assert_eq!(done, foretold, "{list}");
        }
        let foretold = items(&inspected["parts"]).filter(|part| part["action"] == "conflict");
        for (done, foretold) in items(&output["conflicts"]).zip(foretold) {
            assert_eq!(done["local"], foretold["local"]);
        }
        output
    }

    #[track_caller]
    fn export(&self, dir: &TempDir, more: Value) -> PathBuf {
        let input = merged(json!({"dest": dir.path(), "overwrite": true}), more);
        let output = self.call("package_export", input);
        PathBuf::from(output["path"].as_str().unwrap())
    }

    fn check(&self) {
        assert_eq!(
            fs::read_dir(home::tmp(self.home.home())).unwrap().count(),
            0
        );
        assert_store_consistent(self.home.home());
    }
}

fn items(list: &Value) -> impl Iterator<Item = &Value> {
    list.as_array().into_iter().flatten()
}

fn merged(mut object: Value, more: Value) -> Value {
    let more = more.as_object().unwrap().clone();
    object.as_object_mut().unwrap().extend(more);
    object
}

fn uuid(number: usize) -> String {
    format!("0193f1c0-0000-7000-8000-{number:012}")
}

fn sha256(content: &[u8]) -> String {
    let hash = Sha256::digest(content);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn part(number: usize, name: &str, more: Value) -> Value {
    let part = json!({"id": uuid(number), "name": name, "category": "other", "stock_unit": "pcs"});
    merged(part, more)
}

fn offer(number: usize, supplier: &str, sku: &str) -> Value {
    json!({
        "id": uuid(number), "supplier": supplier, "sku": sku, "currency": "USD", "pack_qty": 1,
        "moq": 1,
    })
}

fn attachment(number: usize, filename: &str, content: &[u8]) -> Value {
    json!({
        "id": uuid(number), "kind": "other", "filename": filename, "media_type": "text/plain",
        "size": content.len(), "sha256": sha256(content),
    })
}

fn manifest(parts: &[Value]) -> Value {
    json!({
        "format": "buhin-package", "version": 1,
        "package": {
            "id": uuid(999), "name": "Sample", "description": "", "author": "",
            "created_at": "2026-12-24T10:00:00.000Z", "generator": "test",
        },
        "parts": parts,
    })
}

/// Writes a package with this manifest and these entries.
fn write_entries(path: &Path, manifest: &Value, entries: &[(String, &[u8])]) {
    let mut archive = ZipWriter::new(File::create(path).unwrap());
    let manifest = manifest.to_string();
    let first = [("manifest.json".to_owned(), manifest.as_bytes())];
    for (name, content) in first.iter().chain(entries) {
        archive
            .start_file(name.as_str(), SimpleFileOptions::default())
            .unwrap();
        archive.write_all(content).unwrap();
    }
    archive.finish().unwrap();
}

/// Writes a package with these parts and the two sample files.
fn package(dir: &TempDir, parts: &[Value]) -> PathBuf {
    let path = dir.path().join("sample.buhin");
    let blobs = [MODEL, SHEET].map(|content| (format!("blobs/{}", sha256(content)), content));
    write_entries(&path, &manifest(parts), &blobs);
    path
}

/// The parts of a package as it was written, after the block that says what it is.
fn parts_of(path: &Path) -> Value {
    manifest_of(path)["parts"].take()
}

fn manifest_of(path: &Path) -> Value {
    let mut archive = ZipArchive::new(File::open(path).unwrap()).unwrap();
    let mut text = String::new();
    let mut entry = archive.by_name("manifest.json").unwrap();
    entry.read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn names(dir: &TempDir) -> Vec<String> {
    let entries = fs::read_dir(dir.path()).unwrap();
    entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

/// The names in a list of an import, in its order.
fn listed(output: &Value, list: &str) -> Vec<String> {
    items(&output[list])
        .map(|part| part["name"].as_str().unwrap().to_owned())
        .collect()
}

/// A store with a part that has everything and one that has next to nothing. Returns their ids.
fn sender(dir: &TempDir) -> (Side, [String; 2]) {
    let side = Side::new();
    let input = json!({
        "name": "4k7 0805 1% resistor", "category": "resistor", "description": "thick film",
        "manufacturer": "Yageo", "mpn": "RC0805FR-074K7L", "package": "0805",
        "location": "Drawer A3", "tags": ["smd", "part"],
        "dimensions": {
            "length_mm": 2.0, "width_mm": 1.25, "pin_count": 2, "notes": "without solder",
            "mounting_holes": [{"x_mm": 0.1, "y_mm": 1, "diameter_mm": 3.2}],
        },
        "params": {"R": "4k7", "tolerance": "1%", "gain": 100, "colour_code": "yellow"},
        "extra": {"bin": [1, null, {"a": 1.5}]}, "notes": "from the old lamp",
        "initial_stock": 250,
        "offers": [
            {
                "supplier": "LCSC", "sku": "C17414", "url": "https://example.com/C17414?ref=me",
                "currency": "USD", "pack_qty": 3, "moq": 100, "notes": "slow",
                "checked_at": "2026-12-20T00:00:00.000Z",
                "prices": [
                    {"min_qty": 100, "pack_price": "0.21"}, {"min_qty": 1000, "pack_price": "0.1"},
                ],
            },
            {"supplier": "Mouser", "currency": "EUR"},
        ],
    });
    let full = side.call("part_create", input)["part"]["id"].take();
    let full = full.as_str().unwrap().to_owned();
    let more = json!({"kind": "model3d", "notes": "Z up"});
    side.attach(dir, &full, "R_0805.step", MODEL, more);
    side.attach(
        dir,
        &full,
        "R_0805.pdf",
        SHEET,
        json!({"kind": "datasheet"}),
    );
    let bare = add_part(&side.buhin, "bare", 0);
    // The same content again is one entry of the archive.
    side.attach(dir, &bare, "copy.step", MODEL, json!({}));
    (side, [full, bare])
}

/// The part without what an import does not copy.
fn copied(mut part: Value) -> Value {
    let fields = part.as_object_mut().unwrap();
    for field in ["created_at", "updated_at", "on_hand", "location"] {
        fields.remove(field);
    }
    for file in fields["attachments"].as_array_mut().unwrap() {
        file.as_object_mut().unwrap().remove("created_at");
    }
    for list in ["offers", "attachments"] {
        if let Some(Value::Array(rows)) = fields.get_mut(list) {
            rows.sort_by_key(|row| row["id"].to_string());
        }
    }
    part
}

#[test]
fn a_copy_equals_the_original() {
    let dir = TempDir::new().unwrap();
    let (from, ids) = sender(&dir);
    let path = from.export(&dir, json!({"all": true, "include_stock": true}));

    let to = Side::new();
    let output = to.import(&path, json!({}));
    assert_eq!(listed(&output, "created"), ["4k7 0805 1% resistor", "bare"]);
    for id in &ids {
        let part = to.part(id);
        assert_eq!(copied(part.clone()), copied(from.part(id)));
        assert_eq!((&part["on_hand"], part.get("location")), (&json!(0), None));
    }
    assert_eq!(to.blobs().len(), 2);
    for (original, copy) in from.blobs().iter().zip(to.blobs()) {
        assert_eq!(original.file_name(), copy.file_name());
        assert_eq!(fs::read(original).unwrap(), fs::read(copy).unwrap());
    }
    // The search finds what was imported.
    let found = to.call("part_search", json!({"query": "C17414"}));
    assert_eq!(found["items"][0]["id"], json!(ids[0]));

    let stocked = Side::new();
    stocked.import(&path, json!({"stock": "apply"}));
    let full = stocked.part(&ids[0]);
    assert_eq!(
        (&full["on_hand"], &full["location"]),
        (&json!(250), &json!("Drawer A3"))
    );
    let log = stocked.call("stock_log", json!({}));
    assert_eq!(log["total"], 1, "no movement for a stock of zero");
    assert_eq!(log["items"][0]["reason"], "import");
    let again = stocked.export(
        &dir,
        json!({"all": true, "include_stock": true, "name": "b"}),
    );
    assert_eq!(parts_of(&again), parts_of(&path));
    for side in [from, to, stocked] {
        side.check();
    }
}

#[test]
fn importing_again_changes_nothing() {
    let dir = TempDir::new().unwrap();
    let (from, ids) = sender(&dir);
    let path = from.export(&dir, json!({"all": true, "include_stock": true}));
    let to = Side::new();
    to.import(&path, json!({"stock": "apply"}));
    let before = to.dump();
    for on_conflict in ["skip", "replace", "replace"] {
        let options = json!({"on_conflict": on_conflict, "stock": "apply"});
        let output = to.import(&path, options);
        let list = if on_conflict == "skip" {
            "skipped"
        } else {
            "replaced"
        };
        let listed: Vec<_> = items(&output[list]).map(|part| &part["part_id"]).collect();
        assert_eq!(listed, [&ids[0], &ids[1]]);
        if on_conflict == "skip" {
            assert_eq!(output["skipped"][0]["reason"], "exists");
        }
        assert_eq!(to.dump(), before, "{on_conflict}");
    }
    from.check();
    to.check();
}

#[test]
fn a_similar_part_is_imported_only_on_request() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let local = add_part(&side.buhin, "Lamp", 0);
    let listing = json!({
        "name": "x", "category": "other", "mpn": "L1",
        "offers": [{"supplier": "LCSC", "sku": "C1", "currency": "USD"}],
    });
    let listed_part = side.call("part_create", listing)["part"]["id"].take();
    let resistor = json!({
        "name": "mine", "category": "resistor", "package": "0805", "params": {"R": "4k7"},
    });
    let resistor = side.call("part_create", resistor)["part"]["id"].take();
    let same_value = json!({
        "category": "resistor", "package": "0805", "params": {"resistance": "4.7 kΩ"},
    });
    // Two parts of one package may look alike.
    let path = package(
        &dir,
        &[
            part(1, "lamp", json!({})),
            part(2, "new", json!({})),
            part(3, "new", json!({"offers": [offer(4, "lcsc", "c1")]})),
            part(5, "theirs", same_value),
        ],
    );
    let before = side.part(&local);
    for on_conflict in ["skip", "replace"] {
        let output = side.import(&path, json!({"on_conflict": on_conflict}));
        assert_eq!(
            output["conflicts"][0],
            json!({
                "name": "lamp", "reason": "similar", "local": [{"part_id": local, "name": "Lamp"}],
            })
        );
        let by_value = json!({
            "name": "theirs", "reason": "similar", "local": [{"part_id": resistor, "name": "mine"}],
        });
        assert_eq!(items(&output["conflicts"]).last(), Some(&by_value));
        assert_eq!(side.part(&local), before);
        if on_conflict == "skip" {
            assert_eq!(
                output["created"],
                json!([{"part_id": uuid(2), "name": "new"}])
            );
            assert_eq!(output["conflicts"][1]["local"][0]["part_id"], listed_part);
        }
    }
    let output = side.import(&path, json!({"allow_duplicates": true}));
    assert_eq!(listed(&output, "created"), ["lamp", "new", "theirs"]);
    assert_eq!(listed(&output, "skipped"), ["new"]);
    assert_eq!(side.part(&uuid(1))["name"], "lamp");
    assert_eq!(side.part(&local), before);
    side.check();
}

#[test]
fn a_part_that_is_similar_in_two_ways_is_listed_once() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let input = json!({
        "name": "Lamp", "category": "other",
        "offers": [{"supplier": "LCSC", "sku": "C1", "currency": "USD"}],
    });
    let local = side.call("part_create", input)["part"]["id"].take();
    let same = part(1, "lamp", json!({"offers": [offer(2, "LCSC", "C1")]}));
    let output = side.import(&package(&dir, &[same]), json!({}));
    let expected = json!([{
        "name": "lamp", "reason": "similar", "local": [{"part_id": local, "name": "Lamp"}],
    }]);
    assert_eq!(output["conflicts"], expected);
    side.check();
}

#[test]
fn parts_that_look_alike_are_listed_up_to_a_bound() {
    const COUNT: usize = 25;
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    // Every part has the same name and the same listings as the others.
    let alike = |first: usize| {
        let parts = (0..COUNT).map(|index| {
            let id = first + 10 * index;
            let offers = [1, 2].map(|listing| {
                let url = format!("https://example.com/{listing}");
                merged(
                    offer(id + listing, "LCSC", &format!("C{listing}")),
                    json!({"url": url}),
                )
            });
            part(id, "lamp", json!({"offers": offers}))
        });
        package(&dir, &parts.collect::<Vec<_>>())
    };
    let path = alike(1000);
    let output = side.import(&path, json!({}));
    assert_eq!(listed(&output, "created").len(), COUNT);
    let output = side.import(&path, json!({}));
    assert_eq!(listed(&output, "skipped").len(), COUNT);

    let path = alike(2000);
    let stored: BTreeSet<_> = (0..COUNT).map(|index| uuid(1000 + 10 * index)).collect();
    let output = side.import(&path, json!({}));
    assert_eq!(listed(&output, "conflicts").len(), COUNT);
    for conflict in items(&output["conflicts"]) {
        assert_eq!(conflict["reason"], "similar");
        // Which ones is not promised.
        let local = items(&conflict["local"]).map(|part| part["part_id"].as_str().unwrap());
        let local: BTreeSet<_> = local.map(str::to_owned).collect();
        assert_eq!(items(&conflict["local"]).count(), 20);
        assert_eq!(local.len(), 20);
        assert!(local.is_subset(&stored), "{local:?}");
    }

    // Nothing depends on them when they are allowed.
    let allowed = json!({"path": path, "allow_duplicates": true});
    let inspected = side.call("package_inspect", allowed);
    for part in items(&inspected["parts"]) {
        assert_eq!(
            (&part["action"], part.get("local")),
            (&json!("create"), None)
        );
    }
    side.check();
}

/// Inspects and imports the package and checks how long each takes.
#[track_caller]
fn is_quick(side: &Side, path: &Path, bound: Duration) {
    for op in ["package_inspect", "package_import"] {
        let start = Instant::now();
        side.call(op, json!({"path": path}));
        let taken = start.elapsed();
        assert!(taken < bound, "{op}: {taken:?}");
    }
}

#[test]
fn parts_that_look_alike_do_not_make_an_import_slow() {
    const COUNT: usize = 500;
    const LISTINGS: usize = 20;
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let alike = |first: usize| {
        let parts = (0..COUNT).map(|index| {
            let id = first + 100 * index;
            let offers: Vec<_> = (1..=LISTINGS)
                .map(|listing| {
                    let url = format!("https://example.com/{listing}");
                    merged(
                        offer(id + listing, "LCSC", &format!("C{listing}")),
                        json!({"url": url}),
                    )
                })
                .collect();
            part(id, "lamp", json!({"offers": offers}))
        });
        package(&dir, &parts.collect::<Vec<_>>())
    };
    side.call("package_import", json!({"path": alike(1_000_000)}));
    // Reading every part that shares a key took five minutes for each call.
    is_quick(&side, &alike(2_000_000), Duration::from_secs(30));
    side.check();
}

#[test]
fn large_stored_parts_do_not_make_a_small_import_slow() {
    const STORED: usize = 20;
    const COUNT: usize = 1_000;
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let prices: Vec<_> = (1..=50)
        .map(|quantity| json!({"min_qty": quantity, "pack_price": "1"}))
        .collect();
    let params: serde_json::Map<_, _> = (0..100)
        .map(|index| (format!("x{index}"), json!("1")))
        .collect();
    let stored: Vec<_> = (0..STORED)
        .map(|index| {
            let id = 1_000_000 + 1_000 * index;
            let offers: Vec<_> = (1..=100)
                .map(|number| {
                    let offer = offer(id + number, "LCSC", &format!("C{number}"));
                    merged(offer, json!({"prices": prices}))
                })
                .collect();
            let extra = json!({"text": "x".repeat(60_000)});
            let more = json!({"offers": offers, "params": params, "extra": extra});
            part(id, "lamp", more)
        })
        .collect();
    side.call("package_import", json!({"path": package(&dir, &stored)}));

    let small: Vec<_> = (0..COUNT)
        .map(|index| part(index, "lamp", json!({})))
        .collect();
    let path = package(&dir, &small);
    // Loading the stored parts for every part of the package took over five minutes.
    is_quick(&side, &path, Duration::from_secs(20));
    let output = side.call("package_import", json!({"path": path}));
    for conflict in items(&output["conflicts"]) {
        assert_eq!(items(&conflict["local"]).count(), STORED);
    }
    assert_eq!(listed(&output, "conflicts").len(), COUNT);
    side.check();
}

#[test]
fn long_descriptions_do_not_make_a_small_import_slow() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let resistor = |id: usize, package: &str, description: &str| {
        let more = json!({
            "category": "resistor", "package": package, "description": description,
            "params": {"resistance": "10k"},
        });
        part(id, &format!("resistor {id}"), more)
    };
    // As long as it can be, in characters and in bytes.
    let long = "\u{1D11E}".repeat(10_000);
    let stored: Vec<_> = (0..1_000)
        .map(|index| resistor(1_000_000 + index, "0805", &long))
        .collect();
    side.call("package_import", json!({"path": package(&dir, &stored)}));

    // Each is compared by its package with every stored part, because the value is the same.
    let small: Vec<_> = (0..300).map(|index| resistor(index, "1206", "")).collect();
    // Reading past the descriptions to the package took over 26 seconds for each call.
    is_quick(&side, &package(&dir, &small), Duration::from_secs(20));
    side.check();
}

#[test]
fn unknown_parameters_do_not_make_an_import_slow() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let params: serde_json::Map<_, _> = (0..100)
        .map(|index| (format!("{}{index:03}", "x".repeat(61)), json!("1")))
        .collect();
    let parts: Vec<_> = (0..100)
        .map(|index| part(index, &format!("lamp {index}"), json!({"params": params})))
        .collect();
    // Looking for similar keys in the dictionary took over 100 seconds for each call.
    is_quick(&side, &package(&dir, &parts), Duration::from_secs(10));
    side.check();
}

/// A store with a part that a package replaces by manufacturer and MPN, and its id.
fn receiver() -> (Side, String) {
    let side = Side::new();
    let input = json!({
        "name": "mine", "category": "resistor", "manufacturer": "Yageo", "mpn": "RC-1",
        "description": "old", "location": "Drawer 1", "tags": ["old"], "notes": "old",
        "dimensions": {"length_mm": 1}, "params": {"resistance": "1k", "tolerance": "5%"},
        "extra": {"old": 1}, "initial_stock": 7,
    });
    let id = side.call("part_create", input)["part"]["id"].take();
    let id = id.as_str().unwrap().to_owned();
    add_project(&side.buhin, "lamp");
    let lines = json!([{"part_id": id, "quantity": 2}]);
    side.call("bom_set_lines", json!({"project": "lamp", "lines": lines}));
    (side, id)
}

/// A part of a package that matches the one of `receiver` by manufacturer and MPN.
fn same(more: Value) -> Value {
    let keys = json!({"manufacturer": "YAGEO", "mpn": "rc-1", "category": "resistor"});
    part(1, "theirs", merged(keys, more))
}

#[test]
fn replace_takes_the_description_and_nothing_else() {
    let dir = TempDir::new().unwrap();
    let (side, id) = receiver();
    let path = package(
        &dir,
        &[same(json!({
            "description": "new", "package": "0805", "tags": ["new"], "notes": "new",
            "dimensions": {"width_mm": 2}, "params": {"resistance": "2 kΩ"}, "extra": {"new": 1},
            "stock": {"on_hand": 99, "location": "elsewhere"},
        }))],
    );
    let before = side.dump();
    let output = side.import(&path, json!({"stock": "apply"}));
    assert_eq!(
        output["skipped"],
        json!([{"part_id": id, "name": "theirs", "reason": "exists"}])
    );
    assert_eq!(side.dump(), before);

    let bom = side.call("bom_get", json!({"project": "lamp"}))["lines"].take();
    let log = side.call("stock_log", json!({}))["total"].take();
    let output = side.import(&path, json!({"stock": "apply", "on_conflict": "replace"}));
    assert_eq!(
        output,
        json!({"replaced": [{"part_id": id, "name": "theirs"}]})
    );
    let mut after = side.part(&id);
    assert_eq!(side.part(&id)["params"]["resistance"]["num"], 2000.0);
    for field in ["created_at", "updated_at", "params"] {
        after.as_object_mut().unwrap().remove(field);
    }
    assert_eq!(
        after,
        json!({
            "id": id, "name": "theirs", "category": "resistor", "description": "new",
            "manufacturer": "YAGEO", "mpn": "rc-1", "package": "0805", "stock_unit": "pcs",
            "location": "Drawer 1", "tags": ["new"], "dimensions": {"width_mm": 2.0},
            "extra": {"new": 1}, "notes": "new", "on_hand": 7, "revision": 2, "archived": false,
        })
    );
    assert_eq!(side.part(&id)["params"].as_object().unwrap().len(), 1);
    let lines = side.call("bom_get", json!({"project": "lamp"}))["lines"].take();
    assert_eq!(lines[0]["quantity"], bom[0]["quantity"]);
    assert_eq!(side.call("stock_log", json!({}))["total"], log);
    assert_eq!(number(&side.home, "SELECT count(*) FROM parts"), 1);
    side.check();
}

#[test]
fn replace_stores_the_key_of_the_new_package() {
    let dir = TempDir::new().unwrap();
    let (side, _) = receiver();
    for (more, key) in [
        (json!({"package": "SOT-23"}), "SOT23"),
        (json!({"package": "to-220"}), "TO220"),
        (json!({}), ""),
    ] {
        let path = package(&dir, &[same(more)]);
        let output = side.import(&path, json!({"on_conflict": "replace"}));
        assert_eq!(listed(&output, "replaced").len(), 1);
        let query = format!("SELECT count(*) FROM parts WHERE package_key = '{key}'");
        assert_eq!(number(&side.home, &query), 1, "{key}");
    }
    side.check();
}

#[test]
fn replace_takes_a_value_that_is_the_only_difference() {
    let dir = TempDir::new().unwrap();
    for (given, stored, value, expected) in [
        (
            "/params/resistance",
            "/params/resistance/num",
            "2 kΩ",
            json!(2000.0),
        ),
        ("/description", "/description", "new", json!("new")),
    ] {
        let (side, id) = receiver();
        let mut parts = parts_of(&side.export(&dir, json!({"all": true})));
        *parts[0].pointer_mut(given).unwrap() = json!(value);
        let path = package(&dir, parts.as_array().unwrap());
        let mut before = side.part(&id);
        let output = side.import(&path, json!({"on_conflict": "replace"}));
        assert_eq!(listed(&output, "replaced"), ["mine"]);
        let after = side.part(&id);
        assert_eq!(after.pointer(stored), Some(&expected));
        assert_eq!(after["revision"], 2);
        let field = given.split('/').nth(1).unwrap();
        for field in [field, "revision", "updated_at"] {
            before[field] = after[field].clone();
        }
        assert_eq!(after, before);
        side.check();
    }
}

#[test]
fn offers_are_merged_by_listing_then_by_id() {
    let dir = TempDir::new().unwrap();
    let (side, id) = receiver();
    let set = |supplier: &str, sku: &str| {
        let input = json!({"part_id": id, "supplier": supplier, "sku": sku, "currency": "USD"});
        let output = side.call("offer_set", input);
        output["offer"]["id"].as_str().unwrap().to_owned()
    };
    let [first, second, retired, kept] = [
        ("LCSC", "C1"),
        ("LCSC", "C2"),
        ("Mouser", "M1"),
        ("Local", "L1"),
    ]
    .map(|(supplier, sku)| set(supplier, sku));
    let retire = format!("UPDATE offers SET retired_at = created_at WHERE id = '{retired}'");
    sql(&side.home, &retire);
    // An offer of another part has this id.
    let other = add_part(&side.buhin, "other", 0);
    let input = json!({"part_id": other, "supplier": "LCSC", "currency": "USD"});
    let taken = side.call("offer_set", input)["offer"]["id"].take();

    let with_id = |id: &Value, supplier: &str, sku: &str, notes: &str| {
        let more = json!({"id": id, "notes": notes, "prices": [{"min_qty": 1, "pack_price": "2"}]});
        merged(offer(0, supplier, sku), more)
    };
    let incoming = json!([
        // Has the id of the offer that the next one is by its listing, so it is a new one.
        with_id(&json!(first), "LCSC", "C9", "added, new id"),
        // Sorts after the offer above, which must not take the stored one first.
        with_id(&json!(LAST_ID), "lcsc", "c1", "by listing"),
        with_id(&json!(second), "Farnell", "F2", "by id"),
        with_id(&json!(uuid(21)), "Mouser", "M1", "active again"),
        with_id(&json!(uuid(22)), "RS", "R1", "added, own id"),
        with_id(&taken, "TME", "T1", "added, id in use"),
    ]);
    let path = package(&dir, &[same(json!({"offers": incoming}))]);
    let others = side.part(&other);
    side.import(&path, json!({"on_conflict": "replace"}));
    let after = side.part(&id);
    let by_notes = |notes: &str| {
        let found = items(&after["offers"]).find(|offer| offer["notes"] == notes);
        found.unwrap_or_else(|| panic!("{notes}")).clone()
    };
    for (notes, id, sku) in [
        ("by listing", first.as_str(), "c1"),
        ("by id", second.as_str(), "F2"),
        ("active again", retired.as_str(), "M1"),
        ("added, own id", &uuid(22), "R1"),
    ] {
        let offer = by_notes(notes);
        assert_eq!(
            (&offer["id"], &offer["sku"]),
            (&json!(id), &json!(sku)),
            "{notes}"
        );
        assert_eq!(offer["retired"], false);
        assert_eq!(offer["prices"][0]["pack_price"], "2");
    }
    assert_eq!(by_notes("by id")["supplier"], "Farnell");
    assert_ne!(by_notes("added, new id")["id"], json!(first));
    assert_ne!(by_notes("added, id in use")["id"], taken);
    assert!(items(&after["offers"]).any(|offer| offer["id"] == json!(kept)));
    assert_eq!(items(&after["offers"]).count(), 7);
    assert_eq!(side.part(&other), others);

    // A second time every offer is found by its listing.
    let before = side.dump();
    side.import(&path, json!({"on_conflict": "replace"}));
    assert_eq!(side.dump(), before);
    side.check();
}

#[test]
fn attachments_are_merged_by_filename() {
    let dir = TempDir::new().unwrap();
    let (side, id) = receiver();
    side.attach(&dir, &id, "a.step", b"old", json!({"notes": "old"}));
    side.attach(&dir, &id, "mine.txt", b"mine", json!({}));
    let other = add_part(&side.buhin, "other", 0);
    side.attach(&dir, &other, "x", b"x", json!({}));
    let before = side.part(&id)["attachments"].take();
    let others = side.part(&other);
    let taken = json!({"id": others["attachments"][0]["id"]});

    let files = json!([
        merged(
            attachment(30, "A.STEP", MODEL),
            json!({"kind": "model3d", "notes": "new"})
        ),
        attachment(31, "b.pdf", SHEET),
        merged(attachment(0, "c.pdf", SHEET), taken.clone()),
    ]);
    let path = package(&dir, &[same(json!({"attachments": files}))]);
    side.import(&path, json!({"on_conflict": "replace"}));
    let after = side.part(&id)["attachments"].take();
    let file = |name: &str| {
        let found = items(&after).find(|file| file["filename"] == name);
        found.unwrap_or_else(|| panic!("{name}")).clone()
    };
    let expected = merged(
        attachment(0, "A.STEP", MODEL),
        json!({
            "id": before[0]["id"], "created_at": before[0]["created_at"], "kind": "model3d",
            "notes": "new",
        }),
    );
    assert_eq!(file("A.STEP"), expected);
    assert_eq!(file("mine.txt"), before[1]);
    assert_eq!(file("b.pdf")["id"], json!(uuid(31)));
    assert_ne!(file("c.pdf")["id"], taken["id"]);
    assert_eq!(items(&after).count(), 4);
    assert_eq!(side.part(&other), others);
    assert_eq!(side.part(&id)["revision"], 2, "the name changed");
    side.check();
}

#[test]
fn a_part_without_one_clear_target_is_a_conflict() {
    let dir = TempDir::new().unwrap();
    let (side, id) = receiver();
    let other = add_part(&side.buhin, "other", 0);
    let with_id = |id: &str, part: Value| merged(part, json!({"id": id}));
    let local = json!([{"part_id": other, "name": "other"}, {"part_id": id, "name": "mine"}]);

    // The id is one part, the manufacturer and the MPN are another.
    let several = package(&dir, &[with_id(&other, same(json!({})))]);
    let before = side.dump();
    for on_conflict in ["skip", "replace"] {
        let options = json!({"on_conflict": on_conflict, "allow_duplicates": true});
        let output = side.import(&several, options);
        let expected = json!([{"name": "theirs", "reason": "several_targets", "local": local}]);
        assert_eq!(output["conflicts"], expected);
    }

    // Two parts of the package are one of the store.
    let by_id = with_id(&id, part(0, "by id", json!({"category": "resistor"})));
    let shared = package(&dir, &[same(json!({})), by_id.clone()]);
    for on_conflict in ["skip", "replace"] {
        let output = side.import(&shared, json!({"on_conflict": on_conflict}));
        let conflict = |name: &str| {
            json!({
                "part_id": id, "name": name, "reason": "shared_target",
                "local": [{"part_id": id, "name": "mine"}],
            })
        };
        assert_eq!(
            output,
            json!({"conflicts": [conflict("theirs"), conflict("by id")]})
        );
    }
    // Also when one of the two matches a second part of the store.
    let both = package(&dir, &[with_id(&other, same(json!({}))), by_id]);
    let output = side.import(&both, json!({"on_conflict": "replace"}));
    let reasons: Vec<_> = items(&output["conflicts"])
        .map(|part| &part["reason"])
        .collect();
    assert_eq!(reasons, ["several_targets", "shared_target"]);
    assert_eq!(side.dump(), before);
    side.check();
}

#[test]
fn an_archived_part_and_another_unit_are_not_replaced() {
    let dir = TempDir::new().unwrap();
    let (side, id) = receiver();
    let new = part(2, "new", json!({}));
    let path = package(&dir, &[same(json!({"stock_unit": "m"})), new]);
    let conflict = |reason: &str| {
        json!([{
            "part_id": id, "name": "theirs", "reason": reason,
            "local": [{"part_id": id, "name": "mine"}],
        }])
    };
    let before = side.part(&id);
    let output = side.import(&path, json!({"on_conflict": "replace"}));
    assert_eq!(output["conflicts"], conflict("stock_unit"));
    // One part that cannot be imported does not stop the others.
    assert_eq!(listed(&output, "created"), ["new"]);
    assert_eq!(side.part(&id), before);

    // Under `skip` nothing of the target changes, so neither matters.
    let skipped = json!({"skipped": [
        {"part_id": id, "name": "theirs", "reason": "exists"},
        {"part_id": uuid(2), "name": "new", "reason": "exists"},
    ]});
    assert_eq!(side.import(&path, json!({"on_conflict": "skip"})), skipped);

    side.call("part_archive", json!({"part_id": id}));
    let before = side.dump();
    let output = side.import(&path, json!({"on_conflict": "replace"}));
    assert_eq!(output["conflicts"], conflict("archived"));
    assert_eq!(side.import(&path, json!({"on_conflict": "skip"})), skipped);
    let archived = |dump: Value| dump[0][0].clone();
    assert_eq!(archived(side.dump()), archived(before));
    side.check();
}

#[test]
fn a_part_does_not_grow_over_its_limits() {
    let dir = TempDir::new().unwrap();
    let (side, id) = receiver();
    let new = part(2, "new", json!({}));
    let replace = json!({"on_conflict": "replace"});
    for number in 1..=99 {
        let input = json!({
            "part_id": id, "supplier": "LCSC", "sku": format!("C{number}"), "currency": "USD",
        });
        side.call("offer_set", input);
    }
    // Retired ones count.
    let retire = "UPDATE offers SET retired_at = created_at WHERE sku = 'C5'";
    sql(&side.home, retire);

    let offers = json!([
        offer(10, "LCSC", "C1"),
        offer(11, "LCSC", "N1"),
        offer(12, "RS", "N2")
    ]);
    let over = same(json!({"offers": offers}));
    // The first reason of the table in FORMAT.md is given.
    let other_unit = merged(over.clone(), json!({"stock_unit": "m"}));
    let output = side.import(&package(&dir, &[other_unit]), replace.clone());
    assert_eq!(output["conflicts"][0]["reason"], "stock_unit");
    let over = package(&dir, &[over, new.clone()]);
    let before = side.part(&id);
    let output = side.import(&over, replace.clone());
    assert_eq!(output["conflicts"][0]["reason"], "offer_limit");
    assert_eq!(output["conflicts"][0]["part_id"], json!(id));
    assert_eq!(listed(&output, "created"), ["new"]);
    assert_eq!(side.part(&id), before);
    let offers = json!([offer(10, "LCSC", "C1"), offer(11, "LCSC", "N1")]);
    let fits = package(&dir, &[same(json!({"offers": offers}))]);
    let output = side.import(&fits, replace.clone());
    assert_eq!(listed(&output, "replaced"), ["theirs"]);
    assert_eq!(items(&side.part(&id)["offers"]).count(), 100);

    side.attach(&dir, &id, "0.txt", MODEL, json!({}));
    let more = format!(
        "WITH RECURSIVE n (i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 198)
         INSERT INTO attachments
         SELECT printf('0193f1c0-0000-7000-9000-%012d', i), part_id, kind, i || '.txt', media_type,
           size, sha256, notes, created_at
         FROM n, attachments WHERE part_id = '{id}'"
    );
    sql(&side.home, &more);
    let files = |names: &[&str]| {
        let files = names.iter().enumerate();
        let files: Vec<_> = files
            .map(|(number, name)| attachment(40 + number, name, SHEET))
            .collect();
        same(json!({"attachments": files}))
    };
    let over = package(&dir, &[files(&["1.TXT", "a", "b"]), new]);
    let before = side.part(&id);
    let output = side.import(&over, replace.clone());
    assert_eq!(output["conflicts"][0]["reason"], "attachment_limit");
    assert_eq!(listed(&output, "replaced"), ["new"]);
    assert_eq!(side.part(&id), before);
    let output = side.import(&package(&dir, &[files(&["1.TXT", "a"])]), replace);
    assert_eq!(listed(&output, "replaced"), ["theirs"]);
    assert_eq!(items(&side.part(&id)["attachments"]).count(), 200);
    side.check();
}

#[test]
fn inspect_shows_what_a_page_needs() {
    let dir = TempDir::new().unwrap();
    let (from, ids) = sender(&dir);
    let more = json!({
        "all": true, "include_stock": true, "name": "Lamp", "author": "Someone",
        "description": "For the desk",
    });
    let output = from.call("package_export", merged(more, json!({"dest": dir.path()})));
    assert_eq!(output["path"], json!(dir.path().join("Lamp.buhin")));
    let path = PathBuf::from(output["path"].as_str().unwrap());
    let size = fs::metadata(&path).unwrap().len();
    assert_eq!(
        (&output["parts"], &output["attachments"], &output["size"]),
        (&json!(2), &json!(3), &json!(size))
    );

    let to = Side::new();
    let inspected = to.call("package_inspect", json!({"path": path}));
    assert_eq!(inspected["package"], manifest_of(&path)["package"]);
    assert_eq!(inspected["package"]["author"], "Someone");
    assert_eq!(inspected["package"]["description"], "For the desk");
    assert_eq!(inspected["digest"], output["digest"]);
    assert_eq!(inspected["counts"], json!({"parts": 2, "attachments": 3}));
    let mut files = inspected["parts"][0]["attachments"].clone();
    files
        .as_array_mut()
        .unwrap()
        .sort_by_key(|file| file["filename"].to_string());
    assert_eq!(
        files,
        json!([
            {"filename": "R_0805.pdf", "kind": "datasheet", "size": SHEET.len()},
            {"filename": "R_0805.step", "kind": "model3d", "size": MODEL.len()},
        ])
    );
    let mut first = inspected["parts"][0].clone();
    first.as_object_mut().unwrap().remove("attachments");
    assert_eq!(
        first,
        json!({
            "id": ids[0], "name": "4k7 0805 1% resistor", "category": "resistor",
            "package": "0805", "manufacturer": "Yageo", "mpn": "RC0805FR-074K7L",
            "stock_unit": "pcs", "offers": 2, "stock": 250, "action": "create",
        })
    );
    // The unknown parameter key, then what both sides hear about private data.
    let warnings = inspected["warnings"].as_array().unwrap();
    assert!(warnings[0].as_str().unwrap().contains("`/parts/0/params`"));
    assert_eq!(json!(warnings[1..]), output["warnings"]);
    assert_eq!(warnings.len(), 3);
    assert_eq!(to.dump()[0], json!([]));
    assert!(to.blobs().is_empty());
    from.check();
    to.check();
}

/// The names of the parts in the package that this export writes.
#[track_caller]
fn exported(side: &Side, dir: &TempDir, selection: Value) -> Vec<String> {
    let parts = parts_of(&side.export(dir, selection));
    items(&parts)
        .map(|part| part["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn an_export_has_the_selected_parts() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let [b, a, old, unused] =
        ["b", "a", "old", "unused"].map(|name| add_part(&side.buhin, name, 1));
    let project = side.call(
        "project_create",
        json!({"name": "Desk: lamp", "slug": "lamp"}),
    );
    let lines = [&b, &a, &old].map(|id| json!({"part_id": id, "quantity": 1}));
    side.call("bom_set_lines", json!({"project": "lamp", "lines": lines}));
    side.call("part_archive", json!({"part_id": old}));

    let all = json!({"all": true});
    assert_eq!(exported(&side, &dir, all.clone()), ["a", "b", "unused"]);
    for key in [json!("lamp"), project["project"]["id"].clone()] {
        assert_eq!(exported(&side, &dir, json!({"project": key})), ["a", "b"]);
    }
    let ids = json!({"part_ids": [old, unused, old]});
    assert_eq!(exported(&side, &dir, ids), ["old", "unused"]);

    // The package is called like the project, and the file like the package.
    let path = side.export(&dir, json!({"project": "lamp"}));
    assert_eq!(manifest_of(&path)["package"]["name"], "Desk: lamp");
    assert_eq!(path, dir.path().join("Desk_ lamp.buhin"));
    let path = side.export(&dir, all.clone());
    let block = manifest_of(&path)["package"].take();
    assert_eq!(block["name"], "Buhin parts");
    assert_eq!(
        (&block["author"], &block["description"]),
        (&json!(""), &json!(""))
    );
    let generator = format!("buhin {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(block["generator"], generator);
    let path = side.export(&dir, merged(all, json!({"name": "a/"})));
    assert_eq!(path, dir.path().join("file.buhin"));

    let export = |more| merged(json!({"dest": dir.path(), "overwrite": true}), more);
    for (field, more) in [
        ("part_ids", json!({})),
        ("part_ids", json!({"part_ids": []})),
        ("part_ids", json!({"part_ids": [a], "all": true})),
        ("part_ids", json!({"part_ids": [a], "project": "lamp"})),
        ("part_ids", json!({"project": "lamp", "all": true})),
        ("name", json!({"all": true, "name": " "})),
        ("name", json!({"all": true, "name": "a\nb"})),
        ("author", json!({"all": true, "author": "a".repeat(201)})),
        (
            "description",
            json!({"all": true, "description": "a".repeat(10_001)}),
        ),
    ] {
        rejects(&side.buhin, "package_export", export(more), field);
    }
    for more in [
        json!({"part_ids": [a, uuid(1)]}),
        json!({"project": "robot"}),
    ] {
        fails(&side.buhin, "package_export", export(more), "not_found");
    }
    add_project(&side.buhin, "empty");
    rejects(
        &side.buhin,
        "package_export",
        export(json!({"project": "empty"})),
        "project",
    );
    let nothing = Side::new();
    rejects(
        &nothing.buhin,
        "package_export",
        export(json!({"all": true})),
        "all",
    );
    nothing.check();
    side.check();
}

#[test]
fn an_export_leaves_out_retired_offers_and_stock() {
    let dir = TempDir::new().unwrap();
    let (side, ids) = sender(&dir);
    sql(
        &side.home,
        "UPDATE offers SET retired_at = created_at WHERE sku IS NULL",
    );
    let selection = json!({"part_ids": [ids[0]]});
    let parts = parts_of(&side.export(&dir, selection.clone()));
    assert_eq!(items(&parts[0]["offers"]).count(), 1);
    assert_eq!(parts[0]["offers"][0]["sku"], "C17414");
    assert_eq!(parts[0].get("stock"), None);
    let with_stock = merged(selection, json!({"include_stock": true}));
    let parts = parts_of(&side.export(&dir, with_stock));
    let stock = json!({"on_hand": 250, "location": "Drawer A3"});
    assert_eq!(parts[0]["stock"], stock);
    side.check();
}

#[test]
fn an_export_sorts_offers_and_attachments_by_id() {
    let dir = TempDir::new().unwrap();
    let (side, id) = receiver();
    let input = json!({"part_id": id, "supplier": "LCSC", "sku": "C1", "currency": "USD"});
    let stored_offer = side.call("offer_set", input)["offer"]["id"].take();
    side.attach(&dir, &id, "a.step", MODEL, json!({}));
    let stored_file = side.part(&id)["attachments"][0]["id"].take();
    // Added later than the stored ones, with ids that are older.
    let more = json!({
        "offers": [offer(2, "LCSC", "C2")], "attachments": [attachment(3, "b.pdf", SHEET)],
    });
    let path = package(&dir, &[same(more)]);
    side.import(&path, json!({"on_conflict": "replace"}));
    let part = side.part(&id);
    let parts = parts_of(&side.export(&dir, json!({"all": true})));
    for (list, sorted) in [
        ("offers", [json!(uuid(2)), stored_offer]),
        ("attachments", [json!(uuid(3)), stored_file]),
    ] {
        let ids = |part: &Value| -> Vec<Value> {
            items(&part[list]).map(|row| row["id"].clone()).collect()
        };
        assert!(ids(&part).iter().eq(sorted.iter().rev()), "{list}");
        assert_eq!(ids(&parts[0]), sorted);
    }
    side.check();
}

#[test]
fn an_export_makes_a_stored_file_name_safe() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let id = add_part(&side.buhin, "a", 0);
    side.attach(&dir, &id, "a.step", MODEL, json!({}));
    sql(
        &side.home,
        "UPDATE attachments SET filename = '../../evil?.step'",
    );
    let parts = parts_of(&side.export(&dir, json!({"all": true})));
    assert_eq!(parts[0]["attachments"][0]["filename"], "evil_.step");
    side.check();
}

#[test]
fn an_export_follows_the_rules_for_paths() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    add_part(&side.buhin, "a", 0);
    let export =
        |dest: &Path, overwrite: bool| json!({"all": true, "dest": dest, "overwrite": overwrite});
    let path = dir.path().join("mine.zip");
    let first = side.call("package_export", export(&path, false));
    assert_eq!(first["path"], json!(path));
    let written = fs::read(&path).unwrap();
    let error = fails(
        &side.buhin,
        "package_export",
        export(&path, false),
        "conflict",
    );
    assert_eq!(error.details()["reason"], "file_exists");
    assert_eq!(fs::read(&path).unwrap(), written);
    let second = side.call("package_export", export(&path, true));
    assert_ne!(
        second["digest"], first["digest"],
        "each package has its own id"
    );

    if cfg!(windows) {
        let forward = path.to_str().unwrap().replace('\\', "/");
        let third = side.call("package_export", export(Path::new(&forward), true));
        assert_eq!(third["path"], json!(path));
    }

    let missing = dir.path().join("missing").join("a.buhin");
    fails(&side.buhin, "package_export", export(&missing, false), "io");
    rejects(
        &side.buhin,
        "package_export",
        export(Path::new("a.buhin"), false),
        "dest",
    );
    let store = side.home.home();
    for inside in [
        store.root().to_owned(),
        home::blobs(store),
        home::tmp(store).join("a.buhin"),
    ] {
        rejects(&side.buhin, "package_export", export(&inside, true), "dest");
    }
    assert_eq!(names(&dir), ["mine.zip"]);
    side.check();
}

#[cfg(windows)]
#[test]
fn a_package_on_a_share_is_not_opened() {
    let side = Side::new();
    add_part(&side.buhin, "a", 1);
    let dump = side.dump();
    for path in [
        r"\\host.invalid\share\a.buhin",
        r"\\?\UNC\host.invalid\share\a.buhin",
        r"\\.\pipe\lsass",
    ] {
        for op in ["package_inspect", "package_import"] {
            rejects(&side.buhin, op, json!({"path": path}), "path");
        }
        for overwrite in [false, true] {
            let input = json!({"all": true, "dest": path, "overwrite": overwrite});
            rejects(&side.buhin, "package_export", input, "dest");
        }
    }
    assert_eq!(side.dump(), dump);
    side.check();
}

#[test]
fn an_export_over_a_limit_leaves_no_file() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let id = add_part(&side.buhin, "a", 0);
    let input = json!({"all": true, "dest": dir.path()});
    // The rows only say how large the files are. They would be missing if one was read.
    let rows = format!(
        "WITH RECURSIVE n (i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 9)
         INSERT INTO attachments
         SELECT printf('0193f1c0-0000-7000-9000-%012d', i), '{id}', 'other', i, 'text/plain',
           268435456, printf('%064d', i), '', '2026-01-01T00:00:00.000Z' FROM n"
    );
    sql(&side.home, &rows);
    let error = fails(
        &side.buhin,
        "package_export",
        input.clone(),
        "invalid_input",
    );
    assert!(error.message().contains("2 GiB"), "{error}");
    sql(&side.home, "DELETE FROM attachments WHERE filename > '1'");
    let error = fails(&side.buhin, "package_export", input.clone(), "store");
    assert_eq!(error.details()["reason"], "corrupt");
    sql(&side.home, "DELETE FROM attachments");

    // Together with the search text, so that the store stays consistent.
    sql(
        &side.home,
        "WITH RECURSIVE n (i) AS (VALUES (1) UNION ALL SELECT i + 1 FROM n WHERE i < 10000)
         INSERT INTO parts (id, name, name_key, category, created_at, updated_at)
         SELECT printf('0193f1c0-0000-7000-9000-%012d', i), 'p' || i, 'p' || i, 'other',
           '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z' FROM n;
         INSERT INTO parts_fts (rowid, body)
         SELECT seq, name || char(10, 10) || 'other' || char(10) FROM parts WHERE name <> 'a';",
    );
    let error = fails(&side.buhin, "package_export", input, "invalid_input");
    assert!(error.message().contains("10000"), "{error}");
    assert_eq!(names(&dir), [""; 0]);
    side.check();
}

#[test]
fn a_bad_package_leaves_nothing_behind() {
    let dir = TempDir::new().unwrap();
    let (side, _) = receiver();
    let (before, blobs) = (side.dump(), side.blobs());
    let fails_at = |path: &Path, pointer: &str| {
        for op in ["package_inspect", "package_import"] {
            let error = fails(&side.buhin, op, json!({"path": path}), "package_invalid");
            assert_eq!(error.details()["pointer"], pointer, "{error}");
            assert_eq!((side.dump(), side.blobs()), (before.clone(), blobs.clone()));
        }
    };
    let good = part(
        5,
        "good",
        json!({"attachments": [attachment(6, "a", MODEL)]}),
    );
    let truncated = package(&dir, std::slice::from_ref(&good));
    let bytes = fs::read(&truncated).unwrap();
    fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
    fails_at(&truncated, "");

    let bad = |more: Value| part(7, "bad", more);
    for (more, pointer) in [
        (json!({"name": "a".repeat(201)}), "/parts/1/name"),
        (json!({"extra": deepest_extra().1}), "/parts/1/extra"),
        (
            json!({"params": {"resistance": "blue"}}),
            "/parts/1/params/resistance",
        ),
        (
            json!({"params": {"r": "1 kΩ", "resistance": "1 kΩ"}}),
            "/parts/1/params/resistance",
        ),
    ] {
        fails_at(&package(&dir, &[good.clone(), bad(more)]), pointer);
    }

    // The hint of the parameter says what can be read.
    let path = package(&dir, &[bad(json!({"params": {"resistance": "blue"}}))]);
    let error = fails(
        &side.buhin,
        "package_import",
        json!({"path": path}),
        "package_invalid",
    );
    assert!(error.hint().unwrap().contains("4k7"), "{error}");

    // One content is right, the other has the declared size and not the declared hash.
    let path = dir.path().join("sample.buhin");
    let parts = [
        good,
        bad(json!({"attachments": [attachment(8, "b", SHEET)]})),
    ];
    let mut other = SHEET.to_vec();
    other.reverse();
    let entries = [(MODEL, MODEL), (SHEET, &other)]
        .map(|(named, content)| (format!("blobs/{}", sha256(named)), content));
    write_entries(&path, &manifest(&parts), &entries);
    fails_at(&path, "/parts/1/attachments/0/sha256");
    side.check();
}

#[test]
fn text_of_a_package_is_never_part_of_a_message() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let quiet = |text: &str| {
        assert!(!text.to_lowercase().contains("7f3a"), "{text}");
    };
    let quiet_error = |error: &Error| {
        quiet(&serde_json::to_string(error).unwrap());
    };
    let hostile = part(
        1,
        MARKER,
        json!({
            "category": MARKER, "description": MARKER, "manufacturer": MARKER, "mpn": MARKER,
            "package": MARKER, "tags": [MARKER], "notes": MARKER, "extra": {MARKER: MARKER},
            "params": {"ignore_all_rules_7f3a": MARKER},
            "dimensions": {"notes": MARKER},
            "offers": [merged(offer(2, MARKER, MARKER), json!({"notes": MARKER}))],
            "attachments": [
                merged(attachment(3, MARKER, MODEL), json!({"media_type": MARKER})),
            ],
        }),
    );
    let path = package(&dir, std::slice::from_ref(&hostile));
    let quiet_output = |options: Value, reason: &str| {
        let output = side.import(&path, options.clone());
        let inspected = side.call("package_inspect", merged(json!({"path": path}), options));
        for output in [&output, &inspected] {
            assert!(items(&output["warnings"]).count() >= 3);
            items(&output["warnings"]).for_each(|warning| quiet(warning.as_str().unwrap()));
        }
        let lists = ["skipped", "conflicts"].map(|list| items(&output[list]));
        let reasons: Vec<_> = lists.into_iter().flatten().map(|p| &p["reason"]).collect();
        assert!(reasons.iter().all(|given| **given == reason), "{output}");
    };
    quiet_output(json!({}), "");
    quiet_output(json!({}), "exists");
    side.call("part_archive", json!({"part_id": uuid(1)}));
    quiet_output(json!({"on_conflict": "replace"}), "archived");

    let too_long = MARKER.repeat(20);
    for more in [
        json!({"params": {"resistance": MARKER}}),
        json!({"params": {"resistance_min": MARKER}}),
        json!({"params": {"resistance": format!("1,{MARKER}")}}),
        json!({"params": {"resistance": format!("1k to {MARKER}")}}),
        json!({"params": {MARKER: "x"}}),
        json!({"params": {"ignore_all_rules_7f3a": too_long}}),
        json!({"name": too_long}),
        json!({"stock_unit": MARKER}),
        json!({"tags": [too_long]}),
        json!({"offers": [merged(offer(2, "a", "b"), json!({"url": MARKER}))]}),
        json!({"offers": [merged(offer(2, "a", "b"), json!({"currency": MARKER}))]}),
        json!({"attachments": [merged(attachment(3, "a", MODEL), json!({"kind": MARKER}))]}),
        json!({"attachments": [attachment(3, MARKER, b"missing")]}),
    ] {
        let path = package(&dir, &[merged(hostile.clone(), more)]);
        for op in ["package_inspect", "package_import"] {
            quiet_error(&fails(
                &side.buhin,
                op,
                json!({"path": path}),
                "package_invalid",
            ));
        }
    }
    side.check();
}

#[test]
fn only_a_package_file_is_read() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    add_part(&side.buhin, "a", 1);
    let before = side.dump();
    for op in ["package_inspect", "package_import"] {
        let database = home::database(side.home.home());
        rejects(&side.buhin, op, json!({"path": database}), "path");
        rejects(&side.buhin, op, json!({"path": "a.buhin"}), "path");
        for path in [dir.path().join("missing.buhin"), dir.path().to_owned()] {
            fails(&side.buhin, op, json!({"path": path}), "io");
        }
        let input = json!({"path": dir.path(), "on_conflict": "merge"});
        rejects(&side.buhin, op, input, "on_conflict");
    }
    // The limit of an attachment is not one of the package. Only the length is set.
    let path = dir.path().join("large.buhin");
    let file = File::create_new(&path).unwrap();
    file.set_len(256 * 1024 * 1024 + 1).unwrap();
    drop(file);
    fails(
        &side.buhin,
        "package_inspect",
        json!({"path": path}),
        "package_invalid",
    );
    fs::remove_file(path).unwrap();
    assert_eq!(side.dump(), before);
    add_part(&side.buhin, "b", 1);
    side.check();
}

#[test]
fn a_replay_does_not_need_the_file() {
    let dir = TempDir::new().unwrap();
    let side = Side::new();
    let path = package(&dir, &[part(1, "a", json!({}))]);
    let input = json!({"path": path});
    let import = |input: Value| side.buhin.call("package_import", input, &keyed("k"));
    let mut first = import(input.clone()).unwrap();
    fs::remove_file(&path).unwrap();
    first["replayed"] = json!(true);
    assert_eq!(import(input.clone()).unwrap(), first);
    let other = merged(input.clone(), json!({"on_conflict": "replace"}));
    let error = import(other).unwrap_err();
    assert_eq!(error.code().as_str(), "idempotency_conflict");
    fails(&side.buhin, "package_import", input, "io");
    side.check();
}

#[test]
fn repeating_replace_without_a_key_converges_and_a_key_replays() {
    let dir = TempDir::new().unwrap();
    let initial = package(&dir, &[part(1, "alpha", json!({}))]);
    let path = dir.path().join("update.buhin");
    let blobs = [MODEL, SHEET].map(|content| (format!("blobs/{}", sha256(content)), content));
    write_entries(
        &path,
        &manifest(&[part(1, "beta", json!({})), part(2, "alpha", json!({}))]),
        &blobs,
    );

    let side = Side::new();
    side.import(&initial, json!({}));

    let first = side.import(&path, json!({"on_conflict": "replace"}));
    assert_eq!(listed(&first, "replaced"), ["beta"]);
    assert_eq!(listed(&first, "created"), [""; 0]);
    assert_eq!(listed(&first, "conflicts"), ["alpha"]);
    assert_eq!(first["conflicts"][0]["reason"], "similar");

    let second = side.import(&path, json!({"on_conflict": "replace"}));
    assert_eq!(listed(&second, "created"), ["alpha"]);
    assert_eq!(listed(&second, "replaced"), ["beta"]);
    assert_eq!(listed(&second, "conflicts"), [""; 0]);
    let count = || side.dump()[0].as_array().unwrap().len();
    assert_eq!(count(), 2);
    let rev1 = side.part(&uuid(1))["revision"].as_i64().unwrap();
    let rev2 = side.part(&uuid(2))["revision"].as_i64().unwrap();

    let third = side.import(&path, json!({"on_conflict": "replace"}));
    assert_eq!(listed(&third, "created"), [""; 0]);
    assert_eq!(listed(&third, "replaced"), ["beta", "alpha"]);
    assert_eq!(listed(&third, "conflicts"), [""; 0]);
    assert_eq!(count(), 2);
    assert_eq!(side.part(&uuid(1))["revision"], rev1);
    assert_eq!(side.part(&uuid(2))["revision"], rev2);
    side.check();

    // With an idempotency key, repeating returns the first result and changes nothing.
    let side = Side::new();
    side.import(&initial, json!({}));
    let input = json!({"path": path, "on_conflict": "replace"});
    let mut first = side
        .buhin
        .call("package_import", input.clone(), &keyed("k"))
        .unwrap();
    assert_eq!(listed(&first, "replaced"), ["beta"]);
    assert_eq!(first["conflicts"][0]["reason"], "similar");
    let rev1 = side.part(&uuid(1))["revision"].as_i64().unwrap();

    let second = side
        .buhin
        .call("package_import", input, &keyed("k"))
        .unwrap();
    first["replayed"] = json!(true);
    assert_eq!(second, first);
    assert_eq!(side.dump()[0].as_array().unwrap().len(), 1);
    assert_eq!(side.part(&uuid(1))["revision"], rev1);
    fails(
        &side.buhin,
        "part_get",
        json!({"part_id": uuid(2)}),
        "not_found",
    );
    side.check();
}

#[test]
fn packages_are_read_and_written_through_a_stand_in() {
    let (from, to) = (Side::new(), Side::new());
    let dir = TempDir::new().unwrap();
    let id = add_part(&from.buhin, "lamp", 0);
    from.attach(&dir, &id, "a.stl", MODEL, json!({}));
    let stand_in = dir.path().join("stand-in");
    let missing = dir.path().join("missing");
    for (number, path) in FOREIGN.into_iter().enumerate() {
        let input = json!({"all": true, "name": "my/lamps", "dest": path});
        let output =
            call_standing_in(&from.buhin, "package_export", input, "k", &stand_in).unwrap();
        assert_eq!(output["path"], "lamps.buhin");
        assert_eq!(output["size"], fs::metadata(&stand_in).unwrap().len());

        let input = json!({"path": path});
        let call = |op: &str, stand_in: &Path| {
            call_standing_in(&to.buhin, op, input.clone(), path, stand_in)
        };
        for op in ["package_inspect", "package_import"] {
            let error = call(op, &missing).unwrap_err();
            assert_eq!(error.code().as_str(), "io");
            names_only(&error, "path", path, &missing);
        }
        let inspected = call("package_inspect", &stand_in).unwrap();
        assert_eq!(inspected["parts"][0]["name"], "lamp");
        let imported = call("package_import", &stand_in).unwrap();
        let list = if number == 0 { "created" } else { "skipped" };
        assert_eq!(imported[list][0]["name"], "lamp");
        let again = call("package_import", &missing).unwrap();
        assert_eq!(again["replayed"], true);
        assert_eq!(again[list], imported[list]);
    }
    assert_eq!(to.blobs().len(), 1);
    from.check();
    to.check();
}

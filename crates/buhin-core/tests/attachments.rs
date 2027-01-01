#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use buhin_core::Buhin;
use buhin_core::Error;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::{Value, json};
use tempfile::TempDir;

use common::{
    FOREIGN, add_part, call, fails, keyed, link_directory, names_only, number, rejects, sql,
    standing_in,
};

const ROWS: &str = "SELECT count(*) FROM attachments";
const UNKNOWN_ID: &str = "0193f1c0-0000-7000-8000-000000000001";

/// A store with one part, and a directory for the files of the caller.
struct Setup {
    // Before `home`: an open database cannot be deleted on Windows.
    buhin: Buhin,
    home: TestHome,
    part: String,
    dir: TempDir,
}

impl Setup {
    fn new() -> Self {
        let home = TestHome::new();
        let buhin = home.open();
        let part = add_part(&buhin, "a", 0);
        let dir = TempDir::new().unwrap();
        Self {
            home,
            buhin,
            part,
            dir,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn file(&self, name: &str, content: &str) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, content).unwrap();
        path
    }

    /// The input that adds this file, with more fields.
    fn input(&self, path: &Path, more: Value) -> Value {
        let mut input = json!({"part_id": self.part, "path": path});
        let more = more.as_object().unwrap().clone();
        input.as_object_mut().unwrap().extend(more);
        input
    }

    fn add(&self, path: &Path, more: Value) -> Value {
        call(&self.buhin, "attachment_add", self.input(path, more)).unwrap()
    }

    /// Attaches a new file and returns the id of the attachment.
    fn attach(&self, name: &str, content: &str) -> String {
        let output = self.add(&self.file(name, content), json!({}));
        assert_eq!(output["added"], true);
        output["attachment"]["id"].as_str().unwrap().to_owned()
    }

    #[track_caller]
    fn export(&self, id: &str, dest: &Path) -> Value {
        let input = json!({"attachment_id": id, "dest": dest});
        call(&self.buhin, "attachment_export", input).unwrap()
    }

    #[track_caller]
    fn export_fails(&self, id: &str, dest: &str, overwrite: bool, code: &str) -> Error {
        let input = json!({"attachment_id": id, "dest": dest, "overwrite": overwrite});
        fails(&self.buhin, "attachment_export", input, code)
    }

    fn attachments(&self) -> Value {
        let input = json!({"part_id": self.part});
        call(&self.buhin, "part_get", input).unwrap()["part"]["attachments"].take()
    }

    /// The names in the directory of the caller.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn blobs(&self) -> Vec<PathBuf> {
        fs::read_dir(self.home.home().blobs())
            .unwrap()
            .flat_map(|dir| fs::read_dir(dir.unwrap().path()).unwrap())
            .map(|blob| blob.unwrap().path())
            .collect()
    }

    fn check(&self) {
        assert_eq!(fs::read_dir(self.home.home().tmp()).unwrap().count(), 0);
        assert_store_consistent(self.home.home());
    }
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn an_exported_file_is_the_one_that_was_added() {
    let setup = Setup::new();
    let source = setup.path("R_0805.step");
    let content: Vec<u8> = (0..100_000_u32).map(|n| (n % 251) as u8).collect();
    fs::write(&source, &content).unwrap();
    let more = json!({"kind": "model3d", "notes": "from the maker"});
    let mut added = setup.add(&source, more);
    assert_eq!(added["part_id"], json!(setup.part));
    assert_eq!(added["added"], true);
    let attachment = added["attachment"].take();
    let blob = &setup.blobs()[0];
    let sha256 = blob.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        attachment,
        json!({
            "id": attachment["id"], "kind": "model3d", "filename": "R_0805.step",
            "media_type": "model/step", "size": 100_000, "sha256": sha256,
            "notes": "from the maker", "created_at": attachment["created_at"],
        })
    );
    fs::remove_file(&source).unwrap();

    let dest = setup.path("copy.step");
    let exported = setup.export(attachment["id"].as_str().unwrap(), &dest);
    assert_eq!(
        exported,
        json!({
            "path": dest, "filename": "R_0805.step", "size": 100_000, "sha256": sha256,
            "kind": "model3d",
        })
    );
    assert!(fs::read(&dest).unwrap() == content);
    assert_eq!(setup.names(), ["copy.step"]);
    setup.check();
}

#[test]
fn a_part_shows_its_attachments() {
    let setup = Setup::new();
    let added = setup.add(&setup.file("a.pdf", "x"), json!({"kind": "datasheet"}));
    assert_eq!(setup.attachments(), json!([added["attachment"]]));
    let part = call(&setup.buhin, "part_get", json!({"part_id": setup.part})).unwrap();
    assert_eq!(part["part"]["revision"], 1);

    let same_name = json!({"name": "a", "category": "other"});
    let error = fails(&setup.buhin, "part_create", same_name, "possible_duplicate");
    assert_eq!(
        error.details()["candidates"][0]["attachments"],
        json!([{"id": added["attachment"]["id"], "kind": "datasheet", "filename": "a.pdf"}])
    );
    setup.check();
}

#[test]
fn what_is_not_given_comes_from_the_path() {
    let setup = Setup::new();
    let source = setup.file("Lamp.STL", "x");
    for (more, filename, kind, media_type) in [
        (json!({}), "Lamp.STL", "other", "model/stl"),
        // The stored name decides, not the path.
        (
            json!({"filename": "b.Pdf"}),
            "b.Pdf",
            "other",
            "application/pdf",
        ),
        (
            json!({"filename": "c.kicad_mod", "kind": "footprint"}),
            "c.kicad_mod",
            "footprint",
            "application/octet-stream",
        ),
        (
            json!({"filename": "step"}),
            "step",
            "other",
            "application/octet-stream",
        ),
        (
            json!({"filename": "d.stl", "media_type": "text/x-mine"}),
            "d.stl",
            "other",
            "text/x-mine",
        ),
    ] {
        let attachment = setup.add(&source, more)["attachment"].take();
        assert_eq!(attachment["filename"], filename);
        assert_eq!(attachment["kind"], kind, "{filename}");
        assert_eq!(attachment["media_type"], media_type, "{filename}");
    }
    setup.check();
}

#[test]
fn filenames_are_stored_safe() {
    let setup = Setup::new();
    let source = setup.file("a", "x");
    for (given, stored) in [
        ("../../up.step", "up.step"),
        ("C:\\models\\lamp.stl", "lamp.stl"),
        ("CON.step", "_CON.step"),
        ("name.step. .", "name.step"),
        ("", "file"),
    ] {
        let output = setup.add(&source, json!({"filename": given}));
        assert_eq!(output["attachment"]["filename"], stored);
        let id = output["attachment"]["id"].as_str().unwrap();
        let path = setup.export(id, setup.dir.path())["path"].take();
        assert_eq!(path, json!(setup.path(stored)));
        assert!(setup.path(stored).is_file());
    }
    setup.check();
}

#[test]
fn names_with_spaces_and_other_scripts_work() {
    let setup = Setup::new();
    let id = setup.attach("Gehäuse 部品 v2.step", "x");
    assert_eq!(setup.attachments()[0]["filename"], "Gehäuse 部品 v2.step");
    let folder = setup.path("mein Projekt é");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("Gehäuse 部品 v2.step");
    assert_eq!(setup.export(&id, &folder)["path"], json!(path));
    assert_eq!(fs::read_to_string(path).unwrap(), "x");
    setup.check();
}

#[test]
fn the_same_file_again_changes_nothing() {
    let setup = Setup::new();
    let source = setup.file("a.step", "x");
    let first = setup.add(&source, json!({"kind": "model3d", "notes": "first"}));
    let more = json!({
        "filename": "A.STEP", "kind": "other", "notes": "second", "media_type": "text/plain",
    });
    let second = setup.add(&source, more);
    assert_eq!(second["added"], false);
    assert_eq!(second["attachment"], first["attachment"]);
    assert_eq!(setup.attachments(), json!([first["attachment"]]));
    setup.check();
}

#[test]
fn equal_content_under_two_names_is_stored_once() {
    let setup = Setup::new();
    let first = setup.attach("a.step", "x");
    let second = setup.attach("b.step", "x");
    assert_ne!(first, second);
    assert_eq!(number(&setup.home, ROWS), 2);
    assert_eq!(setup.blobs().len(), 1);
    setup.check();
}

#[test]
fn a_name_belongs_to_one_content() {
    let setup = Setup::new();
    setup.attach("a.step", "old");
    let source = setup.file("new", "new");
    for filename in ["a.step", "A.Step"] {
        let input = setup.input(&source, json!({"filename": filename}));
        let error = fails(&setup.buhin, "attachment_add", input, "conflict");
        assert_eq!(error.details()["reason"], "unique_key");
        assert_eq!(error.details()["existing"], setup.attachments()[0]);
        let hint = error.hint().unwrap();
        assert!(hint.contains("`filename`") && hint.contains("attachment_remove"));
    }
    assert_eq!(number(&setup.home, ROWS), 1);
    let output = setup.add(&source, json!({"filename": "a2.step"}));
    assert_eq!(output["added"], true);
    // Another part has names of its own.
    let part = add_part(&setup.buhin, "b", 0);
    let input = json!({"part_id": part, "path": source, "filename": "a.step"});
    assert_eq!(
        call(&setup.buhin, "attachment_add", input).unwrap()["added"],
        true
    );
    setup.check();
}

#[test]
fn relative_paths_are_rejected() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    for path in ["", "a.step", "./a.step", "../a.step"] {
        let input = setup.input(Path::new(path), json!({}));
        rejects(&setup.buhin, "attachment_add", input, "path");
        let input = json!({"attachment_id": id, "dest": path});
        rejects(&setup.buhin, "attachment_export", input, "dest");
    }
    setup.check();
}

#[test]
fn a_source_has_to_be_a_file() {
    let setup = Setup::new();
    for path in [
        setup.path("missing.step"),
        setup.dir.path().to_owned(),
        #[cfg(unix)]
        PathBuf::from("/dev/null"),
    ] {
        let input = setup.input(&path, json!({}));
        let error = fails(&setup.buhin, "attachment_add", input, "io");
        assert!(error.message().contains(text(&path)), "{error}");
        assert!(error.hint().is_some());
    }
    assert!(setup.blobs().is_empty());
    setup.check();
}

#[test]
fn the_database_is_not_a_source() {
    let setup = Setup::new();
    let database = setup.home.home().database();
    let beside = |suffix: &str| PathBuf::from(format!("{}{suffix}", text(&database)));
    let files = [database.clone(), beside("-wal"), beside("-shm")];
    let mut paths = files.to_vec();
    // Another way to write the same path.
    paths.push(setup.home.home().blobs().join("..").join("buhin.db"));
    #[cfg(windows)]
    paths.push(PathBuf::from(text(&database).to_uppercase()));
    #[cfg(unix)]
    for (index, file) in files.iter().enumerate() {
        let (soft, hard) = (format!("soft{index}"), format!("hard{index}"));
        std::os::unix::fs::symlink(file, setup.path(&soft)).unwrap();
        fs::hard_link(file, setup.path(&hard)).unwrap();
        paths.extend([setup.path(&soft), setup.path(&hard)]);
    }
    for path in paths {
        assert!(path.exists(), "{path:?}");
        let input = setup.input(&path, json!({}));
        rejects(&setup.buhin, "attachment_add", input, "path");
    }
    assert!(setup.blobs().is_empty());

    // Only the files of this store, and not by their name.
    setup.attach("buhin.db", "mine");
    assert_eq!(number(&setup.home, ROWS), 1);
    setup.check();
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn a_file_that_cannot_be_read_is_named() {
    let setup = Setup::new();
    // Both can be opened, and reading them fails.
    #[cfg(windows)]
    let (path, _locked) = {
        let path = setup.file("locked.step", "x");
        let file = File::open(&path).unwrap();
        file.lock().unwrap();
        (path, file)
    };
    #[cfg(target_os = "linux")]
    let path = PathBuf::from("/proc/self/mem");
    let input = setup.input(&path, json!({}));
    let error = fails(&setup.buhin, "attachment_add", input, "io");
    assert!(error.message().contains(text(&path)), "{error}");
    assert!(error.hint().is_some());
    setup.check();
}

#[test]
fn a_file_over_the_limit_is_rejected() {
    let setup = Setup::new();
    let path = setup.path("huge.step");
    // Only the length is set; no content is written.
    let file = File::create_new(&path).unwrap();
    file.set_len(256 * 1024 * 1024 + 1).unwrap();
    drop(file);
    let input = setup.input(&path, json!({}));
    rejects(&setup.buhin, "attachment_add", input, "path");
    assert!(setup.blobs().is_empty());
    setup.check();
}

#[test]
fn texts_are_checked_before_the_file_is_read() {
    let setup = Setup::new();
    let missing = setup.path("missing");
    for (field, value) in [
        ("notes", "a".repeat(10_001)),
        ("media_type", " ".to_owned()),
        ("media_type", "text/plain\nx".to_owned()),
        ("media_type", "a".repeat(201)),
    ] {
        let input = setup.input(&missing, json!({ field: value }));
        rejects(&setup.buhin, "attachment_add", input, field);
    }
    setup.check();
}

#[test]
fn unknown_records_are_not_found() {
    let setup = Setup::new();
    let source = setup.file("a.step", "x");
    let dest = setup.path("b.step");
    for (op, input, kind) in [
        (
            "attachment_add",
            json!({"part_id": UNKNOWN_ID, "path": source}),
            "part",
        ),
        (
            "attachment_export",
            json!({"attachment_id": UNKNOWN_ID, "dest": dest}),
            "attachment",
        ),
        (
            "attachment_remove",
            json!({"attachment_id": UNKNOWN_ID}),
            "attachment",
        ),
    ] {
        let error = fails(&setup.buhin, op, input, "not_found");
        assert_eq!(error.details()["kind"], kind);
        assert_eq!(error.details()["id"], UNKNOWN_ID);
    }
    assert_eq!(setup.names(), ["a.step"]);
    setup.check();
}

#[test]
fn an_archived_part_only_hands_its_files_out() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    sql(&setup.home, "UPDATE parts SET archived_at = created_at");
    let source = setup.path("a.step");
    for (op, input) in [
        // Also when it would change nothing.
        ("attachment_add", setup.input(&source, json!({}))),
        ("attachment_remove", json!({"attachment_id": id})),
    ] {
        let error = fails(&setup.buhin, op, input, "conflict");
        assert_eq!(error.details()["reason"], "archived");
    }
    assert_eq!(number(&setup.home, ROWS), 1);
    setup.export(&id, &setup.path("b.step"));
    setup.check();
}

#[test]
fn a_part_has_at_most_200_attachments() {
    let setup = Setup::new();
    setup.attach("a.step", "x");
    sql(
        &setup.home,
        "WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < 198)
         INSERT INTO attachments (id, part_id, kind, filename, media_type, size, sha256, created_at)
         SELECT printf('0193f1c0-0000-7000-8000-%012d', n), part_id, kind, n || '.step',
           media_type, size, sha256, created_at
         FROM attachments, n",
    );
    setup.attach("last.step", "x");
    let source = setup.path("a.step");
    let input = setup.input(&source, json!({"filename": "one more.step"}));
    rejects(&setup.buhin, "attachment_add", input, "part_id");
    assert_eq!(setup.add(&source, json!({}))["added"], false);
    assert_eq!(number(&setup.home, ROWS), 200);
    setup.check();
}

#[test]
fn an_existing_file_is_replaced_only_on_request() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "new");
    let dest = setup.file("mine.step", "old, and longer");
    let error = setup.export_fails(&id, text(&dest), false, "conflict");
    assert_eq!(error.details()["reason"], "file_exists");
    assert!(error.hint().unwrap().contains("overwrite: true"));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "old, and longer");

    let input = json!({"attachment_id": id, "dest": dest, "overwrite": true});
    let output = call(&setup.buhin, "attachment_export", input).unwrap();
    assert_eq!(output["path"], json!(dest));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "new");
    assert_eq!(setup.names(), ["a.step", "mine.step"]);
    setup.check();
}

#[test]
fn a_directory_gets_the_stored_name() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let folder = setup.path("cad");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("a.step");
    assert_eq!(setup.export(&id, &folder)["path"], json!(path));
    let error = setup.export_fails(&id, text(&folder), false, "conflict");
    assert_eq!(error.details()["reason"], "file_exists");
    // A directory can be written with a separator at its end.
    let input = json!({
        "attachment_id": id, "dest": format!("{}/", text(&folder)), "overwrite": true,
    });
    call(&setup.buhin, "attachment_export", input).unwrap();
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    setup.check();
}

#[test]
fn the_directory_of_a_destination_has_to_exist() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let missing = setup.path("missing");
    let below_a_file = setup.path("a.step").join("b.step");
    for dest in [
        text(&missing.join("b.step")),
        &format!("{}/", text(&missing)),
        text(&below_a_file),
        &format!("{}/", text(&setup.path("a.step"))),
    ] {
        let error = setup.export_fails(&id, dest, true, "io");
        assert!(error.hint().unwrap().contains("Create the directory"));
    }
    assert_eq!(setup.names(), ["a.step"]);
    setup.check();
}

#[test]
fn a_directory_is_not_replaced() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let folder = setup.path("cad");
    fs::create_dir_all(folder.join("a.step")).unwrap();
    for overwrite in [false, true] {
        setup.export_fails(&id, text(&folder), overwrite, "io");
    }
    assert!(folder.join("a.step").is_dir());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    setup.check();
}

#[cfg(unix)]
#[test]
fn a_link_is_a_file_that_exists() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let (link, target) = (setup.path("link"), setup.path("target"));
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let error = setup.export_fails(&id, text(&link), false, "conflict");
    assert_eq!(error.details()["reason"], "file_exists");
    let input = json!({"attachment_id": id, "dest": link, "overwrite": true});
    call(&setup.buhin, "attachment_export", input).unwrap();
    assert!(fs::symlink_metadata(&link).unwrap().is_file());
    assert!(!target.exists());
    setup.check();
}

#[cfg(unix)]
#[test]
fn a_device_or_link_to_one_is_not_replaced() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let link = setup.path("link");
    std::os::unix::fs::symlink("/dev/null", &link).unwrap();
    for dest in [text(&link), "/dev/null"] {
        for overwrite in [false, true] {
            let error = setup.export_fails(&id, dest, overwrite, "io");
            assert!(error.message().contains("is not a file"), "{error}");
            assert!(
                error.hint().unwrap().contains("Give the path of a file"),
                "{error}"
            );
        }
    }
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(setup.names(), ["a.step", "link"]);
    setup.check();
}

#[cfg(windows)]
#[test]
fn a_device_in_a_directory_is_not_replaced() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let folder = setup.path("cad");
    fs::create_dir(&folder).unwrap();
    let dest = folder.join("NUL");
    for overwrite in [false, true] {
        let error = setup.export_fails(&id, text(&dest), overwrite, "io");
        assert!(error.message().contains("is not a file"), "{error}");
        assert!(
            error.hint().unwrap().contains("Give the path of a file"),
            "{error}"
        );
    }
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    setup.check();
}

#[test]
fn nothing_is_exported_into_the_store() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let home = setup.home.home();
    for dest in [
        home.root().to_owned(),
        home.root().join("new.step"),
        home.database(),
        home.blobs(),
        setup.blobs()[0].clone(),
        // Nobody is told to create a directory there.
        home.root().join("missing").join("new.step"),
        home.root().join("missing/"),
        home.root().join("buhin.db/"),
        home.database().join("new.step"),
        home.tmp().join("missing").join("upload-1"),
        home.blobs().join("zz").join("new.step"),
    ] {
        for overwrite in [false, true] {
            let input = json!({"attachment_id": id, "dest": dest, "overwrite": overwrite});
            rejects(&setup.buhin, "attachment_export", input, "dest");
        }
    }
    assert!(!home.root().join("missing").exists());
    setup.check();
}

#[test]
fn only_a_download_of_the_web_view_goes_through_the_store() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let (root, tmp) = (setup.home.home().root(), setup.home.home().tmp());
    let link = setup.path("link");
    link_directory(&link, &tmp);
    fs::create_dir(tmp.join("sub")).unwrap();
    fs::create_dir(root.join("upload-dir")).unwrap();
    for dest in [
        tmp.clone(),
        tmp.join("a.step"),
        tmp.join("blob-1"),
        tmp.join("sub").join("upload-1"),
        root.join("upload-1"),
        root.join("upload-dir").join("a.step"),
        setup.home.home().blobs().join("upload-1"),
        link.join("a.step"),
    ] {
        for overwrite in [false, true] {
            let input = json!({"attachment_id": id, "dest": dest, "overwrite": overwrite});
            rejects(&setup.buhin, "attachment_export", input, "dest");
        }
        assert!(dest == tmp || !dest.exists());
    }
    fs::remove_dir(tmp.join("sub")).unwrap();

    for directory in [&tmp, &link] {
        let dest = directory.join("upload-1");
        setup.export(&id, &dest);
        assert_eq!(fs::read(tmp.join("upload-1")).unwrap(), b"x");
        let error = setup.export_fails(&id, text(&dest), false, "conflict");
        assert_eq!(error.details()["reason"], "file_exists");
        fs::write(&dest, "old").unwrap();
        let input = json!({"attachment_id": id, "dest": dest, "overwrite": true});
        call(&setup.buhin, "attachment_export", input).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"x");
        fs::remove_file(&dest).unwrap();
        assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0);
    }

    // The content is not that of the hash any more.
    fs::write(&setup.blobs()[0], "y").unwrap();
    let dest = tmp.join("upload-1");
    let input = json!({"attachment_id": id, "dest": dest});
    let error = call(&setup.buhin, "attachment_export", input).unwrap_err();
    assert_ne!(error.code().as_str(), "invalid_input");
    assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn a_share_or_a_device_is_not_opened() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    for path in [
        r"\\host.invalid\share\b.step",
        r"\\?\UNC\host.invalid\share\b.step",
        // Every Windows has this pipe. Reading it would wait forever.
        r"\\.\pipe\lsass",
    ] {
        let input = setup.input(Path::new(path), json!({}));
        rejects(&setup.buhin, "attachment_add", input, "path");
        for overwrite in [false, true] {
            let input = json!({"attachment_id": id, "dest": path, "overwrite": overwrite});
            rejects(&setup.buhin, "attachment_export", input, "dest");
        }
    }
    assert_eq!(number(&setup.home, ROWS), 1);
    assert_eq!(setup.blobs().len(), 1);
    assert_eq!(setup.names(), ["a.step"]);
    setup.check();
}

#[cfg(windows)]
#[test]
fn the_long_form_of_a_drive_is_accepted() {
    let setup = Setup::new();
    let source = setup.file("a.step", "x").canonicalize().unwrap();
    assert!(text(&source).starts_with(r"\\?\"));
    let output = setup.add(&source, json!({}));
    let id = output["attachment"]["id"].as_str().unwrap();
    setup.export(id, &source.with_file_name("b.step"));
    assert_eq!(fs::read(setup.path("b.step")).unwrap(), b"x");
    setup.check();
}

#[cfg(windows)]
#[test]
fn a_file_name_that_windows_changes_creates_nothing() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    for name in [
        "b.step:stream",
        "lamp 1:10.step",
        "a.step:x",
        "b.step::$DATA",
        "b.step.",
        "b.step ",
        "a.step.",
        "a.step . ",
    ] {
        for overwrite in [false, true] {
            let dest = setup.path(name);
            let input = json!({"attachment_id": id, "dest": dest, "overwrite": overwrite});
            rejects(&setup.buhin, "attachment_export", input, "dest");
        }
    }
    assert_eq!(setup.names(), ["a.step"]);
    assert_eq!(fs::read_to_string(setup.path("a.step")).unwrap(), "x");
    setup.check();
}

#[cfg(windows)]
#[test]
fn a_directory_with_a_space_at_the_end_does_not_exist() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let folder = setup.path("cad");
    fs::create_dir(&folder).unwrap();
    let spaced = format!("{} ", text(&folder));
    for dest in [spaced.clone(), format!("{spaced}\\b.step")] {
        let error = setup.export_fails(&id, &dest, false, "io");
        assert!(
            error
                .message()
                .contains(&format!("no directory `{spaced}`"))
        );
        assert!(error.hint().unwrap().contains("Create the directory"));
    }
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    assert_eq!(setup.names(), ["a.step", "cad"]);
    setup.check();
}

#[cfg(windows)]
#[test]
fn the_path_written_has_the_separators_of_the_platform() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let folder = setup.path("cad");
    fs::create_dir(&folder).unwrap();
    let forward = text(&folder).replace('\\', "/");
    for (dest, name) in [
        (forward.clone(), "a.step"),
        (format!("{forward}/"), "a.step"),
        (format!("{forward}/b.step"), "b.step"),
    ] {
        let input = json!({"attachment_id": id, "dest": dest, "overwrite": true});
        let output = call(&setup.buhin, "attachment_export", input).unwrap();
        assert_eq!(output["path"], json!(folder.join(name)));
    }
    setup.check();
}

#[test]
fn damaged_content_is_not_handed_out() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "content");
    let blob = &setup.blobs()[0];
    let old = setup.file("old.step", "old");
    let new = setup.path("new.step");
    for damaged in [Some("c0ntent"), Some("cont"), Some("content!"), None] {
        match damaged {
            Some(content) => fs::write(blob, content).unwrap(),
            None => fs::remove_file(blob).unwrap(),
        }
        for (dest, overwrite) in [(&new, false), (&old, true)] {
            let error = setup.export_fails(&id, text(dest), overwrite, "store");
            assert_eq!(error.details()["reason"], "corrupt", "{damaged:?}");
        }
        assert_eq!(setup.names(), ["a.step", "old.step"]);
        assert_eq!(fs::read_to_string(&old).unwrap(), "old");
    }
    fs::write(blob, "content").unwrap();
    setup.check();
}

#[test]
fn a_changed_row_does_not_lead_out_of_the_directory() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    sql(&setup.home, "UPDATE attachments SET filename = '../x.step'");
    let folder = setup.path("cad");
    fs::create_dir(&folder).unwrap();
    let output = setup.export(&id, &folder);
    assert_eq!(output["path"], json!(folder.join("x.step")));
    assert!(!setup.path("x.step").exists());
    setup.check();
}

#[test]
fn removing_keeps_the_content() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let input = json!({"attachment_id": id});
    let output = call(&setup.buhin, "attachment_remove", input.clone()).unwrap();
    assert_eq!(output, json!({"attachment_id": id, "part_id": setup.part}));
    assert_eq!(setup.attachments(), Value::Null);
    assert_eq!(setup.blobs().len(), 1);
    let report = call(&setup.buhin, "store_check", json!({})).unwrap();
    assert_eq!(report, json!({"ok": true, "orphan_blobs": 1}));
    fails(&setup.buhin, "attachment_remove", input, "not_found");

    // The name is free again.
    let new = setup.attach("a.step", "x");
    assert_ne!(new, id);
    setup.check();
}

#[test]
fn a_file_is_removed_from_the_given_part_only() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    let other = add_part(&setup.buhin, "b", 0);
    for part in [&other, UNKNOWN_ID] {
        let input = json!({"attachment_id": id, "part_id": part});
        let error = fails(&setup.buhin, "attachment_remove", input, "not_found");
        assert_eq!(error.details()["kind"], "attachment");
        assert_eq!(error.details()["id"], json!(id));
    }
    assert_eq!(number(&setup.home, ROWS), 1);
    let input = json!({"attachment_id": id, "part_id": setup.part});
    let remove = || {
        let input = input.clone();
        setup.buhin.call("attachment_remove", input, &keyed("k"))
    };
    let mut first = remove().unwrap();
    assert_eq!(number(&setup.home, ROWS), 0);
    first["replayed"] = json!(true);
    assert_eq!(remove().unwrap(), first);
    setup.check();
}

#[test]
fn a_replay_does_not_need_the_file() {
    let setup = Setup::new();
    let source = setup.file("a.step", "x");
    let input = setup.input(&source, json!({}));
    let add = |input: &Value| {
        setup
            .buhin
            .call("attachment_add", input.clone(), &keyed("k"))
    };
    let mut first = add(&input).unwrap();
    assert_eq!(first.get("replayed"), None);
    fs::remove_file(&source).unwrap();
    first["replayed"] = json!(true);
    assert_eq!(add(&input).unwrap(), first);

    let other = setup.input(&setup.file("b.step", "x"), json!({}));
    let error = add(&other).unwrap_err();
    assert_eq!(error.code().as_str(), "idempotency_conflict");

    let remove = |id: &Value| {
        let input = json!({"attachment_id": id});
        setup.buhin.call("attachment_remove", input, &keyed("k"))
    };
    let id = &first["attachment"]["id"];
    remove(id).unwrap();
    assert_eq!(remove(id).unwrap()["replayed"], true);
    let error = remove(&json!(UNKNOWN_ID)).unwrap_err();
    assert_eq!(error.code().as_str(), "idempotency_conflict");
    assert_eq!(number(&setup.home, ROWS), 0);
    setup.check();
}

#[test]
fn a_stand_in_is_read_instead_of_the_path() {
    let setup = Setup::new();
    for (number, path) in FOREIGN.into_iter().enumerate() {
        let content = format!("content {number}");
        let stand_in = setup.file("stand-in", &content);
        let part = add_part(&setup.buhin, &format!("part {number}"), 0);
        let input = json!({"part_id": part, "path": path});
        let add = |stand_in: &Path| {
            let meta = standing_in(path, stand_in);
            setup.buhin.call("attachment_add", input.clone(), &meta)
        };
        let first = add(&stand_in).unwrap();
        assert_eq!(first["attachment"]["filename"], "a.step", "{path}");
        assert_eq!(first["attachment"]["media_type"], "model/step");
        let id = first["attachment"]["id"].as_str().unwrap();
        let copy = setup.path("copy");
        setup.export(id, &copy);
        assert_eq!(fs::read_to_string(&copy).unwrap(), content);
        fs::remove_file(copy).unwrap();

        // The stand-in is no part of the request.
        for other in [setup.file("other", "other"), setup.path("missing")] {
            let mut again = add(&other).unwrap();
            assert_eq!(again["replayed"].take(), true);
            again.as_object_mut().unwrap().remove("replayed");
            assert_eq!(again, first);
        }
    }
    setup.check();
}

#[test]
fn the_errors_of_a_stand_in_name_the_path() {
    let setup = Setup::new();
    let missing = setup.path("stand-in");
    let large = setup.path("large");
    let file = File::create(&large).unwrap();
    file.set_len(256 * 1024 * 1024 + 1).unwrap();
    drop(file);
    for path in FOREIGN {
        let add = |stand_in: &Path| {
            let meta = standing_in("k", stand_in);
            let input = setup.input(Path::new(path), json!({}));
            setup.buhin.call("attachment_add", input, &meta)
        };
        for stand_in in [missing.as_path(), setup.dir.path()] {
            let error = add(stand_in).unwrap_err();
            assert_eq!(error.code().as_str(), "io");
            names_only(&error, path, stand_in);
        }
        let error = add(&large).unwrap_err();
        assert_eq!(error.code().as_str(), "invalid_input");
        assert_eq!(error.details()["field"], "path");
    }
    assert_eq!(number(&setup.home, ROWS), 0);
    setup.check();
}

#[test]
fn an_export_writes_the_stand_in_instead_of_the_destination() {
    let setup = Setup::new();
    let id = setup.attach("a.step", "x");
    // A row that another program changed has a name that is not safe.
    sql(
        &setup.home,
        "UPDATE attachments SET filename = '../b:c.step'",
    );
    let existing = setup.path("existing");
    fs::write(&existing, "longer than the content").unwrap();
    let inside = setup.home.home().root().join("x");
    for dest in FOREIGN.into_iter().chain([text(&inside), text(&existing)]) {
        for stand_in in [setup.path("new"), existing.clone()] {
            let input = json!({"attachment_id": id, "dest": dest});
            let meta = standing_in("k", &stand_in);
            let output = setup.buhin.call("attachment_export", input, &meta);
            assert_eq!(output.unwrap()["path"], "b_c.step", "{dest}");
            assert_eq!(fs::read_to_string(&stand_in).unwrap(), "x");
            fs::remove_file(stand_in).unwrap();
        }
    }
    assert!(!inside.exists());

    let export = |stand_in: &Path| {
        let input = json!({"attachment_id": id, "dest": FOREIGN[0]});
        let meta = standing_in("k", stand_in);
        let error = setup.buhin.call("attachment_export", input, &meta);
        error.unwrap_err()
    };
    let stand_in = setup.path("none").join("stand-in");
    let error = export(&stand_in);
    assert_eq!(error.code().as_str(), "io");
    names_only(&error, FOREIGN[0], &stand_in);

    // After an error halfway nothing is left.
    let blob = setup.blobs().remove(0);
    fs::write(&blob, "y").unwrap();
    export(&setup.path("stand-in"));
    fs::write(&blob, "x").unwrap();
    assert_eq!(setup.names(), ["a.step"]);
    sql(&setup.home, "UPDATE attachments SET filename = 'a.step'");
    setup.check();
}

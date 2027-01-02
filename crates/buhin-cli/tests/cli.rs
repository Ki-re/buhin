//! One call per process: input, output, exit codes and the built-in commands.
#![cfg(test)]

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use buhin_core::home::{self, Home, PLACE};
use buhin_core::op::{Idempotency, OpKind};
use buhin_core::testkit::TestHome;
use dodai::testkit::process::{collect, finish};
use serde_json::{Value, json};

use common::{
    add_part, assert_clean, buhin, exchange_files, expect_store, is_remote, on_hand, part_count,
    run, run_with_stdin,
};

/// The arguments of a `part_create`, followed by `more`.
fn create<'a>(key: &'a str, more: &[&'a str]) -> Vec<&'a str> {
    let mut arguments = vec!["part_create", "category=other", "--idempotency-key", key];
    arguments.extend(more);
    arguments
}

#[test]
fn values_are_text_where_the_schema_accepts_text() {
    let test = TestHome::new();
    let home = test.home().root();
    let arguments = create(
        "a",
        &[
            "name=Regulator",
            "mpn=7805",
            "initial_stock=5",
            "tags=[\"a\", \"b\"]",
            "notes=a=b=c",
            "location=",
        ],
    );
    let part = run(home, &arguments).json()["part"].take();
    assert_eq!(part["mpn"], "7805");
    assert_eq!(part["on_hand"], 5);
    assert_eq!(part["tags"], json!(["a", "b"]));
    assert_eq!(part["notes"], "a=b=c");
    assert_clean(test.home());
}

#[test]
fn bad_arguments_name_the_field() {
    let test = TestHome::new();
    let home = test.home().root().join("none");
    for (arguments, field) in [
        (
            create("a", &["name=A", "initial_stock=many"]),
            "initial_stock",
        ),
        (create("a", &["name=A", "name=B"]), "name"),
        (create("a", &["name"]), "arguments"),
        (create("a", &["--colour"]), "arguments"),
        (create("a", &["--force"]), "arguments"),
        (
            create("a", &["--json", "{}", "--json-file", "x"]),
            "arguments",
        ),
        (create("a", &["--json", "{name: A}"]), "json"),
        (create("a", &["--json", "[1]"]), "json"),
        (vec![], "arguments"),
        (vec!["schema"], "arguments"),
        (vec!["ops", "--colour"], "arguments"),
    ] {
        let error = run(&home, &arguments).error(2, "invalid_input");
        assert_eq!(error["details"]["field"], field, "{error}");
    }
    let stdin = run_with_stdin(&home, &create("a", &["--json", "-"]), b"[]");
    assert_eq!(stdin.error(2, "invalid_input")["details"]["field"], "json");
    assert!(!home.exists());

    // The registry knows the fields, so it reports an unknown one.
    let arguments = create("a", &["name=A", "colour=red"]);
    let error = run(test.home().root(), &arguments).error(2, "invalid_input");
    assert_eq!(error["details"]["field"], "*");
    assert_clean(test.home());
}

#[test]
fn json_input_comes_from_an_argument_stdin_or_a_file() {
    let test = TestHome::new();
    let home = test.home().root();
    let file = home.join("input.json");
    let file_name = file.to_str().unwrap();
    let json = |name: &str| format!(r#"{{"name": "{name}", "notes": "from json"}}"#);

    let inline = json("Inline");
    let mut parts = vec![run(
        home,
        &create("1", &["--json", &inline, "notes=argument"]),
    )];
    let arguments = create("2", &["--json", "-", "notes=argument"]);
    parts.push(run_with_stdin(home, &arguments, json("Stdin Ω").as_bytes()));
    fs::write(&file, json("File")).unwrap();
    parts.push(run(
        home,
        &create("3", &["--json-file", file_name, "notes=argument"]),
    ));
    fs::write(&file, format!("\u{feff}{}", json("Marked"))).unwrap();
    parts.push(run(home, &create("4", &["--json-file", file_name])));

    let parts: Vec<Value> = parts
        .iter()
        .map(|part| part.json()["part"].take())
        .collect();
    let field = |name: &str| {
        parts
            .iter()
            .map(|part| part[name].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(field("name"), ["Inline", "Stdin Ω", "File", "Marked"]);
    assert_eq!(
        field("notes"),
        ["argument", "argument", "argument", "from json"]
    );
    assert_clean(test.home());
}

#[test]
fn every_class_of_error_has_its_exit_code() {
    let test = TestHome::new();
    let home = test.home().root();
    let part = add_part(home, "Relay", 1);
    let part_id = format!("part_id={part}");
    let maker = ["manufacturer=Example", "mpn=X1"];
    run(home, &create("mpn", &["name=First", maker[0], maker[1]])).json();

    run(home, &["part_get", "part_id=1"]).error(2, "invalid_input");
    run(home, &["part_got", &part_id]).error(2, "unknown_op");
    run(home, &["part_create", "name=A", "category=other"]).error(2, "idempotency_key_required");
    let unknown = "part_id=01940000-0000-7000-8000-000000000000";
    run(home, &["part_get", unknown]).error(3, "not_found");
    run(home, &create("b", &["name=Second", maker[0], maker[1]])).error(4, "conflict");
    run(home, &create("c", &["name=relay"])).error(4, "possible_duplicate");
    run(home, &create("mpn", &["name=Other"])).error(4, "idempotency_conflict");
    let remove = ["stock_remove", &part_id, "quantity=2", "reason=lost"];
    let remove = [&remove[..], &["--idempotency-key", "d"]].concat();
    run(home, &remove).error(4, "insufficient_stock");
    run(home, &create("e", &["--json-file", "no-such-file.json"])).error(1, "io");
    assert_eq!(part_count(home), 2);
    assert_clean(test.home());

    if is_remote() {
        // No server starts on such a store.
        return;
    }
    let foreign = TestHome::new();
    fs::write(
        home::database(foreign.home()),
        "this is no database, but a text of some length",
    )
    .unwrap();
    run(foreign.home().root(), &["store_info"]).error(1, "store");
}

#[test]
fn json_output_is_ascii() {
    let test = TestHome::new();
    let home = test.home().root();
    let name = "name=4.7 kΩ 10 µF";
    let created = run(home, &create("a", &[name]));
    assert!(created.stdout.is_ascii());
    assert!(created.stdout.contains("4.7 k\\u03a9 10 \\u00b5F"));
    assert_eq!(created.stdout.lines().count(), 1);
    assert_eq!(created.json()["part"]["name"], "4.7 kΩ 10 µF");

    // `error` asserts the same for stderr.
    let error = run(home, &create("b", &[name])).error(4, "possible_duplicate");
    assert_eq!(error["details"]["candidates"][0]["name"], "4.7 kΩ 10 µF");

    let part_id = format!("part_id={}", created.json()["part"]["id"].as_str().unwrap());
    let pretty = run(home, &["part_get", &part_id, "--pretty"]);
    assert!(pretty.stdout.starts_with("{\n  \"part\": {\n"));
    assert!(pretty.stdout.is_ascii());
    assert_eq!(pretty.json()["part"], created.json()["part"]);
    assert_clean(test.home());
}

#[test]
fn raw_prints_the_text_of_a_field() {
    let test = TestHome::new();
    let store = Home::resolve(Some(test.home().root().join("Ωµ")), PLACE).unwrap();
    let home = store.root();
    expect_store(home);
    let raw = run(home, &["store_info", "--raw", "home"]);
    assert_eq!(
        (raw.exit, raw.stdout),
        (0, home.to_str().unwrap().to_owned())
    );

    for field in ["part", "replayed", "name"] {
        let error = run(home, &create("a", &["name=A", "--raw", field])).error(2, "invalid_input");
        assert_eq!(error["details"]["field"], "raw");
    }
    assert_eq!(part_count(home), 0);
    assert_clean(&store);
}

/// The names in a directory.
fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn out_writes_a_file_and_replaces_none_unasked() {
    let test = TestHome::new();
    let home = test.home().root();
    // Not a store, only a directory for the files.
    let files = TestHome::new();
    let folder = files.home().root();
    let file = folder.join("result.json");
    let path = file.to_str().unwrap();
    let read = || fs::read_to_string(&file).unwrap();

    let written = run(home, &create("a", &["name=A", "--out", path]));
    assert_eq!((written.exit, written.stdout.as_str()), (0, ""));
    let first = read();
    let result: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(result["part"]["name"], "A");

    let error = run(home, &create("b", &["name=B", "--out", path])).error(4, "conflict");
    assert_eq!(error["details"]["reason"], "file_exists");
    assert!(error["hint"].as_str().unwrap().contains("--force"));
    assert_eq!((read(), part_count(home)), (first, 1));

    // A failed call changes no file and leaves none behind.
    fs::write(&file, "old").unwrap();
    run(home, &create("c", &["name=a", "--out", path, "--force"])).error(4, "possible_duplicate");
    assert_eq!(read(), "old");
    let new = folder.join("new.json");
    let new = new.to_str().unwrap();
    run(home, &create("c", &["name=a", "--out", new])).error(4, "possible_duplicate");
    assert_eq!(names(folder), ["result.json"]);

    // The longer old content is gone completely.
    fs::write(&file, "old".repeat(1000)).unwrap();
    let raw = ["store_info", "--raw", "home", "--out", path, "--force"];
    assert_eq!(run(home, &raw).exit, 0);
    assert_eq!(read(), home.to_str().unwrap());
    assert_eq!(names(folder), ["result.json"]);
    assert_clean(test.home());
}

#[test]
fn out_does_not_write_into_the_store() {
    if is_remote() {
        // The store is on another machine; `remote.rs` has the test for a local one beside it.
        return;
    }
    let test = TestHome::new();
    let home = test.home().root();
    let part = add_part(home, "Relay", 1);
    let files = TestHome::new();
    let source = files.home().root().join("a.txt");
    fs::write(&source, "content").unwrap();
    let add = [
        "attachment_add".to_owned(),
        format!("part_id={part}"),
        format!("path={}", source.display()),
    ];
    let added = run(home, &add.each_ref().map(String::as_str)).json();
    let sha256 = added["attachment"]["sha256"].as_str().unwrap();
    let blob = home::blob(test.home(), sha256).unwrap();

    let new = [
        home.join("x.json"),
        home::tmp(test.home()).join("upload-x"),
        home::blobs(test.home()).join("x"),
        // Nobody is told to create a directory there.
        home.join("missing").join("x.json"),
        home.join("missing/"),
        home::tmp(test.home()).join("missing").join("upload-x"),
        home::blobs(test.home()).join("zz").join("q"),
    ];
    let old = [
        home.to_owned(),
        home::blobs(test.home()),
        home::tmp(test.home()),
        home::database(test.home()),
        home.join("buhin.db/"),
        home.join("buhin.db-wal"),
        blob.clone(),
    ];
    for path in old.iter().chain(&new) {
        let path = path.to_str().unwrap();
        for arguments in [
            vec!["store_info", "--out", path, "--force"],
            create("b", &["name=B", "--out", path]),
        ] {
            let error = run(home, &arguments).error(2, "invalid_input");
            assert_eq!(error["details"]["field"], "out", "{path}");
        }
    }
    for path in new {
        assert!(!path.exists(), "{path:?}");
    }
    assert_eq!(fs::read(&blob).unwrap(), b"content");
    assert_eq!((part_count(home), on_hand(home, &part)), (1, 1));
    assert_clean(test.home());
}

#[cfg(windows)]
#[test]
fn out_does_not_open_a_share_or_a_device() {
    let test = TestHome::new();
    let home = test.home().root();
    for path in [
        r"\\host.invalid\share\x.json",
        r"\\?\UNC\host.invalid\share\x.json",
        "NUL",
    ] {
        for arguments in [
            vec!["store_info", "--out", path],
            vec!["store_info", "--out", path, "--force"],
            create("a", &["name=A", "--out", path]),
            create("a", &["name=A", "--out", path, "--force"]),
        ] {
            let error = run(home, &arguments).error(2, "invalid_input");
            assert_eq!(error["details"]["field"], "out", "{path}");
        }
    }
    assert_eq!(part_count(home), 0);
    assert_clean(test.home());
}

#[cfg(windows)]
#[test]
fn out_accepts_the_long_form_of_a_drive_with_slashes() {
    let test = TestHome::new();
    // Not a store, only a directory for the file.
    let files = TestHome::new();
    let folder = files.home().root().canonicalize().unwrap();
    let file = folder.join("x.json");
    let sent = file.to_str().unwrap().replace('\\', "/");
    assert!(sent.starts_with("//?/"));
    let written = run(test.home().root(), &["store_info", "--out", &sent]);
    assert_eq!((written.exit, written.stdout.as_str()), (0, ""));
    assert!(file.is_file());
}

#[test]
fn a_write_without_a_place_for_its_result_has_no_effect() {
    let test = TestHome::new();
    let home = test.home().root();
    let files = TestHome::new();
    let folder = files.home().root();
    fs::create_dir(folder.join("sub")).unwrap();
    let long = "x".repeat(300);
    for name in ["missing/x.json", "missing/", "sub", "sub/", &long] {
        let path = folder.join(name);
        let path = path.to_str().unwrap();
        for more in [
            &["name=A", "--out", path][..],
            &["name=A", "--out", path, "--force"],
        ] {
            run(home, &create("a", more)).error(1, "io");
        }
    }
    assert_eq!(part_count(home), 0);
    assert_eq!(names(folder), ["sub"]);
    assert!(names(&folder.join("sub")).is_empty());
    assert_clean(test.home());
}

#[test]
fn a_relative_out_belongs_to_the_working_directory() {
    let test = TestHome::new();
    let files = TestHome::new();
    let folder = files.home().root();
    let sub = folder.join("sub");
    fs::create_dir(&sub).unwrap();
    // The first call creates the store as well.
    let store = Home::resolve(Some(test.home().root().join("new")), PLACE).unwrap();
    expect_store(store.root());
    for path in ["a.json", "../b.json"] {
        let mut command = buhin(store.root());
        command.args(["store_info", "--out", path]);
        assert_eq!(finish(command.current_dir(&sub)).exit, 0);
    }
    assert_eq!(names(&sub), ["a.json"]);
    assert_eq!(names(folder), ["b.json", "sub"]);
    assert_clean(&store);
}

#[cfg(unix)]
#[test]
fn out_replaces_a_link_and_not_its_target() {
    let test = TestHome::new();
    let home = test.home().root();
    let files = TestHome::new();
    let folder = files.home().root();
    let (link, target) = (folder.join("link"), folder.join("target"));
    fs::write(&target, "old").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let path = link.to_str().unwrap();
    run(home, &["store_info", "--out", path]).error(4, "conflict");
    let replaced = run(home, &["store_info", "--out", path, "--force"]);
    assert_eq!(replaced.exit, 0, "{replaced:?}");
    assert!(fs::symlink_metadata(&link).unwrap().is_file());
    assert_eq!(fs::read(&target).unwrap(), b"old");
    assert_clean(test.home());
}

#[cfg(unix)]
#[test]
fn out_does_not_replace_a_link_to_a_device() {
    let test = TestHome::new();
    let home = test.home().root();
    let files = TestHome::new();
    let folder = files.home().root();
    let link = folder.join("link");
    std::os::unix::fs::symlink("/dev/null", &link).unwrap();
    for path in [link.to_str().unwrap(), "/dev/null"] {
        for arguments in [
            vec!["store_info", "--out", path],
            vec!["store_info", "--out", path, "--force"],
            create("a", &["name=A", "--out", path]),
            create("a", &["name=A", "--out", path, "--force"]),
        ] {
            let error = run(home, &arguments).error(1, "io");
            assert!(
                error["message"].as_str().unwrap().contains("is not a file"),
                "{error}"
            );
            assert!(
                error["hint"]
                    .as_str()
                    .unwrap()
                    .contains("Give the path of a file"),
                "{error}"
            );
        }
    }
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(part_count(home), 0);
    assert_eq!(names(folder), ["link"]);
    assert_clean(test.home());
}

/// Windows shows that a file cannot be replaced only when it is tried.
#[cfg(windows)]
#[test]
fn a_file_that_another_program_holds_open_keeps_its_content() {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_SHARE_READ: u32 = 0x1;
    let test = TestHome::new();
    let home = test.home().root();
    let files = TestHome::new();
    let folder = files.home().root();
    let file = folder.join("open.csv");
    fs::write(&file, "old").unwrap();
    let mut options = fs::File::options();
    let open = options.read(true).share_mode(FILE_SHARE_READ);
    let open = open.open(&file).unwrap();
    let arguments = ["name=A", "--out", file.to_str().unwrap(), "--force"];
    let error = run(home, &create("a", &arguments)).error(1, "io");
    assert!(error["hint"].as_str().unwrap().contains("did take effect"));
    drop(open);
    assert_eq!(part_count(home), 1);
    assert_eq!(fs::read(&file).unwrap(), b"old");
    assert_eq!(names(folder), ["open.csv"]);

    // The same call again gets the result.
    assert_eq!(run(home, &create("a", &arguments)).exit, 0);
    let result: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(result["replayed"], true);
    assert_clean(test.home());
}

#[test]
fn a_result_that_cannot_be_printed_is_reported_with_the_way_to_get_it() {
    let test = TestHome::new();
    let home = test.home().root();
    let arguments = create("a", &["--json", "-"]);
    let mut child = buhin(home)
        .args(&arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The process waits for its input, so its stdout is closed before it has anything to print.
    drop(child.stdout.take());
    let sent = child.stdin.take().unwrap().write_all(br#"{"name": "A"}"#);
    let output = collect(child);
    sent.unwrap();
    let error = output.error(1, "io");
    assert!(error["hint"].as_str().unwrap().contains("did take effect"));

    let again = run_with_stdin(home, &arguments, br#"{"name": "A"}"#).json();
    assert_eq!(again["replayed"], true);
    assert_eq!(part_count(home), 1);
    assert_clean(test.home());
}

#[test]
fn an_unknown_operation_suggests_the_closest_one() {
    let test = TestHome::new();
    let home = test.home().root().join("none");
    for arguments in [&["part_craete", "name=A"][..], &["schema", "create_part"]] {
        let error = run(&home, arguments).error(2, "unknown_op");
        assert!(error["hint"].as_str().unwrap().contains("`part_create`"));
    }
    assert!(!home.exists());
}

#[test]
fn help_for_an_operation_names_the_right_form() {
    let test = TestHome::new();
    let home = test.home().root().join("none");
    for word in ["part_get", "nope"] {
        let error = run(&home, &["help", word]).error(2, "invalid_input");
        let hint = error["hint"].as_str().unwrap();
        assert!(hint.contains("`buhin <operation> --help`"), "{hint}");
    }
    for arguments in [&["help"][..], &["help", "ops"]] {
        let help = run(&home, arguments);
        assert_eq!((help.exit, help.stderr.as_str()), (0, ""));
    }
    assert!(!home.exists());
}

#[test]
fn the_export_example_of_the_guide_saves_a_file() {
    let test = TestHome::new();
    let home = test.home().root();
    let project = ["project_create", "name=Lamp", "slug=lamp"];
    run(home, &[&project[..], &["--idempotency-key", "p"]].concat()).json();

    let guide = run(home, &["guide"]).stdout;
    let example = guide
        .lines()
        .find_map(|line| line.strip_prefix("  buhin bom_export "))
        .unwrap();
    let mut command = buhin(home);
    command.arg("bom_export").args(example.split(' '));
    let files = TestHome::new();
    let folder = files.home().root();
    let export = finish(command.current_dir(folder));
    assert_eq!((export.exit, export.stdout.as_str()), (0, ""), "{export:?}");
    let file = example.split(' ').next_back().unwrap();
    let csv = fs::read_to_string(folder.join(file)).unwrap();
    assert!(csv.lines().next().unwrap().contains(','), "{csv}");
    assert_clean(test.home());
}

#[test]
fn the_readme_calls_operations_that_exist() {
    let readme = include_str!("../../../README.md");
    let called: Vec<_> = readme
        .split("buhin ")
        .skip(1)
        .filter_map(|text| text.split([' ', '`', '\r', '\n']).next())
        .filter(|word| word.contains('_'))
        .collect();
    assert!(!called.is_empty());
    for name in called {
        assert!(buhin_core::ops::registry().get(name).is_some(), "{name}");
    }
}

#[test]
fn describing_the_operations_opens_no_store() {
    let test = TestHome::new();
    let home = test.home().root().join("none");
    let registry = buhin_core::ops::registry();

    let ops = run(&home, &["ops"]);
    assert_eq!(ops.exit, 0);
    // The list follows its legend.
    let (_, list) = ops.stdout.rsplit_once("\n\n").unwrap();
    assert_eq!(list.lines().count(), registry.iter().count());
    let guide = run(&home, &["guide"]);
    assert!(guide.stdout.ends_with(&ops.stdout));
    for (operation, line) in registry.iter().zip(list.lines()) {
        let kind = match operation.kind {
            OpKind::Read => "R",
            OpKind::Write {
                idempotency: Idempotency::Required,
            } => "W!",
            OpKind::Write { .. } => "W",
        };
        let columns: Vec<_> = line.split_whitespace().take(2).collect();
        assert_eq!(columns, [operation.name, kind]);

        let schema = run(&home, &["schema", operation.name]);
        assert!(schema.stdout.is_ascii());
        let expected = json!({
            "input": operation.input_schema,
            "output": operation.output_schema,
        });
        assert_eq!(schema.json(), expected);
        let help = run(&home, &[operation.name, "--help"]);
        assert_eq!((help.exit, help.stderr.as_str()), (0, ""));
        assert!(help.stdout.contains(operation.name));
    }
    let schema = run(&home, &["schema", "part_get", "--pretty"]);
    assert!(schema.stdout.starts_with("{\n  \"input\": {\n"));
    let help = run(&home, &["--help"]);
    assert_eq!((help.exit, help.stderr.as_str()), (0, ""));
    assert_eq!(
        run(&home, &["--version"]).stdout,
        concat!("buhin ", env!("CARGO_PKG_VERSION"), "\n")
    );
    assert!(!home.exists());
}

#[test]
fn flags_win_over_the_environment_and_the_later_flag_over_the_earlier() {
    let test = TestHome::new();
    let home = test.home().root();
    let path = |name: &str| home.join(name).to_str().unwrap().to_owned();
    let (variable, before, after) = (path("variable"), path("before"), path("after"));
    let store = |arguments: &[&str]| {
        let result = run(Path::new(&variable), arguments).json();
        result["home"].as_str().unwrap().to_owned()
    };
    expect_store(Path::new(&variable));
    assert_eq!(store(&["store_info"]), variable);
    assert_eq!(store(&["--home", &before, "store_info"]), before);
    assert_eq!(store(&["store_info", "--home", &after]), after);
    let both = ["--home", &before, "store_info", "--home", &after];
    assert_eq!(store(&both), after);

    let part_id = format!("part_id={}", add_part(home, "Relay", 0));
    let mut used = BTreeSet::new();
    let mut actor = |before: &[&str], after: &[&str], variable: Option<&str>| {
        let key = format!("{before:?}{after:?}{variable:?}");
        assert!(used.insert(key.clone()));
        let add = ["stock_add", &part_id, "quantity=1", "reason=purchase"];
        let mut command = buhin(home);
        command.args(before).args(add).args(after);
        command.args(["--idempotency-key", &key]);
        if let Some(variable) = variable {
            command.env("BUHIN_ACTOR", variable);
        }
        finish(&mut command).json()["movement"]["actor"].take()
    };
    let (a, b) = (&["--actor", "a"][..], &["--actor", "b"][..]);
    assert_eq!(actor(&[], &[], Some("env")), "env");
    assert_eq!(actor(a, &[], Some("env")), "a");
    assert_eq!(actor(&[], b, Some("env")), "b");
    assert_eq!(actor(a, b, None), "b");
    assert_eq!(actor(&["--actor", ""], &[], Some("env")), "env");
    // Outputs omit what is empty.
    assert_eq!(actor(&[], &[], None), Value::Null);
    assert_clean(test.home());
}

#[test]
fn a_repeated_call_with_the_same_key_is_replayed() {
    let test = TestHome::new();
    let home = test.home().root();
    let part = add_part(home, "Relay", 0);
    let part_id = format!("part_id={part}");
    let add = [
        "stock_add",
        &part_id,
        "quantity=3",
        "reason=purchase",
        "--idempotency-key",
        "k",
    ];
    let first = run(home, &add).json();
    assert_eq!(first["replayed"], Value::Null);
    let second = run(home, &add).json();
    assert_eq!(second["replayed"], true);
    assert_eq!(second["movement"], first["movement"]);
    assert_eq!(on_hand(home, &part), 3);
    assert_clean(test.home());
}

#[cfg(not(feature = "web"))]
#[test]
fn without_the_web_feature_serve_is_unavailable_and_cli_still_works() {
    let test = TestHome::new();
    let home = test.home().root();
    run(home, &["serve"]).error(2, "unknown_op");
    let part = add_part(home, "Relay", 2);
    assert_eq!(on_hand(home, &part), 2);
    assert!(!run(home, &["guide"]).stdout.contains("buhin serve"));
    assert_clean(test.home());
}

#[test]
fn files_go_in_and_out() {
    let test = TestHome::new();
    let home = test.home().root();
    exchange_files(|op, input| run(home, &[op, "--json", &input.to_string()]).json());
    assert_clean(test.home());
}

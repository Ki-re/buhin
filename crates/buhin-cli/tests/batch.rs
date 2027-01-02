//! `buhin batch`: one answer per line, in order, each call on its own.
#![cfg(test)]

mod common;

use buhin_core::home;
use buhin_core::testkit::TestHome;
use dodai::testkit::process::Conversation;
use serde_json::{Value, json};

use common::{
    assert_clean, batch_line, buhin, exchange_files, is_remote, part_count, run_with_stdin,
};

fn part(name: &str) -> Value {
    json!({"name": name, "category": "other"})
}

fn answers(stdout: &str) -> Vec<Value> {
    let lines = stdout.lines().map(serde_json::from_str);
    lines.collect::<Result<_, _>>().unwrap()
}

#[test]
fn answers_each_line_before_the_next_is_sent() {
    let test = TestHome::new();
    let home = test.home().root();
    let mut batch = Conversation::start(buhin(home).arg("batch").args(["--actor", "robot"]));
    for name in ["Relay Ω", "Fuse", "Motor"] {
        let answer = batch.ask(&batch_line(
            "part_create",
            part(name),
            name.trim_end_matches(" Ω"),
        ));
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(answer["result"]["part"]["name"], name);
    }
    let fuse = batch.ask(&batch_line("part_create", part("Fuse"), "Fuse"));
    assert_eq!(fuse["result"]["replayed"], true);
    let input = json!({
        "part_id": fuse["result"]["part"]["id"], "quantity": 2, "reason": "purchase",
        "idempotency_key": "in the input",
    });
    let added = batch.ask(&json!({"op": "stock_add", "input": input}));
    assert_eq!(added["result"]["movement"]["actor"], "robot");
    assert!(batch.close().success());
    assert_eq!(part_count(home), 3);
    assert_clean(test.home());
}

#[test]
fn a_bad_line_gets_an_error_and_changes_nothing_else() {
    let test = TestHome::new();
    let home = test.home().root();
    let mut input = Vec::new();
    let mut expected = Vec::new();
    let mut line = |bytes: &[u8], outcome: Option<(&'static str, Option<&'static str>)>| {
        input.extend_from_slice(bytes);
        input.push(b'\n');
        expected.push(outcome);
    };
    let create = |name: &str| batch_line("part_create", part(name), name).to_string();
    let malformed = Some(("invalid_input", Some("line")));
    line(create("First").as_bytes(), None);
    line(b"{\"op\": ", malformed);
    line(b"{\"op\": \"\xff\"}", malformed);
    line(b"", malformed);
    line(b"[\"store_info\", {}]", malformed);
    line(b"{\"op\": \"store_info\", \"actor\": \"me\"}", malformed);
    line(b"{\"op\": \"store_info\", \"input\": []}", malformed);
    line(b"{\"input\": {}}", malformed);
    line(b"{\"op\": \"part_craete\"}", Some(("unknown_op", None)));
    line(
        b"{\"op\": \"part_get\"}",
        Some(("invalid_input", Some("part_id"))),
    );
    line(
        create("first").as_bytes(),
        Some(("possible_duplicate", None)),
    );
    line(create("Second").as_bytes(), None);
    // The last line has no newline and still counts.
    input.extend_from_slice(b"{\"op\": \"store_info\"}");
    expected.push(None);

    let outcome = run_with_stdin(home, &["batch"], &input);
    assert_eq!((outcome.exit, outcome.stderr.as_str()), (0, ""));
    let answers = answers(&outcome.stdout);
    assert_eq!(answers.len(), expected.len());
    for (answer, expected) in answers.iter().zip(expected) {
        match expected {
            None => assert_eq!(answer["ok"], true, "{answer}"),
            Some((code, field)) => {
                assert_eq!(answer["ok"], false, "{answer}");
                assert_eq!(answer["error"]["code"], code, "{answer}");
                assert_eq!(
                    answer["error"]["details"]["field"].as_str(),
                    field,
                    "{answer}"
                );
            }
        }
    }
    assert_eq!(answers[12]["result"]["counts"]["parts"], 2);
    assert_clean(test.home());
}

#[test]
fn the_store_is_created_by_the_first_call_of_a_known_operation() {
    let test = TestHome::new();
    let home = test.home().root().join("none");
    let empty = run_with_stdin(&home, &["batch"], b"");
    assert_eq!((empty.exit, empty.stdout.as_str()), (0, ""));

    let input = b"nonsense\n{\"op\": \"create_part\"}\n";
    let outcome = run_with_stdin(&home, &["batch"], input);
    assert_eq!(outcome.exit, 0);
    let answers = answers(&outcome.stdout);
    assert_eq!(answers[0]["error"]["code"], "invalid_input");
    assert_eq!(answers[1]["error"]["code"], "unknown_op");
    let hint = answers[1]["error"]["hint"].as_str().unwrap();
    assert!(hint.contains("`part_create`"), "{hint}");
    assert_eq!(answers.len(), 2);
    assert!(!home.exists());
}

#[test]
fn an_unusable_store_is_the_error_of_each_line() {
    if is_remote() {
        // No server starts on such a store.
        return;
    }
    let test = TestHome::new();
    let text = "this is no database, but a text of some length";
    std::fs::write(home::database(test.home()), text).unwrap();
    let mut batch = Conversation::start(buhin(test.home().root()).arg("batch"));
    for _ in 0..2 {
        let answer = batch.ask(&json!({"op": "store_info"}));
        assert_eq!(answer["error"]["code"], "store", "{answer}");
    }
    // The next line tries to open the store again.
    std::fs::remove_file(home::database(test.home())).unwrap();
    assert_eq!(batch.ask(&json!({"op": "store_info"}))["ok"], true);
    assert!(batch.close().success());
    assert_clean(test.home());
}

#[test]
fn files_go_in_and_out() {
    let test = TestHome::new();
    let mut batch = Conversation::start(buhin(test.home().root()).arg("batch"));
    exchange_files(|op, input| {
        let mut answer = batch.ask(&json!({"op": op, "input": input}));
        assert_eq!(answer["ok"], true, "{answer}");
        answer["result"].take()
    });
    assert!(batch.close().success());
    assert_clean(test.home());
}

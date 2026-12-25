//! Many processes on one store.
#![cfg(test)]

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use buhin_core::home::Home;
use buhin_core::testkit::TestHome;
use serde_json::{Value, json};

use common::{
    Conversation, add_part, assert_clean, batch_line, buhin, on_hand, part_count, run, wait,
};

const PROCESSES: usize = 8;
const ROUNDS: usize = 3;

/// Starts the processes, then gives each its line at the same time. The answers are in order.
fn race(home: &Path, line: impl Fn(usize) -> Value) -> Vec<Value> {
    let mut batches: Vec<_> = (0..PROCESSES)
        .map(|_| Conversation::start(buhin(home).arg("batch")))
        .collect();
    // An answer to a malformed line proves that the process runs and has opened no store.
    for batch in &mut batches {
        batch.send_line("ready?");
    }
    for batch in &batches {
        assert_eq!(batch.receive()["ok"], false);
    }
    for (index, batch) in batches.iter_mut().enumerate() {
        batch.send(&line(index));
    }
    let answers = batches.iter().map(Conversation::receive).collect();
    for batch in batches {
        assert!(batch.close().success());
    }
    answers
}

/// How many answers are results; every other one has to be this error.
#[track_caller]
fn wins(answers: &[Value], otherwise: &str) -> usize {
    let (won, lost): (Vec<_>, Vec<_>) = answers.iter().partition(|answer| answer["ok"] == true);
    for answer in lost {
        assert_eq!(answer["error"]["code"], otherwise, "{answer}");
    }
    won.len()
}

fn change(part: &str, quantity: i64, reason: &str) -> Value {
    json!({"part_id": part, "quantity": quantity, "reason": reason})
}

#[test]
fn many_processes_create_the_store_together() {
    for _ in 0..ROUNDS {
        let test = TestHome::new();
        let store = Home::resolve(Some(test.home().root().join("new"))).unwrap();
        let answers = race(store.root(), |index| {
            let name = format!("Part {index}");
            let input = json!({"name": name, "category": "other"});
            batch_line("part_create", input, &name)
        });
        assert_eq!(wins(&answers, ""), PROCESSES);
        assert_eq!(part_count(store.root()), PROCESSES as i64);
        assert_clean(&store);
    }
}

#[test]
fn racing_removals_never_take_more_than_there_is() {
    let test = TestHome::new();
    let home = test.home().root();
    for round in 0..ROUNDS {
        let part = add_part(home, &"x".repeat(round + 1), 11);
        // Three times 3 fit into 11, and the 2 that remain are too few.
        let answers = race(home, |index| {
            batch_line(
                "stock_remove",
                change(&part, 3, "lost"),
                &format!("{round}/{index}"),
            )
        });
        assert_eq!(wins(&answers, "insufficient_stock"), 3);
        assert_eq!(on_hand(home, &part), 2);
    }
    assert_clean(test.home());
}

#[test]
fn one_key_from_every_process_has_one_effect() {
    let test = TestHome::new();
    let home = test.home().root();
    let part = add_part(home, "Relay", 0);
    for round in 1..=ROUNDS {
        let key = format!("round {round}");
        let answers = race(home, |_| {
            batch_line("stock_add", change(&part, 5, "purchase"), &key)
        });
        assert_eq!(wins(&answers, ""), PROCESSES);
        let is_replayed = |answer: &&Value| answer["result"]["replayed"] == true;
        assert_eq!(answers.iter().filter(is_replayed).count(), PROCESSES - 1);
        let movement = &answers[0]["result"]["movement"];
        assert!(
            answers
                .iter()
                .all(|answer| &answer["result"]["movement"] == movement)
        );
        assert_eq!(on_hand(home, &part), 5 * round as i64);
    }
    assert_clean(test.home());
}

#[test]
fn one_part_number_is_created_once() {
    let test = TestHome::new();
    let home = test.home().root();
    for round in 1..=ROUNDS {
        let mpn = format!("MPN-{round}");
        let answers = race(home, |index| {
            let input = json!({
                "name": format!("Name {round}/{index}"), "category": "other",
                "manufacturer": "Example", "mpn": mpn, "allow_duplicate": true,
            });
            batch_line("part_create", input, &format!("{round}/{index}"))
        });
        assert_eq!(wins(&answers, "conflict"), 1);
        assert_eq!(part_count(home), round as i64);
    }
    assert_clean(test.home());
}

#[test]
fn short_lived_processes_lose_no_update() {
    const CALLS: usize = 10;
    let test = TestHome::new();
    let home = test.home().root();
    let part = add_part(home, "Relay", 0);
    thread::scope(|scope| {
        for thread in 0..PROCESSES {
            let part_id = format!("part_id={part}");
            scope.spawn(move || {
                for call in 0..CALLS {
                    let key = format!("{thread}/{call}");
                    let add = ["stock_add", &part_id, "quantity=1", "reason=purchase"];
                    run(home, &[&add[..], &["--idempotency-key", &key]].concat()).json();
                }
            });
        }
    });
    assert_eq!(on_hand(home, &part), (PROCESSES * CALLS) as i64);
    assert_clean(test.home());
}

#[test]
fn a_child_that_hangs_is_stopped_and_reported() {
    let test = TestHome::new();
    let mut command = buhin(test.home().root());
    // The server waits for input as long as its stdin is open.
    let mut child = command.arg("mcp").stdin(Stdio::piped()).spawn().unwrap();
    let limit = Duration::from_millis(200);
    let panic = catch_unwind(AssertUnwindSafe(|| wait(&mut child, limit))).unwrap_err();
    let message = panic.downcast_ref::<String>().unwrap();
    assert_eq!(
        message,
        "the process did not exit within 200ms and was stopped"
    );
    // It was killed: at the end of its input it would have ended with success.
    assert!(!child.try_wait().unwrap().unwrap().success());
}

#[test]
#[ignore = "the child of the next test, which never reads its input"]
fn sleeper() {
    thread::sleep(Duration::from_secs(10));
}

#[test]
fn a_child_that_does_not_read_blocks_no_send() {
    let mut command = Command::new(std::env::current_exe().unwrap());
    let command = command.args(["--exact", "sleeper", "--ignored"]);
    let mut conversation = Conversation::start(command);
    // More than any pipe holds. A send that waits for room fails when the sleeper ends.
    conversation.send_bytes(&vec![b' '; 8 * 1024 * 1024]);
    conversation.kill();
}

#[test]
fn a_killed_process_leaves_a_usable_store() {
    const LINES: usize = 40;
    let test = TestHome::new();
    let home = test.home().root();
    let mut stopped_midway = 0;
    for round in 0..ROUNDS {
        let part = add_part(home, &"x".repeat(round + 1), 0);
        let line = |index: usize| {
            batch_line(
                "stock_add",
                change(&part, 1, "purchase"),
                &format!("{round}/{index}"),
            )
        };
        let mut batch = Conversation::start(buhin(home).arg("batch"));
        for index in 0..LINES {
            batch.send(&line(index));
        }
        let acknowledged = 5 * (round + 1);
        for _ in 0..acknowledged {
            assert_eq!(batch.receive()["ok"], true);
        }
        batch.kill();

        let kept = on_hand(home, &part);
        assert!(
            (acknowledged as i64..=LINES as i64).contains(&kept),
            "{kept}"
        );
        stopped_midway += usize::from(kept < LINES as i64);
        assert_clean(test.home());

        // Whoever does not know what was done sends everything again.
        let mut batch = Conversation::start(buhin(home).arg("batch"));
        for index in 0..LINES {
            let answer = batch.ask(&line(index));
            let is_replayed = answer["result"]["replayed"] == true;
            assert_eq!(is_replayed, (index as i64) < kept, "{index}: {answer}");
        }
        assert!(batch.close().success());
        assert_eq!(on_hand(home, &part), LINES as i64);
    }
    assert!(stopped_midway > 0, "every batch had ended before the kill");
    assert_clean(test.home());
}

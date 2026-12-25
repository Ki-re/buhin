//! Many handles on one store, one per thread, all started at the same moment.
#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use std::fs;
use std::sync::Barrier;
use std::thread;

use buhin_core::op::CallMeta;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use buhin_core::{Buhin, ErrorCode, Result};
use serde_json::{Value, json};
use tempfile::TempDir;

use common::{add_part, add_project, call, keyed, new_request, number, on_hand};

const THREADS: usize = 16;
/// Every commit reaches the disk, so the number of rounds is what the suite spends its time on.
const ROUNDS: usize = 10;

/// Runs `work` on `threads` threads with a handle each, and returns their results in order.
fn race<T: Send>(
    home: &TestHome,
    threads: usize,
    work: impl Fn(&Buhin, usize) -> T + Sync,
) -> Vec<T> {
    // Opened first: a thread that fails before the barrier would leave the others waiting.
    let handles: Vec<Buhin> = (0..threads).map(|_| home.open()).collect();
    let barrier = Barrier::new(threads);
    thread::scope(|scope| {
        let workers: Vec<_> = handles
            .into_iter()
            .enumerate()
            .map(|(index, buhin)| {
                let (barrier, work) = (&barrier, &work);
                scope.spawn(move || {
                    barrier.wait();
                    work(&buhin, index)
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    })
}

/// A write that repeats a `busy` answer with the same key, as a caller is told to. On a slow disk a
/// writer among many can wait longer than the lock timeout for its turn. A reader uses `call`: it
/// never waits for writers.
fn write_as(buhin: &Buhin, op: &str, input: &Value, request: &CallMeta) -> Result<Value> {
    let mut result = buhin.call(op, input.clone(), request);
    for _ in 1..20 {
        if !matches!(&result, Err(error) if error.code() == ErrorCode::Busy) {
            break;
        }
        result = buhin.call(op, input.clone(), request);
    }
    result
}

/// `write_as` with a key of its own.
fn write(buhin: &Buhin, op: &str, input: &Value) -> Result<Value> {
    write_as(buhin, op, input, &new_request())
}

/// The number of successes. Every failure must have the code `loss`.
#[track_caller]
fn wins(results: &[Result<Value>], loss: &str) -> usize {
    for error in results.iter().filter_map(|result| result.as_ref().err()) {
        assert_eq!(error.code().as_str(), loss, "{error}");
    }
    results.iter().filter(|result| result.is_ok()).count()
}

#[test]
fn an_empty_home_is_created_once() {
    for _ in 0..ROUNDS {
        let home = TestHome::new();
        let barrier = Barrier::new(THREADS);
        thread::scope(|scope| {
            for index in 0..THREADS {
                let (home, barrier) = (&home, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    let input = json!({"name": format!("part {index}"), "category": "other", "initial_stock": 1});
                    write(&home.open(), "part_create", &input).unwrap();
                });
            }
        });
        assert_eq!(number(&home, "SELECT count(*) FROM parts"), 16);
        assert_store_consistent(home.home());
    }
}

#[test]
fn stock_is_never_spent_twice() {
    const STOCK: i64 = 100;
    const TAKEN: i64 = 7;
    let home = TestHome::new();
    let buhin = home.open();
    for round in 0..ROUNDS {
        let part = add_part(&buhin, &format!("part {round}"), STOCK);
        let results = race(&home, THREADS, |buhin, _| {
            let input = json!({"part_id": part, "quantity": TAKEN, "reason": "lost"});
            write(buhin, "stock_remove", &input)
        });
        // 16 × 7 = 112 are asked for; 14 × 7 = 98 fit.
        assert_eq!(wins(&results, "insufficient_stock"), 14);
        assert_eq!(on_hand(&buhin, &part), STOCK - 14 * TAKEN);
        let mut balances: Vec<i64> = results
            .iter()
            .flatten()
            .map(|output| output["on_hand"].as_i64().unwrap())
            .collect();
        balances.sort_unstable();
        let expected: Vec<i64> = (0..14).map(|n| 2 + n * TAKEN).collect();
        assert_eq!(balances, expected);
    }
    assert_store_consistent(home.home());
}

#[test]
fn one_key_has_one_effect() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 100);
    for round in 0..ROUNDS {
        let before = on_hand(&buhin, &part);
        let results = race(&home, THREADS, |buhin, _| {
            let input = json!({"part_id": part, "quantity": 1, "reason": "lost"});
            write_as(
                buhin,
                "stock_remove",
                &input,
                &keyed(&format!("key {round}")),
            )
        });
        let mut outputs: Vec<Value> = results.into_iter().map(Result::unwrap).collect();
        let replayed = outputs
            .iter_mut()
            .filter_map(|output| output.as_object_mut().unwrap().remove("replayed"))
            .count();
        assert_eq!(replayed, THREADS - 1);
        assert!(outputs.iter().all(|output| *output == outputs[0]));
        assert_eq!(on_hand(&buhin, &part), before - 1);
    }
    assert_store_consistent(home.home());
}

#[test]
fn one_key_with_different_inputs_has_one_effect() {
    let home = TestHome::new();
    let buhin = home.open();
    for round in 0..ROUNDS {
        let part = add_part(&buhin, &format!("part {round}"), 1000);
        let results = race(&home, THREADS, |buhin, index| {
            let input = json!({"part_id": part, "quantity": index + 1, "reason": "lost"});
            write_as(
                buhin,
                "stock_remove",
                &input,
                &keyed(&format!("key {round}")),
            )
        });
        assert_eq!(wins(&results, "idempotency_conflict"), 1);
        let winner = results.iter().position(Result::is_ok).unwrap();
        let taken = i64::try_from(winner).unwrap() + 1;
        assert_eq!(on_hand(&buhin, &part), 1000 - taken);
    }
    assert_store_consistent(home.home());
}

#[test]
fn one_of_many_equal_parts_is_created() {
    let home = TestHome::new();
    for round in 1..=ROUNDS {
        let results = race(&home, THREADS, |buhin, index| {
            let input = json!({
                "name": format!("part {round} of {index}"), "category": "ic",
                "manufacturer": "Acme", "mpn": format!("X{round}"), "allow_duplicate": true,
            });
            write(buhin, "part_create", &input)
        });
        assert_eq!(wins(&results, "conflict"), 1);
        let count = i64::try_from(round).unwrap();
        assert_eq!(number(&home, "SELECT count(*) FROM parts"), count);
    }
    assert_store_consistent(home.home());
}

#[test]
fn one_of_many_equal_slugs_is_created() {
    let home = TestHome::new();
    for round in 0..ROUNDS {
        let results = race(&home, THREADS, |buhin, _| {
            let input = json!({"name": format!("lamp {round}")});
            write(buhin, "project_create", &input)
        });
        assert_eq!(wins(&results, "conflict"), 1);
    }
    assert_store_consistent(home.home());
}

#[test]
fn many_counts_leave_the_last_one() {
    let home = TestHome::new();
    let buhin = home.open();
    for round in 0..ROUNDS {
        let part = add_part(&buhin, &format!("part {round}"), 100);
        let results = race(&home, THREADS, |buhin, index| {
            // Some counts are more and some are less than the stock.
            let input = json!({"part_id": part, "quantity": 93 + index});
            write(buhin, "stock_set", &input)
        });
        for (index, result) in results.into_iter().enumerate() {
            assert_eq!(result.unwrap()["on_hand"], 93 + index);
        }
        let stock = on_hand(&buhin, &part);
        assert!((93..109).contains(&stock), "{stock}");
        let ledger = format!("SELECT sum(delta) FROM stock_movements WHERE part_id = '{part}'");
        assert_eq!(number(&home, &ledger), stock);
    }
    assert_store_consistent(home.home());
}

#[test]
fn one_of_many_edits_of_a_revision_wins() {
    let home = TestHome::new();
    let buhin = home.open();
    add_project(&buhin, "lamp");
    for revision in 1..=ROUNDS {
        let results = race(&home, THREADS, |buhin, index| {
            let input = json!({
                "project": "lamp", "expected_revision": revision,
                "patch": {"name": format!("lamp {revision} of {index}")},
            });
            write(buhin, "project_update", &input)
        });
        assert_eq!(wins(&results, "revision_conflict"), 1);
        let winner = results.into_iter().find_map(Result::ok).unwrap();
        assert_eq!(winner["project"]["revision"], revision + 1);
        let stored = call(&buhin, "project_get", json!({"project": "lamp"})).unwrap();
        assert_eq!(stored["project"], winner["project"]);
    }
    assert_store_consistent(home.home());
}

#[test]
fn readers_see_consistent_snapshots_while_others_write() {
    const PAIRS: usize = 8;
    const POSTS: i64 = 25;
    let home = TestHome::new();
    let buhin = home.open();
    let parts: Vec<String> = (0..PAIRS)
        .map(|index| add_part(&buhin, &format!("part {index}"), 0))
        .collect();
    race(&home, 2 * PAIRS, |buhin, index| {
        let part = &parts[index % PAIRS];
        if index < PAIRS {
            for _ in 0..POSTS {
                let input = json!({"part_id": part, "quantity": 2, "reason": "adjust"});
                write(buhin, "stock_add", &input).unwrap();
            }
            return;
        }
        // The check compares the stock with the ledger, in one snapshot or it would see them differ.
        let mut last = 0;
        for _ in 0..POSTS {
            let report = call(buhin, "store_check", json!({})).unwrap();
            assert_eq!(report["ok"], true, "{report}");
            let now = on_hand(buhin, part);
            assert!(now >= last, "{now} after {last}");
            last = now;
        }
    });
    for part in &parts {
        assert_eq!(on_hand(&buhin, part), 2 * POSTS);
    }
    assert_store_consistent(home.home());
}

#[test]
fn one_of_many_edits_of_a_revision_succeeds() {
    let home = TestHome::new();
    let buhin = home.open();
    let part = add_part(&buhin, "a", 0);
    for round in 1..=ROUNDS {
        let results = race(&home, THREADS, |buhin, index| {
            let input = json!({
                "part_id": part, "expected_revision": round,
                "patch": {"name": format!("name {round} of {index}")},
            });
            write(buhin, "part_update", &input)
        });
        assert_eq!(wins(&results, "revision_conflict"), 1);
        let winner = results.iter().position(Result::is_ok).unwrap();
        let stored = call(&buhin, "part_get", json!({"part_id": part})).unwrap();
        assert_eq!(stored["part"]["name"], format!("name {round} of {winner}"));
        assert_eq!(stored["part"]["revision"], round + 1);
    }
    assert_store_consistent(home.home());
}

#[test]
fn one_listing_sent_by_many_is_one_offer() {
    let home = TestHome::new();
    let buhin = home.open();
    for round in 0..ROUNDS {
        let part = add_part(&buhin, &format!("part {round}"), 0);
        let results = race(&home, THREADS, |buhin, index| {
            let input = json!({
                "part_id": part, "supplier": "LCSC", "sku": format!("C{round}"),
                "currency": "USD", "prices": [{"min_qty": 1, "pack_price": index + 1}],
            });
            write(buhin, "offer_set", &input).unwrap()
        });
        let created = results.iter().filter(|output| output["created"] == true);
        assert_eq!(created.count(), 1);
        let mut part = call(&buhin, "part_get", json!({"part_id": part})).unwrap();
        let offers = part["part"]["offers"].take();
        assert_eq!(offers.as_array().unwrap().len(), 1);
        // One break, and all of it from one of the calls.
        assert!(results.iter().any(|output| output["offer"] == offers[0]));
    }
    assert_store_consistent(home.home());
}

#[test]
fn offers_of_many_suppliers_are_all_kept() {
    let home = TestHome::new();
    let part = add_part(&home.open(), "a", 0);
    let results = race(&home, THREADS, |buhin, index| {
        let input = json!({
            "part_id": part, "supplier": format!("supplier {index}"), "currency": "USD",
        });
        write(buhin, "offer_set", &input).unwrap()
    });
    assert!(results.iter().all(|output| output["created"] == true));
    assert_eq!(number(&home, "SELECT count(*) FROM offers"), 16);
    assert_eq!(number(&home, "SELECT count(*) FROM suppliers"), 16);
    assert_store_consistent(home.home());
}

#[test]
fn one_file_is_attached_once() {
    let home = TestHome::new();
    let buhin = home.open();
    let dir = TempDir::new().unwrap();
    let source = dir.path().join("a.step");
    for round in 1..=ROUNDS {
        fs::write(&source, format!("round {round}")).unwrap();
        let part = add_part(&buhin, &format!("part {round}"), 0);
        let results = race(&home, THREADS, |buhin, _| {
            let input = json!({"part_id": part, "path": source});
            write(buhin, "attachment_add", &input).unwrap()
        });
        let added = results.iter().filter(|output| output["added"] == true);
        assert_eq!(added.count(), 1);
        let first = &results[0]["attachment"];
        assert!(results.iter().all(|output| output["attachment"] == *first));
        let count = i64::try_from(round).unwrap();
        assert_eq!(number(&home, "SELECT count(*) FROM attachments"), count);
    }
    assert_store_consistent(home.home());
}

#[test]
fn files_are_attached_while_others_are_exported() {
    const PAIRS: usize = 8;
    let home = TestHome::new();
    let buhin = home.open();
    let dir = TempDir::new().unwrap();
    let part = add_part(&buhin, "a", 0);
    let source = dir.path().join("shared.step");
    let content = "solid ".repeat(5_000);
    fs::write(&source, &content).unwrap();
    let input = json!({"part_id": part, "path": source});
    let shared = call(&buhin, "attachment_add", input).unwrap()["attachment"]["id"].take();
    race(&home, 2 * PAIRS, |buhin, index| {
        for round in 0..ROUNDS {
            let path = dir.path().join(format!("{index} {round}.step"));
            if index < PAIRS {
                fs::write(&path, format!("{index} {round}")).unwrap();
                let input = json!({"part_id": part, "path": path});
                let output = write(buhin, "attachment_add", &input).unwrap();
                assert_eq!(output["added"], true);
            } else {
                let input = json!({"attachment_id": shared, "dest": path});
                call(buhin, "attachment_export", input).unwrap();
                assert!(fs::read_to_string(&path).unwrap() == content);
            }
        }
    });
    let count = i64::try_from(PAIRS * ROUNDS + 1).unwrap();
    assert_eq!(number(&home, "SELECT count(*) FROM attachments"), count);
    assert_store_consistent(home.home());
}

#[test]
fn one_of_many_exports_creates_the_file() {
    let home = TestHome::new();
    let buhin = home.open();
    let dir = TempDir::new().unwrap();
    let part = add_part(&buhin, "a", 0);
    let source = dir.path().join("a.step");
    fs::write(&source, "content").unwrap();
    let input = json!({"part_id": part, "path": source});
    let id = call(&buhin, "attachment_add", input).unwrap()["attachment"]["id"].take();
    for round in 0..ROUNDS {
        let dest = dir.path().join(format!("{round}.step"));
        let results = race(&home, 8, |buhin, _| {
            let input = json!({"attachment_id": id, "dest": dest});
            call(buhin, "attachment_export", input)
        });
        assert_eq!(wins(&results, "conflict"), 1);
        for error in results.iter().filter_map(|result| result.as_ref().err()) {
            assert_eq!(error.details()["reason"], "file_exists");
        }
        assert_eq!(fs::read_to_string(&dest).unwrap(), "content");
    }
    // No temporary file is left.
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), ROUNDS + 1);
    assert_store_consistent(home.home());
}

#[test]
fn projects_that_compete_for_stock_get_all_or_nothing() {
    const NEED: i64 = 10;
    const STOCK: i64 = 15;
    let home = TestHome::new();
    let buhin = home.open();
    for round in 0..ROUNDS {
        let parts = ["a", "b"].map(|name| add_part(&buhin, &format!("part {name}{round}"), STOCK));
        let projects = [format!("lamp-{round}"), format!("robot-{round}")];
        for project in &projects {
            add_project(&buhin, project);
            let lines = parts
                .each_ref()
                .map(|part| json!({"part_id": part, "quantity": NEED}));
            let input = json!({"project": project, "lines": lines});
            call(&buhin, "bom_set_lines", input).unwrap();
        }
        let results = race(&home, THREADS, |buhin, index| {
            let input = json!({"project": projects[index % 2]});
            write(buhin, "bom_allocate", &input)
        });
        // Every call of one project succeeds, and every call of the other finds too little.
        assert_eq!(wins(&results, "insufficient_stock"), THREADS / 2);
        let winner = results.iter().position(Result::is_ok).unwrap() % 2;
        for (index, project) in projects.iter().enumerate() {
            let output = call(&buhin, "project_get", json!({"project": project})).unwrap();
            let allocations = output["allocations"].as_array();
            let taken: Vec<_> = allocations
                .into_iter()
                .flatten()
                .map(|allocation| allocation["quantity"].as_i64().unwrap())
                .collect();
            let expected = if index == winner {
                vec![NEED; 2]
            } else {
                vec![]
            };
            assert_eq!(taken, expected, "{project}");
        }
        for part in &parts {
            assert_eq!(on_hand(&buhin, part), STOCK - NEED);
        }
    }
    assert_store_consistent(home.home());
}

#[test]
fn a_bom_allocated_by_many_is_allocated_once() {
    let home = TestHome::new();
    let buhin = home.open();
    for round in 0..ROUNDS {
        let part = add_part(&buhin, &format!("part {round}"), 100);
        let project = format!("lamp-{round}");
        add_project(&buhin, &project);
        let input = json!({"project": project, "lines": [{"part_id": part, "quantity": 5}]});
        call(&buhin, "bom_set_lines", input).unwrap();

        // 16 requests, then one request sent 16 times.
        let results = race(&home, THREADS, |buhin, _| {
            write(buhin, "bom_allocate", &json!({"project": project})).unwrap()
        });
        let took = |output: &&Value| output.get("movements").is_some();
        assert_eq!(results.iter().filter(took).count(), 1);
        assert_eq!(on_hand(&buhin, &part), 95);

        let mut results = race(&home, THREADS, |buhin, _| {
            let input = json!({"project": project, "builds": 2});
            write_as(buhin, "bom_allocate", &input, &keyed(&project)).unwrap()
        });
        let replayed = results
            .iter_mut()
            .filter_map(|output| output.as_object_mut().unwrap().remove("replayed"))
            .count();
        assert_eq!(replayed, THREADS - 1);
        assert_eq!(results[0]["movements"][0]["quantity"], -5);
        assert!(results.iter().all(|output| *output == results[0]));
        assert_eq!(on_hand(&buhin, &part), 90);
    }
    assert_store_consistent(home.home());
}

#[test]
fn one_of_many_parts_with_the_same_listing_is_created() {
    let home = TestHome::new();
    for round in 1..=ROUNDS {
        let results = race(&home, THREADS, |buhin, index| {
            let input = json!({
                "name": format!("part {round} of {index}"), "category": "other",
                "offers": [{"supplier": "LCSC", "sku": format!("C{round}"), "currency": "USD"}],
            });
            write(buhin, "part_create", &input)
        });
        assert_eq!(wins(&results, "possible_duplicate"), 1);
        let count = i64::try_from(round).unwrap();
        assert_eq!(number(&home, "SELECT count(*) FROM offers"), count);
    }
    assert_store_consistent(home.home());
}

#[test]
fn a_package_imported_by_many_is_imported_once() {
    const PARTS: usize = 3;
    let sender = TestHome::new();
    let from = sender.open();
    let dir = TempDir::new().unwrap();
    let source = dir.path().join("a.step");
    fs::write(&source, "content").unwrap();
    for index in 0..PARTS {
        let part = add_part(&from, &format!("part {index}"), 5);
        call(
            &from,
            "attachment_add",
            json!({"part_id": part, "path": source}),
        )
        .unwrap();
    }
    let dest = dir.path().join("a.buhin");
    let input = json!({"all": true, "dest": dest, "include_stock": true});
    call(&from, "package_export", input).unwrap();

    // Each round stores the file and the parts of a new store, so there are few.
    for _ in 0..3 {
        let home = TestHome::new();
        let results = race(&home, THREADS, |buhin, _| {
            let input = json!({"path": dest, "stock": "apply"});
            write(buhin, "package_import", &input).unwrap()
        });
        // The transactions run one after the other: the first creates all, the others skip all.
        for (list, calls) in [("created", 1), ("skipped", THREADS - 1)] {
            let lists = results.iter().filter_map(|output| output[list].as_array());
            let lengths: Vec<_> = lists.map(Vec::len).collect();
            assert_eq!(lengths, vec![PARTS; calls], "{list}");
        }
        assert!(
            results
                .iter()
                .all(|output| output.get("conflicts").is_none())
        );
        assert_eq!(number(&home, "SELECT count(*) FROM parts"), 3);
        assert_eq!(number(&home, "SELECT count(*) FROM attachments"), 3);
        assert_eq!(number(&home, "SELECT sum(on_hand) FROM parts"), 15);
        assert_store_consistent(home.home());
    }
    assert_store_consistent(sender.home());
}

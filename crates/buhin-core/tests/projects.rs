#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use buhin_core::Buhin;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::{Value, json};

use common::{add_part, add_project, call, fails, keyed, number, rejects, sql};

#[test]
fn a_project_has_what_was_given() {
    let home = TestHome::new();
    let buhin = home.open();
    let project = call(
        &buhin,
        "project_create",
        json!({"name": "Desk Lamp 2", "description": "d", "currency": "EUR"}),
    )
    .unwrap()["project"]
        .take();
    assert_eq!(
        project,
        json!({
            "id": project["id"], "slug": "desk-lamp-2", "name": "Desk Lamp 2", "description": "d",
            "currency": "EUR", "status": "active", "revision": 1,
            "created_at": project["created_at"], "updated_at": project["created_at"],
        })
    );

    // Without a slug the name would clash.
    let input = json!({"name": "Desk Lamp 2", "slug": "lamp"});
    let second = call(&buhin, "project_create", input).unwrap();
    assert_eq!(second["project"]["slug"], "lamp");
    assert_eq!(number(&home, "SELECT count(*) FROM projects"), 2);
    assert_store_consistent(home.home());
}

#[test]
fn malformed_input_is_rejected() {
    let home = TestHome::new();
    let buhin = home.open();
    for (field, input) in [
        ("name", json!({"name": " "})),
        ("name", json!({"name": "a".repeat(201)})),
        ("name", json!({"name": "a\nb"})),
        (
            "description",
            json!({"name": "a", "description": "a".repeat(10_001)}),
        ),
        ("currency", json!({"name": "a", "currency": "eur"})),
        ("slug", json!({"name": "a", "slug": ""})),
        ("slug", json!({"name": "a", "slug": "a".repeat(65)})),
        ("slug", json!({"name": "a", "slug": "a--b"})),
    ] {
        rejects(&buhin, "project_create", input, field);
    }
    // A project has no `notes`, so the hint must not name a field.
    let input = json!({"name": "a".repeat(201)});
    let error = fails(&buhin, "project_create", input, "invalid_input");
    assert_eq!(error.hint(), Some("Send a shorter text."));
    let input = json!({"name": "a", "slug": "Desk Lamp"});
    let error = fails(&buhin, "project_create", input, "invalid_input");
    assert_eq!(error.details()["field"], "slug");
    assert!(error.hint().unwrap().contains("`desk-lamp`"));
    assert_eq!(number(&home, "SELECT count(*) FROM projects"), 0);
    assert_store_consistent(home.home());
}

#[test]
fn a_slug_is_taken_once() {
    let home = TestHome::new();
    let buhin = home.open();
    let mut lamp = add_project(&buhin, "lamp");
    for status in ["active", "archived"] {
        sql(&home, &format!("UPDATE projects SET status = '{status}'"));
        lamp["status"] = json!(status);
        let error = fails(
            &buhin,
            "project_create",
            json!({"name": "Lamp!"}),
            "conflict",
        );
        assert_eq!(error.details()["reason"], "unique_key");
        assert_eq!(error.details()["existing"], lamp);
    }
    assert_store_consistent(home.home());
}

/// Changes a project and returns it.
#[track_caller]
fn update(buhin: &Buhin, project: &str, patch: Value) -> Value {
    let input = json!({"project": project, "patch": patch});
    call(buhin, "project_update", input).unwrap()["project"].take()
}

/// What `project_get` says about the project.
#[track_caller]
fn get(buhin: &Buhin, project: &str) -> Value {
    call(buhin, "project_get", json!({"project": project})).unwrap()
}

/// The slugs of a list, and its total.
#[track_caller]
fn list(buhin: &Buhin, input: Value) -> (Vec<String>, i64) {
    let page = call(buhin, "project_list", input).unwrap();
    let slugs = page["items"].as_array().unwrap().iter();
    let slugs = slugs.map(|item| item["slug"].as_str().unwrap().to_owned());
    (slugs.collect(), page["total"].as_i64().unwrap())
}

#[test]
fn projects_are_listed_by_status_and_text() {
    let home = TestHome::new();
    let buhin = home.open();
    for (name, slug) in [
        ("Robot arm", "robot"),
        ("Desk Lamp", "lamp"),
        ("Écran 100%", "screen"),
        ("Old  Lamp", "old"),
    ] {
        call(
            &buhin,
            "project_create",
            json!({"name": name, "slug": slug}),
        )
        .unwrap();
    }
    update(&buhin, "old", json!({"status": "archived"}));
    for (input, expected) in [
        (json!({}), vec!["lamp", "robot", "screen"]),
        (json!({"status": "active"}), vec!["lamp", "robot", "screen"]),
        (json!({"status": "archived"}), vec!["old"]),
        (
            json!({"status": "all"}),
            vec!["lamp", "old", "robot", "screen"],
        ),
        (json!({"query": ""}), vec!["lamp", "robot", "screen"]),
        (json!({"query": "desk"}), vec!["lamp"]),
        (json!({"query": " SCREEN "}), vec!["screen"]),
        (json!({"query": "éCRAN"}), vec!["screen"]),
        (
            json!({"query": "lamp", "status": "all"}),
            vec!["lamp", "old"],
        ),
        (json!({"query": "old lamp", "status": "all"}), vec!["old"]),
        (json!({"query": "%"}), vec!["screen"]),
        (json!({"query": "_"}), vec![]),
        (json!({"query": "old"}), vec![]),
    ] {
        let (slugs, total) = list(&buhin, input.clone());
        assert_eq!(slugs, expected, "{input}");
        assert_eq!(total, i64::try_from(expected.len()).unwrap(), "{input}");
    }
    // A row is the whole project.
    let page = call(&buhin, "project_list", json!({"query": "robot"})).unwrap();
    assert_eq!(page["items"][0], get(&buhin, "robot")["project"]);
    assert_store_consistent(home.home());
}

#[test]
fn the_list_comes_in_pages() {
    let home = TestHome::new();
    let buhin = home.open();
    let slugs: Vec<String> = (10..61).map(|n| format!("p{n}")).collect();
    for slug in &slugs {
        add_project(&buhin, slug);
    }
    let mut seen = Vec::new();
    for offset in [0, 20, 40, 60] {
        let (page, total) = list(&buhin, json!({"limit": 20, "offset": offset}));
        assert_eq!(total, 51);
        seen.extend(page);
    }
    assert_eq!(seen, slugs);
    assert_eq!(list(&buhin, json!({})).0, slugs[..50]);

    // Archived ones between them count and are skipped only where they are listed.
    let archived: Vec<String> = slugs.iter().map(|slug| format!("{slug}-old")).collect();
    for slug in &archived[..3] {
        add_project(&buhin, slug);
        update(&buhin, slug, json!({"status": "archived"}));
    }
    for (status, total, page) in [
        ("active", 51, ["p11", "p12", "p13"]),
        ("all", 54, ["p10-old", "p11", "p11-old"]),
    ] {
        for query in [Value::Null, json!(""), json!("  ")] {
            let input = json!({"status": status, "query": query, "limit": 3, "offset": 1});
            let (slugs, count) = list(&buhin, input);
            assert_eq!(slugs, page, "{status} {query}");
            assert_eq!(count, total, "{status} {query}");
        }
    }
    let input = json!({"status": "archived", "limit": 2, "offset": 2});
    assert_eq!(list(&buhin, input), (vec!["p12-old".to_owned()], 3));
    assert_eq!(list(&buhin, json!({"offset": 51})), (vec![], 51));
    assert_store_consistent(home.home());
}

#[test]
fn the_list_rejects_bad_filters() {
    let home = TestHome::new();
    let buhin = home.open();
    for (field, input) in [
        ("limit", json!({"limit": 0})),
        ("limit", json!({"limit": 501})),
        ("offset", json!({"offset": -1})),
        ("status", json!({"status": "done"})),
        ("query", json!({"query": "a".repeat(201)})),
    ] {
        rejects(&buhin, "project_list", input, field);
    }
    assert_store_consistent(home.home());
}

#[test]
fn a_project_is_read_with_the_stock_it_holds() {
    let home = TestHome::new();
    let buhin = home.open();
    let lamp = add_project(&buhin, "lamp");
    add_project(&buhin, "robot");
    assert_eq!(
        get(&buhin, "lamp"),
        json!({"project": lamp, "bom_lines": 0})
    );

    let input = json!({"name": "wire", "category": "other", "stock_unit": "m", "initial_stock": 9});
    let wire = call(&buhin, "part_create", input).unwrap()["part"]["id"].take();
    let wire = wire.as_str().unwrap().to_owned();
    let led = add_part(&buhin, "LED", 9);
    let fuse = add_part(&buhin, "fuse", 9);
    for (op, part, quantity, reason, project) in [
        ("stock_remove", &wire, 5, "use", "lamp"),
        ("stock_remove", &led, 4, "use", "lamp"),
        ("stock_remove", &fuse, 3, "use", "lamp"),
        ("stock_add", &wire, 2, "return", "lamp"),
        ("stock_add", &fuse, 3, "return", "lamp"),
        // Neither the use of another project nor a loss counts.
        ("stock_remove", &led, 1, "use", "robot"),
        ("stock_remove", &led, 1, "lost", "lamp"),
    ] {
        let input = json!({
            "part_id": part, "quantity": quantity, "reason": reason, "project": project,
        });
        call(&buhin, op, input).unwrap();
    }
    let lamp_id = lamp["id"].as_str().unwrap();
    let at = "2026-12-24T10:00:00.000Z";
    sql(
        &home,
        &format!(
            "INSERT INTO bom_lines (project_id, part_id, quantity, created_at, updated_at)
             VALUES ('{lamp_id}', '{wire}', 5, '{at}', '{at}'),
                    ('{lamp_id}', '{led}', 4, '{at}', '{at}')"
        ),
    );
    let output = get(&buhin, "lamp");
    assert_eq!(
        output,
        json!({
            "project": lamp, "bom_lines": 2,
            "allocations": [
                {"part_id": led, "name": "LED", "quantity": 4, "stock_unit": "pcs"},
                {"part_id": wire, "name": "wire", "quantity": 3, "stock_unit": "m"},
            ],
        })
    );
    assert_eq!(get(&buhin, lamp_id), output);

    // The parts say the same.
    for (part, quantity) in [(&led, Some(4)), (&wire, Some(3)), (&fuse, None)] {
        let part = call(&buhin, "part_get", json!({"part_id": part})).unwrap()["part"].take();
        let held = part["allocations"]
            .as_array()
            .and_then(|all| all.iter().find(|one| one["slug"] == "lamp"));
        assert_eq!(held.and_then(|one| one["quantity"].as_i64()), quantity);
    }

    let error = fails(
        &buhin,
        "project_get",
        json!({"project": "unknown"}),
        "not_found",
    );
    assert_eq!(error.details()["kind"], "project");
    assert_store_consistent(home.home());
}

#[test]
fn an_update_changes_only_its_fields() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({"name": "Lamp", "description": "d", "currency": "EUR"});
    let mut expected = call(&buhin, "project_create", input).unwrap()["project"].take();
    let id = expected["id"].as_str().unwrap().to_owned();
    // Older than any change, so that a missing `updated_at` shows.
    let long_ago = "2020-01-01T00:00:00.000Z";
    for (revision, (field, value)) in (2..).zip([
        ("name", json!("Desk lamp")),
        ("slug", json!("desk-lamp")),
        ("description", json!("for the desk")),
        ("currency", json!("USD")),
        ("description", Value::Null),
        ("currency", Value::Null),
        ("status", json!("archived")),
        ("status", json!("active")),
    ]) {
        sql(
            &home,
            &format!("UPDATE projects SET updated_at = '{long_ago}'"),
        );
        let project = update(&buhin, &id, json!({field: value}));
        if value.is_null() {
            expected.as_object_mut().unwrap().remove(field);
        } else {
            expected[field] = value;
        }
        assert_ne!(project["updated_at"], long_ago);
        expected["updated_at"] = project["updated_at"].clone();
        expected["revision"] = json!(revision);
        assert_eq!(project, expected);
        assert_eq!(get(&buhin, &id)["project"], expected);
    }
    fails(
        &buhin,
        "project_get",
        json!({"project": "lamp"}),
        "not_found",
    );
    assert_store_consistent(home.home());
}

#[test]
fn a_malformed_patch_is_rejected() {
    let home = TestHome::new();
    let buhin = home.open();
    let lamp = add_project(&buhin, "lamp");
    for (field, patch) in [
        ("patch.name", json!({"name": null})),
        ("patch.name", json!({"name": " "})),
        ("patch.name", json!({"name": "a".repeat(201)})),
        ("patch.slug", json!({"slug": null})),
        ("patch.slug", json!({"slug": ""})),
        ("patch.slug", json!({"slug": "a--b"})),
        (
            "patch.description",
            json!({"description": "a".repeat(10_001)}),
        ),
        ("patch.currency", json!({"currency": "eur"})),
        ("patch.status", json!({"status": null})),
        ("patch.status", json!({"status": "all"})),
        ("patch.revision", json!({"revision": 7})),
    ] {
        let input = json!({"project": "lamp", "patch": patch});
        rejects(&buhin, "project_update", input, field);
    }
    rejects(
        &buhin,
        "project_update",
        json!({"project": "lamp"}),
        "patch",
    );
    let input = json!({"project": "lamp", "patch": {"slug": "Desk Lamp"}});
    let error = fails(&buhin, "project_update", input, "invalid_input");
    assert!(error.hint().unwrap().contains("`desk-lamp`"));
    let input = json!({"project": "unknown", "patch": {"name": "a"}});
    let error = fails(&buhin, "project_update", input, "not_found");
    assert_eq!(error.details()["kind"], "project");
    assert_eq!(get(&buhin, "lamp")["project"], lamp);
    assert_store_consistent(home.home());
}

#[test]
fn an_update_cannot_take_the_slug_of_another_project() {
    let home = TestHome::new();
    let buhin = home.open();
    let lamp = add_project(&buhin, "lamp");
    add_project(&buhin, "robot");
    for status in ["active", "archived"] {
        sql(
            &home,
            &format!("UPDATE projects SET status = '{status}' WHERE slug = 'robot'"),
        );
        let robot = get(&buhin, "robot")["project"].take();
        let input = json!({"project": "lamp", "patch": {"slug": "robot", "name": "a"}});
        let error = fails(&buhin, "project_update", input, "conflict");
        assert_eq!(error.details()["reason"], "unique_key");
        assert_eq!(error.details()["existing"], robot);
    }
    assert_eq!(get(&buhin, "lamp")["project"], lamp);
    let kept = update(&buhin, "lamp", json!({"slug": "lamp", "name": "Lamp"}));
    assert_eq!(
        (&kept["slug"], &kept["name"]),
        (&json!("lamp"), &json!("Lamp"))
    );
    assert_store_consistent(home.home());
}

#[test]
fn an_archived_project_accepts_only_its_restoration() {
    let home = TestHome::new();
    let buhin = home.open();
    add_project(&buhin, "lamp");
    let archived = update(&buhin, "lamp", json!({"status": "archived"}));
    for patch in [
        json!({"name": "a"}),
        json!({"description": null}),
        json!({"status": "archived"}),
        json!({"status": "archived", "name": "a"}),
        json!({}),
    ] {
        let input = json!({"project": "lamp", "patch": patch});
        let error = fails(&buhin, "project_update", input, "conflict");
        assert_eq!(error.details()["reason"], "archived");
    }
    // A stale revision is reported only when the project accepts the change.
    let stale = |patch: Value| json!({"project": "lamp", "expected_revision": 1, "patch": patch});
    let input = stale(json!({"name": "a"}));
    let error = fails(&buhin, "project_update", input, "conflict");
    assert_eq!(error.details()["reason"], "archived");
    let input = stale(json!({"status": "active"}));
    fails(&buhin, "project_update", input, "revision_conflict");
    assert_eq!(get(&buhin, "lamp")["project"], archived);

    let restored = update(&buhin, "lamp", json!({"status": "active"}));
    assert_eq!(
        (&restored["status"], &restored["revision"]),
        (&json!("active"), &json!(3))
    );
    update(&buhin, "lamp", json!({"status": "archived"}));
    let patch = json!({"status": "active", "name": "Lamp 2", "slug": "lamp-2"});
    let edited = update(&buhin, "lamp", patch);
    assert_eq!(
        (&edited["status"], &edited["revision"]),
        (&json!("active"), &json!(5))
    );
    assert_eq!(
        (&edited["name"], &edited["slug"]),
        (&json!("Lamp 2"), &json!("lamp-2"))
    );
    assert_store_consistent(home.home());
}

#[test]
fn a_patch_without_a_change_is_no_edit() {
    let home = TestHome::new();
    let buhin = home.open();
    let input = json!({"name": "Lamp", "description": "d"});
    let project = call(&buhin, "project_create", input).unwrap()["project"].take();
    for patch in [
        json!({}),
        json!({
            "name": "Lamp", "slug": "lamp", "description": "d", "currency": null,
            "status": "active",
        }),
    ] {
        assert_eq!(update(&buhin, "lamp", patch), project);
    }
    assert_eq!(get(&buhin, "lamp")["project"], project);
    assert_store_consistent(home.home());
}

#[test]
fn a_stale_revision_changes_nothing() {
    let home = TestHome::new();
    let buhin = home.open();
    add_project(&buhin, "lamp");
    let input =
        |revision, patch| json!({"project": "lamp", "expected_revision": revision, "patch": patch});
    let renamed = json!({"name": "Lamp"});
    let output = call(&buhin, "project_update", input(1, renamed)).unwrap();
    let project = &output["project"];
    assert_eq!(project["revision"], 2);
    for patch in [json!({"name": "a"}), json!({"slug": "a"}), json!({})] {
        let error = fails(
            &buhin,
            "project_update",
            input(1, patch),
            "revision_conflict",
        );
        assert_eq!(error.details()["expected"], 1);
        assert_eq!(error.details()["actual"], 2);
    }
    // One that is not there yet is no better.
    let input = input(3, json!({"name": "a"}));
    let error = fails(&buhin, "project_update", input, "revision_conflict");
    assert_eq!(error.details()["expected"], 3);
    assert_eq!(error.details()["actual"], 2);
    assert_eq!(get(&buhin, "lamp")["project"], *project);
    assert_store_consistent(home.home());
}

#[test]
fn an_update_is_replayed() {
    let home = TestHome::new();
    let buhin = home.open();
    add_project(&buhin, "lamp");
    let input = |name| json!({"project": "lamp", "patch": {"name": name}});
    let mut first = buhin
        .call("project_update", input("a"), &keyed("k"))
        .unwrap();
    assert_eq!(first.get("replayed"), None);
    let later = update(&buhin, "lamp", json!({"name": "b"}));
    first["replayed"] = json!(true);
    let again = buhin.call("project_update", input("a"), &keyed("k"));
    assert_eq!(again.unwrap(), first);
    let error = buhin
        .call("project_update", input("c"), &keyed("k"))
        .unwrap_err();
    assert_eq!(error.code().as_str(), "idempotency_conflict");
    assert_eq!(get(&buhin, "lamp")["project"], later);
    assert_store_consistent(home.home());
}

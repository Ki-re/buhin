#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::json;

use common::{add_project, call, fails, number, rejects, sql};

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

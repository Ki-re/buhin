#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use buhin_core::catalog;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::json;

use common::{call, rejects};

#[test]
fn describes_the_whole_catalog() {
    let home = TestHome::new();
    let buhin = home.open();
    let output = call(&buhin, "catalog_describe", json!({})).unwrap();
    assert_eq!(output, json!(catalog::describe()));
    rejects(
        &buhin,
        "catalog_describe",
        json!({"category": "led"}),
        "category",
    );
    assert_store_consistent(home.home());
}

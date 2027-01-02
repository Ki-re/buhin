//! The schema of the store and the SQL that more than one operation needs (ARCHITECTURE section 2).

use dodai::database::Schema;
pub(crate) use dodai::database::corrupt;

pub(crate) mod attachments;
pub(crate) mod blobs;
pub(crate) mod check;
pub(crate) mod ledger;
pub(crate) mod offers;
pub(crate) mod parts;
pub(crate) mod projects;
pub(crate) mod search;

/// Each entry takes the schema from the version of its index to the next one.
const MIGRATIONS: [&str; 1] = [include_str!("../../migrations/0001_init.sql")];
/// The identity of a store.
pub(crate) const SCHEMA: Schema = Schema {
    product: "Buhin",
    foreign_reason: "not_a_buhin_store",
    // `BUHI`.
    application_id: 0x4255_4849,
    migrations: &MIGRATIONS,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::TestHome;

    #[test]
    fn the_migration_is_the_documented_schema() {
        let architecture = include_str!("../../../../docs/ARCHITECTURE.md");
        let (_, rest) = architecture.split_once("```sql\n").unwrap();
        let (schema, _) = rest.split_once("```").unwrap();
        assert_eq!(MIGRATIONS[0], schema);
    }

    fn columns_of_parts() -> Vec<String> {
        let home = TestHome::new();
        let store = home.open();
        let mut columns = Vec::new();
        store
            .database()
            .connection()
            .pragma(None, "table_info", "parts", |row| {
                columns.push(row.get::<_, String>("name")?);
                Ok(())
            })
            .unwrap();
        columns
    }

    #[test]
    fn the_long_columns_of_parts_come_last() {
        const LONG: [&str; 5] = ["tags", "dimensions", "description", "notes", "extra"];
        let columns = columns_of_parts();
        let (_, last) = columns.split_at(columns.len() - LONG.len());
        assert_eq!(last, LONG);
    }

    #[test]
    fn the_columns_of_the_match_by_value_come_before_the_name() {
        let first = ["seq", "id", "category", "package_key", "name"];
        assert_eq!(columns_of_parts()[..first.len()], first);
    }
}

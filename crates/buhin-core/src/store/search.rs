//! The full-text index of parts and the ranked text query over it.

use std::collections::HashSet;

use rusqlite::params_from_iter;

use super::parts::load_part;
use crate::error::Result;
use crate::id::PartId;
use crate::model::Part;
use crate::normalize::name_key;
use crate::op::Tx;

/// The index holds sequences of three characters, so shorter terms need `LIKE`.
const MIN_MATCH_CHARS: usize = 3;

/// The searchable text of a part, one field per line so that no term spans two fields.
pub(crate) fn body(part: &Part) -> String {
    let single = [&part.name, &part.description, &part.category, &part.notes];
    let optional = [&part.manufacturer, &part.mpn, &part.package, &part.location];
    let fields: Vec<&str> = single
        .into_iter()
        .chain(optional.into_iter().flatten())
        .chain(&part.tags)
        .chain(part.params.values().map(|param| &param.text))
        .chain(part.offers.iter().map(|offer| &offer.supplier))
        .chain(part.offers.iter().filter_map(|offer| offer.sku.as_ref()))
        .map(String::as_str)
        .collect();
    fields.join("\n")
}

/// Brings the index up to date. Call it after any change to what `body` contains.
pub(crate) fn reindex_part(tx: &Tx<'_>, part_id: PartId) -> Result<()> {
    let body = body(&load_part(tx, part_id)?);
    tx.conn()
        .prepare_cached(
            "DELETE FROM parts_fts WHERE rowid = (SELECT seq FROM parts WHERE id = ?1)",
        )?
        .execute([part_id])?;
    tx.conn()
        .prepare_cached(
            "INSERT INTO parts_fts (rowid, body) SELECT seq, ?2 FROM parts WHERE id = ?1",
        )?
        .execute((part_id, body))?;
    Ok(())
}

/// The parts that match any term of `query`, best first.
///
/// The caller limits the length of the query and the number of its terms.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the part_search operation will use it")
)]
pub(crate) fn rank_parts(tx: &Tx<'_>, query: &str) -> Result<Vec<PartId>> {
    let mut seen = HashSet::new();
    let (selects, patterns): (Vec<&str>, Vec<String>) = query
        // SQLite ends a text at NUL, so it cannot be part of a term.
        .split(|c: char| c.is_whitespace() || c == '\0')
        .filter(|term| !term.is_empty() && seen.insert(name_key(term)))
        .map(term_query)
        .unzip();
    if selects.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT parts.id FROM ({}) hits JOIN parts ON parts.seq = hits.seq
         GROUP BY parts.seq ORDER BY count(*) DESC, sum(hits.score), parts.seq",
        selects.join(" UNION ALL ")
    );
    let parts = tx
        .conn()
        .prepare(&sql)?
        .query_map(params_from_iter(patterns), |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(parts)
}

/// The subquery that finds one term, and its parameter.
fn term_query(term: &str) -> (&'static str, String) {
    if term.chars().count() >= MIN_MATCH_CHARS {
        let phrase = format!("\"{}\"", term.replace('"', "\"\""));
        (
            "SELECT rowid AS seq, rank AS score FROM parts_fts WHERE parts_fts MATCH ?",
            phrase,
        )
    } else {
        let escaped = term
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        (
            "SELECT rowid AS seq, 0.0 AS score FROM parts_fts WHERE body LIKE ? ESCAPE '\\'",
            format!("%{escaped}%"),
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testkit::{
        TestHome, add_offer, add_param, add_part, assert_store_consistent, with_tx,
    };

    /// Runs a query on parts with these names and gives the names it finds.
    fn search(names: &[&str], queries: &[(&str, &[&str])]) {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            for name in names {
                add_part(tx, name);
            }
            for (query, expected) in queries {
                let found: Vec<String> = rank_parts(tx, query)
                    .unwrap()
                    .into_iter()
                    .map(|id| load_part(tx, id).unwrap().name)
                    .collect();
                assert_eq!(found, *expected, "{query:?}");
            }
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn the_body_has_every_searchable_field() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let id = add_part(tx, "f-name");
            tx.conn()
                .execute(
                    "UPDATE parts SET description = 'f-description', manufacturer = 'f-maker',
                       mpn = 'f-mpn', package = 'f-package', location = 'f-location',
                       tags = '[\"f-tag1\", \"f-tag2\"]', notes = 'f-notes',
                       extra = '{\"hidden\": \"hidden\"}'",
                    [],
                )
                .unwrap();
            add_param(tx, id, "color", "f-param", None);
            add_offer(tx, id, "f-supplier", "f-sku");
            let body = body(&load_part(tx, id).unwrap());
            let mut lines: Vec<&str> = body.lines().collect();
            lines.sort_unstable();
            assert_eq!(
                lines,
                [
                    "f-description",
                    "f-location",
                    "f-maker",
                    "f-mpn",
                    "f-name",
                    "f-notes",
                    "f-package",
                    "f-param",
                    "f-sku",
                    "f-supplier",
                    "f-tag1",
                    "f-tag2",
                    "other",
                ]
            );
            reindex_part(tx, id).unwrap();
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn reindexing_replaces_the_text() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let id = add_part(tx, "relay");
            tx.conn()
                .execute("UPDATE parts SET name = 'buzzer'", [])
                .unwrap();
            assert_eq!(rank_parts(tx, "relay").unwrap(), [id]);
            reindex_part(tx, id).unwrap();
            assert_eq!(rank_parts(tx, "relay").unwrap(), []);
            assert_eq!(rank_parts(tx, "buzzer").unwrap(), [id]);
            let rows: i64 = tx
                .conn()
                .query_row("SELECT count(*) FROM parts_fts", [], |row| row.get(0))
                .unwrap();
            assert_eq!(json!(rows), json!(1));
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn any_term_matches_and_more_terms_rank_first() {
        search(
            &[
                "ceramic capacitor in a very long and detailed description",
                "resistor",
                "capacitor",
                "ceramic capacitor 5V",
            ],
            &[
                ("diode", &[]),
                ("RESIST diode", &["resistor"]),
                (
                    "5V ceramic capacitor",
                    &[
                        "ceramic capacitor 5V",
                        "ceramic capacitor in a very long and detailed description",
                        "capacitor",
                    ],
                ),
            ],
        );
    }

    #[test]
    fn equal_counts_are_ordered_by_rank_then_age() {
        search(
            &[
                "servo with a very long and detailed description",
                "servo",
                "M3 b",
                "M3 a",
            ],
            &[
                (
                    "servo",
                    &["servo", "servo with a very long and detailed description"],
                ),
                ("M3", &["M3 b", "M3 a"]),
            ],
        );
    }

    #[test]
    fn short_terms_match() {
        search(
            &["regulator 5V", "4.7 kΩ", "33V"],
            &[
                ("5v", &["regulator 5V"]),
                ("kΩ", &["4.7 kΩ"]),
                ("3", &["33V"]),
            ],
        );
    }

    #[test]
    fn operators_and_wildcards_are_plain_text() {
        search(
            &["100% AND_x", "a\\b \"quoted\"", "plain"],
            &[
                ("%", &["100% AND_x"]),
                ("_", &["100% AND_x"]),
                ("\\", &["a\\b \"quoted\""]),
                ("\"", &["a\\b \"quoted\""]),
                ("\"quoted\"", &["a\\b \"quoted\""]),
                ("AND_", &["100% AND_x"]),
                ("pla*", &[]),
                ("body:plain", &[]),
                ("NOT(", &[]),
                ("pla\0ain", &["plain"]),
            ],
        );
    }

    #[test]
    fn repeated_and_blank_terms_do_not_count() {
        search(
            &["relay socket", "relay"],
            &[
                // Counted twice, `relay` would tie with `relay socket` and rank first.
                ("relay RELAY socket", &["relay socket", "relay"]),
                ("", &[]),
                (" \t\n\0 ", &[]),
            ],
        );
    }
}

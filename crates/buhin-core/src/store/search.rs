//! The full-text index of parts and the ranked text query over it.

use std::collections::BTreeMap;

use rusqlite::types::Value;
use rusqlite::{Params, params_from_iter};

use super::parts::load_part;
use crate::error::Result;
use crate::id::PartId;
use crate::model::Part;
use crate::normalize::name_key;
use crate::op::Tx;
use crate::params::ParamMatch;
use crate::validate::query_terms;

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
    // SQLite ends a text at NUL, so `LIKE` would not see what follows.
    fields.join("\n").replace('\0', "\n")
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

/// The subqueries that find the terms of a text query, and their parameters.
///
/// The text gives `(seq, score)` once per term and matching row of a table named `parts_fts`; a
/// lower score is better. It has bare `?` placeholders. A query without terms is `None`: it
/// filters nothing. The caller has checked the query with `validate::search_query`.
pub fn hits_sql(query: &str) -> Option<(String, Vec<String>)> {
    let (selects, patterns): (Vec<&str>, Vec<String>) =
        query_terms(query).into_iter().map(term_query).unzip();
    (!selects.is_empty()).then(|| (selects.join(" UNION ALL "), patterns))
}

/// What a part must have besides the text; the default leaves out archived parts only.
///
/// The keys are computed with `normalize`.
#[derive(Debug, Default)]
pub(crate) struct PartFilter {
    pub(crate) category: Option<String>,
    /// The part has all of them, compared by `name_key`.
    pub(crate) tags: Vec<String>,
    pub(crate) in_stock: Option<bool>,
    /// By canonical key.
    pub(crate) params: Vec<(String, ParamMatch)>,
    pub(crate) mpn_key: Option<String>,
    /// One offer that is not retired has all three.
    pub(crate) supplier_key: Option<String>,
    pub(crate) sku_key: Option<String>,
    pub(crate) url_key: Option<String>,
    pub(crate) include_archived: bool,
}

/// All parts that match any term of `query` and the whole filter, best first; without a term by
/// name, then oldest first.
pub(crate) fn find_parts(tx: &Tx<'_>, query: &str, filter: &PartFilter) -> Result<Vec<PartId>> {
    let (sql, values) = parts_sql(tx, query, filter)?;
    let parts = tx
        .conn()
        .prepare(&sql)?
        .query_map(params_from_iter(values), |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(parts)
}

/// The statement of `find_parts` and its values.
fn parts_sql(tx: &Tx<'_>, query: &str, filter: &PartFilter) -> Result<(String, Vec<Value>)> {
    // The placeholders are bound in the order of the text: first the hits, then the conditions.
    let (from, order, mut values) = match hits_sql(query) {
        Some((hits, patterns)) => (
            format!(
                "(SELECT seq, count(*) AS terms, sum(score) AS score
                  FROM ({hits}) GROUP BY seq) h JOIN parts ON parts.seq = h.seq"
            ),
            "h.terms DESC, h.score, parts.seq",
            patterns.into_iter().map(Value::from).collect(),
        ),
        None => ("parts".to_owned(), "parts.name_key, parts.seq", Vec::new()),
    };
    let conditions = conditions(tx, filter, &mut values)?;
    let sql = format!("SELECT parts.id FROM {from} WHERE {conditions} ORDER BY {order}");
    Ok((sql, values))
}

/// The filter as SQL over `parts`; its values go to the end of `values`.
fn conditions(tx: &Tx<'_>, filter: &PartFilter, values: &mut Vec<Value>) -> Result<String> {
    let mut all = vec!["TRUE".to_owned()];
    if !filter.include_archived {
        all.push("parts.archived_at IS NULL".to_owned());
    }
    if let Some(in_stock) = filter.in_stock {
        let comparison = if in_stock { ">" } else { "=" };
        all.push(format!("parts.on_hand {comparison} 0"));
    }
    for (column, value) in [("category", &filter.category), ("mpn_key", &filter.mpn_key)] {
        if let Some(value) = value {
            all.push(format!("parts.{column} = ?"));
            values.push(value.clone().into());
        }
    }
    let tags = if filter.tags.is_empty() {
        BTreeMap::new()
    } else {
        let stored = "SELECT DISTINCT tag.value FROM parts, json_each(parts.tags) tag";
        spellings(tx, stored, [])?
    };
    for tag in &filter.tags {
        values.push(spelled(&tags, tag));
        all.push(
            "EXISTS (SELECT 1 FROM json_each(parts.tags) tag
                     WHERE tag.value IN (SELECT value FROM json_each(?)))"
                .to_owned(),
        );
    }
    for (key, wanted) in &filter.params {
        values.push(key.clone().into());
        // Not a correlated EXISTS, here and for the offers: the planner answers a range by walking
        // all parts in it, once for every part.
        let mut condition = "parts.id IN (SELECT part_id FROM part_params WHERE key = ?".to_owned();
        match wanted {
            ParamMatch::Text(text) => {
                let texts = "SELECT DISTINCT text FROM part_params WHERE key = ?";
                values.push(spelled(&spellings(tx, texts, [key])?, text));
                condition.push_str(" AND text IN (SELECT value FROM json_each(?))");
            }
            ParamMatch::Number { min, max } => {
                for (comparison, end) in [(">=", min), ("<=", max)] {
                    if let Some(end) = end {
                        condition.push_str(&format!(" AND num {comparison} ?"));
                        values.push((*end).into());
                    }
                }
            }
        }
        all.push(condition + ")");
    }
    let mut offer = String::new();
    for (column, key) in [
        ("s.name_key", &filter.supplier_key),
        ("o.sku_key", &filter.sku_key),
        ("o.url_key", &filter.url_key),
    ] {
        if let Some(key) = key {
            offer.push_str(&format!(" AND {column} = ?"));
            values.push(key.clone().into());
        }
    }
    if !offer.is_empty() {
        all.push(format!(
            "parts.id IN (SELECT o.part_id FROM offers o JOIN suppliers s ON s.id = o.supplier_id
                          WHERE o.retired_at IS NULL{offer})"
        ));
    }
    Ok(all.join(" AND "))
}

/// The texts that the query `stored` gives, by `name_key`.
///
/// They are compared here because SQLite folds the case of ASCII letters only.
fn spellings(
    tx: &Tx<'_>,
    stored: &str,
    params: impl Params,
) -> Result<BTreeMap<String, Vec<String>>> {
    let mut statement = tx.conn().prepare_cached(stored)?;
    let mut rows = statement.query(params)?;
    let mut by_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let text: String = row.get(0)?;
        by_key.entry(name_key(&text)).or_default().push(text);
    }
    Ok(by_key)
}

/// The stored texts that have the same `name_key` as `wanted`, as a JSON list.
fn spelled(stored: &BTreeMap<String, Vec<String>>, wanted: &str) -> Value {
    let same = stored.get(&name_key(wanted)).cloned().unwrap_or_default();
    serde_json::Value::from(same).to_string().into()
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

    fn find(tx: &Tx<'_>, query: &str) -> Vec<PartId> {
        find_parts(tx, query, &PartFilter::default()).unwrap()
    }

    /// Runs a query on parts with these names and gives the names it finds.
    fn search(names: &[&str], queries: &[(&str, &[&str])]) {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            for name in names {
                add_part(tx, name);
            }
            for (query, expected) in queries {
                let found: Vec<String> = find(tx, query)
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
            assert_eq!(find(tx, "relay"), [id]);
            reindex_part(tx, id).unwrap();
            assert_eq!(find(tx, "relay"), []);
            assert_eq!(find(tx, "buzzer"), [id]);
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
    fn a_query_without_terms_is_no_query() {
        for query in ["", " ", " \t\n\0 "] {
            assert_eq!(hits_sql(query), None, "{query:?}");
        }
        let (sql, patterns) = hits_sql("5V relay\0RELAY 5v").unwrap();
        assert_eq!(sql.matches("SELECT").count(), 2);
        assert_eq!(patterns, ["%5V%", "\"relay\""]);
        search(&["b", "a"], &[(" \0", &["a", "b"])]);
    }

    /// How SQLite answers a search with this filter alone.
    fn plan(tx: &Tx<'_>, filter: &PartFilter) -> Vec<String> {
        let (sql, values) = parts_sql(tx, "", filter).unwrap();
        tx.conn()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(params_from_iter(values), |row| row.get("detail"))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn a_listing_is_looked_up_in_the_indexes_of_the_offers() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            for (index, filter) in [
                (
                    "offers_url_key",
                    PartFilter {
                        url_key: Some("example.com/1".to_owned()),
                        ..PartFilter::default()
                    },
                ),
                (
                    "offers_sku",
                    PartFilter {
                        sku_key: Some("C1".to_owned()),
                        ..PartFilter::default()
                    },
                ),
            ] {
                let plan = plan(tx, &filter);
                println!("{index}: {plan:#?}");
                assert!(plan.iter().any(|step| step.contains(index)), "{plan:#?}");
                let scans = |step: &String| step.starts_with("SCAN parts");
                assert!(!plan.iter().any(scans), "{plan:#?}");
            }
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn repeated_terms_do_not_count() {
        search(
            &["relay socket", "relay"],
            &[
                // Counted twice, `relay` would tie with `relay socket` and rank first.
                ("relay RELAY socket", &["relay socket", "relay"]),
            ],
        );
    }
}

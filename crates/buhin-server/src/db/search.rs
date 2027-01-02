//! Registry part search over visible packages (SERVER section 4.4).

use std::collections::BTreeMap;
use std::time::Instant;

use buhin_core::error::{self, Error, Result, UnavailableReason};
use buhin_core::hits_sql;
use buhin_core::model::PartSummary;
use buhin_core::normalize::name_key;
use buhin_core::params::ParamMatch;
use buhin_core::registry::{
    FoundPart, NOTICE, PackageRef, SearchKeys, SearchRequest, SearchResults,
};
use rusqlite::types::Value;
use rusqlite::{Transaction, ffi, params_from_iter};

use crate::db::ServerDb;

const PROGRESS_STEPS: i32 = 1000;

/// Executes a validated `SearchRequest` against all visible packages with a deadline.
///
/// Only the newest visible package per `(account_id, part_id)` is considered (before filters).
/// Interrupts SQLite past `deadline` and maps `SQLITE_INTERRUPT` to `unavailable`/`timeout`.
pub fn search_parts(
    db: &mut ServerDb,
    req: &SearchRequest,
    keys: &SearchKeys,
    deadline: Instant,
) -> Result<SearchResults> {
    db.connection_mut()
        .progress_handler(PROGRESS_STEPS, Some(move || Instant::now() >= deadline))?;
    let outcome = run_search(db, req, keys);
    let _ = db
        .connection_mut()
        .progress_handler(0, None::<fn() -> bool>);
    outcome
}

fn run_search(db: &ServerDb, req: &SearchRequest, keys: &SearchKeys) -> Result<SearchResults> {
    let tx = db.begin_read()?;
    let query_text = req.query.as_deref().unwrap_or_default();

    let (from_clause, order_clause, mut values): (String, &'static str, Vec<Value>) =
        match hits_sql(query_text) {
            Some((hits, patterns)) => (
                format!(
                    "FROM parts p
                     JOIN packages k ON k.seq = p.package_seq
                     JOIN accounts a ON a.id = p.account_id
                     JOIN (SELECT seq, count(*) AS terms, sum(score) AS score
                             FROM ({hits}) GROUP BY seq) h ON h.seq = p.seq"
                ),
                "h.terms DESC, h.score, p.package_seq DESC, p.seq",
                patterns.into_iter().map(Value::from).collect(),
            ),
            None => (
                "FROM parts p
                 JOIN packages k ON k.seq = p.package_seq
                 JOIN accounts a ON a.id = p.account_id"
                    .to_owned(),
                "p.package_seq DESC, p.seq",
                Vec::new(),
            ),
        };

    // Newest version per (account_id, part_id) is decided before filters (SERVER section 4.4).
    let mut conditions = vec![
        "NOT EXISTS (SELECT 1 FROM parts n
                      WHERE n.account_id = p.account_id
                        AND n.part_id = p.part_id
                        AND n.package_seq > p.package_seq)"
            .to_owned(),
    ];

    if let Some(category) = &req.category {
        conditions.push("p.category = ?".to_owned());
        values.push(category.clone().into());
    }
    if let Some(mfr_key) = &keys.mfr_key {
        conditions.push("p.mfr_key = ?".to_owned());
        values.push(mfr_key.clone().into());
    }
    if let Some(mpn_key) = &keys.mpn_key {
        conditions.push("p.mpn_key = ?".to_owned());
        values.push(mpn_key.clone().into());
    }
    for tag_key in &keys.tag_keys {
        conditions
            .push("EXISTS (SELECT 1 FROM json_each(p.tag_keys) t WHERE t.value = ?)".to_owned());
        values.push(tag_key.clone().into());
    }
    for (param_key, wanted) in &keys.params {
        match wanted {
            ParamMatch::Text(text) => {
                let spellings = param_spellings(&tx, param_key)?;
                let matched = spellings.get(&name_key(text)).cloned().unwrap_or_default();
                let json_list = serde_json::Value::from(matched).to_string();
                conditions.push(
                    "EXISTS (SELECT 1 FROM part_params v
                              WHERE v.part_seq = p.seq AND v.key = ?
                                AND v.text IN (SELECT value FROM json_each(?)))"
                        .to_owned(),
                );
                values.push(param_key.clone().into());
                values.push(json_list.into());
            }
            ParamMatch::Number { min, max } => {
                let mut cond =
                    "EXISTS (SELECT 1 FROM part_params v WHERE v.part_seq = p.seq AND v.key = ?"
                        .to_owned();
                values.push(param_key.clone().into());
                if let Some(low) = min {
                    cond.push_str(" AND v.num >= ?");
                    values.push((*low).into());
                }
                if let Some(high) = max {
                    cond.push_str(" AND v.num <= ?");
                    values.push((*high).into());
                }
                cond.push(')');
                conditions.push(cond);
            }
        }
    }

    let where_clause = conditions.join(" AND ");
    let count_sql = format!("SELECT COUNT(*) {from_clause} WHERE {where_clause}");
    let total: i64 = tx
        .prepare(&count_sql)
        .map_err(map_search_sql_error)?
        .query_row(params_from_iter(values.iter()), |row| row.get(0))
        .map_err(map_search_sql_error)?;

    let mut page_values = values;
    page_values.push(i64::from(req.limit).into());
    page_values.push(i64::from(req.offset).into());
    let rows_sql = format!(
        "SELECT p.summary, k.digest, k.name, k.published_at, a.name
           {from_clause}
          WHERE {where_clause}
          ORDER BY {order_clause}
          LIMIT ? OFFSET ?"
    );

    let mut stmt = tx.prepare(&rows_sql).map_err(map_search_sql_error)?;
    let raw_rows = stmt
        .query_map(params_from_iter(page_values), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, buhin_core::time::Timestamp>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(map_search_sql_error)?;

    let mut items = Vec::new();
    for row in raw_rows {
        let (summary_json, digest, name, published_at, publisher) =
            row.map_err(map_search_sql_error)?;
        let part: PartSummary = serde_json::from_str(&summary_json)
            .map_err(|error| Error::internal(format!("cannot decode stored summary: {error}")))?;
        items.push(FoundPart {
            part,
            package: PackageRef {
                digest,
                name,
                publisher,
                published_at,
            },
        });
    }

    Ok(SearchResults {
        notice: NOTICE.to_owned(),
        items,
        total,
    })
}

/// Groups all stored texts for `param_key` by `name_key` for Unicode case/whitespace folding.
fn param_spellings(tx: &Transaction<'_>, param_key: &str) -> Result<BTreeMap<String, Vec<String>>> {
    let mut stmt = tx
        .prepare_cached("SELECT DISTINCT text FROM part_params WHERE key = ?1")
        .map_err(map_search_sql_error)?;
    let mut rows = stmt.query([param_key]).map_err(map_search_sql_error)?;
    let mut by_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    while let Some(row) = rows.next().map_err(map_search_sql_error)? {
        let text: String = row.get(0).map_err(map_search_sql_error)?;
        by_key.entry(name_key(&text)).or_default().push(text);
    }
    Ok(by_key)
}

fn map_search_sql_error(error: rusqlite::Error) -> Error {
    if let rusqlite::Error::SqliteFailure(sqlite_err, _) = &error
        && sqlite_err.code == ffi::ErrorCode::OperationInterrupted
    {
        return error::unavailable(UnavailableReason::Timeout, "the search took too long")
            .with_hint("Use fewer or longer search terms.");
    }
    error.into()
}

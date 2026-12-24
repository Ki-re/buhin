//! Finding projects.

use rusqlite::{OptionalExtension, Row};

use crate::error::{Error, Result};
use crate::model::{Project, ProjectStatus};
use crate::op::Tx;

/// The project with this id or slug.
pub(crate) fn resolve_project(tx: &Tx<'_>, id_or_slug: &str) -> Result<Project> {
    find_project(tx, id_or_slug)?.ok_or_else(|| Error::not_found("project", id_or_slug))
}

/// The project with this id, else the one with this slug, if there is one.
pub(crate) fn find_project(tx: &Tx<'_>, id_or_slug: &str) -> Result<Option<Project>> {
    let project = tx
        .conn()
        .prepare_cached(
            "SELECT * FROM projects WHERE id = ?1 OR slug = ?1 ORDER BY id = ?1 DESC LIMIT 1",
        )?
        .query_row([id_or_slug], from_row)
        .optional()?;
    Ok(project)
}

/// The projects with this status, or all of them, by slug.
pub(crate) fn list_projects(tx: &Tx<'_>, status: Option<ProjectStatus>) -> Result<Vec<Project>> {
    let projects = tx
        .conn()
        .prepare_cached("SELECT * FROM projects WHERE ?1 IS NULL OR status = ?1 ORDER BY slug")?
        .query_map([status], from_row)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(projects)
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get("id")?,
        slug: row.get("slug")?,
        name: row.get("name")?,
        description: row.get("description")?,
        currency: row.get("currency")?,
        status: row.get("status")?,
        revision: row.get("revision")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::testkit::{TestHome, add_project, assert_store_consistent, with_tx};

    #[test]
    fn resolves_an_id_and_a_slug() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let lamp = add_project(tx, "lamp");
            add_project(tx, "robot");
            for text in ["lamp", &lamp.to_string()] {
                let project = resolve_project(tx, text).unwrap();
                assert_eq!((project.id, project.slug.as_str()), (lamp, "lamp"));
            }
            let error = resolve_project(tx, "Lamp").unwrap_err();
            assert_eq!(error.code(), ErrorCode::NotFound);
            assert_eq!(error.details()["kind"], "project");
            assert_eq!(error.details()["id"], "Lamp");
        });
        assert_store_consistent(home.home());
    }

    #[test]
    fn an_id_wins_over_a_slug_that_looks_like_it() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            let lamp = add_project(tx, "lamp");
            add_project(tx, &lamp.to_string());
            assert_eq!(resolve_project(tx, &lamp.to_string()).unwrap().id, lamp);
        });
        assert_store_consistent(home.home());
    }
}

//! Projects.

use rusqlite::params;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ConflictReason, Error, Result};
use crate::id::PartId;
use crate::model::{Project, ProjectStatus};
use crate::money::Currency;
use crate::normalize;
use crate::op::{Idempotency, Op, OpKind, Paths, Tx};
use crate::patch::{Patch, non_null};
use crate::store::ledger;
use crate::store::projects::{find_project, list_projects, resolve_project};
use crate::text::text_enum;
use crate::validate;

/// Creates a project.
pub struct ProjectCreate;

/// The project to create.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectCreateInput {
    /// What the project is called.
    pub name: String,
    /// A short unique name for use in place of the id: lowercase letters, digits and single
    /// hyphens. Made from the name when absent.
    #[serde(default)]
    pub slug: Option<String>,
    /// What it is.
    #[serde(default)]
    pub description: String,
    /// The currency to cost its BOM in.
    #[serde(default)]
    pub currency: Option<Currency>,
}

/// The new project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectCreateOutput {
    /// The project.
    pub project: Project,
}

impl Op for ProjectCreate {
    const NAME: &'static str = "project_create";
    const DESCRIPTION: &'static str = "Create a project that parts are used for. Other \
        operations then accept its id or its slug. If the slug is taken, the error has the \
        existing project.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = ProjectCreateInput;
    type Output = ProjectCreateOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        validate::name("name", &input.name)?;
        validate::long_text("description", &input.description)?;
        let slug = match &input.slug {
            None => normalize::slug(&input.name),
            Some(slug) => {
                check_slug("slug", slug)?;
                slug.clone()
            }
        };
        if let Some(existing) = find_project(tx, &slug)? {
            return Err(slug_taken(existing));
        }

        let project = Project {
            id: tx.new_id(),
            slug,
            name: input.name.clone(),
            description: input.description.clone(),
            currency: input.currency.clone(),
            status: ProjectStatus::Active,
            revision: 1,
            created_at: tx.now(),
            updated_at: tx.now(),
        };
        tx.conn()
            .prepare_cached(
                "INSERT INTO projects (id, slug, name, description, currency, status, revision,
                   created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?
            .execute(params![
                project.id,
                project.slug,
                project.name,
                project.description,
                project.currency,
                project.status,
                project.revision,
                project.created_at,
                project.updated_at,
            ])?;
        Ok(ProjectCreateOutput { project })
    }
}

text_enum! {
    /// Which projects to list.
    #[derive(Default)]
    ProjectStatusFilter {
        /// Those that accept changes.
        #[default]
        Active = "active",
        /// Those that are archived.
        Archived = "archived",
        /// Both.
        All = "all",
    }
}

/// Lists projects.
pub struct ProjectList;

/// Which projects to list.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectListInput {
    /// `active`, `archived` or `all`.
    #[serde(default)]
    pub status: ProjectStatusFilter,
    /// Text that the name or the slug contains, in any letter case.
    #[serde(default)]
    pub query: Option<String>,
    /// The largest number of projects to return.
    #[serde(default = "super::default_limit")]
    #[schemars(range(min = 1, max = validate::MAX_LIMIT))]
    pub limit: u32,
    /// The number of projects to skip.
    #[serde(default)]
    pub offset: u32,
}

/// A page of the projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectListOutput {
    /// The projects, by slug.
    pub items: Vec<Project>,
    /// The number of projects that match, on all pages.
    pub total: i64,
}

impl Op for ProjectList {
    const NAME: &'static str = "project_list";
    const DESCRIPTION: &'static str = "List the projects by slug, optionally those whose name or \
        slug contains `query`. Archived projects are left out unless `status` asks for them. Look \
        here before you create a project.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = ProjectListInput;
    type Output = ProjectListOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let query = input.query.as_deref().unwrap_or_default();
        validate::line("query", query)?;
        validate::limit("limit", input.limit)?;
        let status = match input.status {
            ProjectStatusFilter::Active => Some(ProjectStatus::Active),
            ProjectStatusFilter::Archived => Some(ProjectStatus::Archived),
            ProjectStatusFilter::All => None,
        };
        // Filtered here because SQLite folds the case of ASCII letters only. That reads every
        // project per call; with many thousands of them, store a key of the name instead.
        let query = normalize::name_key(query);
        let mut projects = list_projects(tx, status)?;
        projects.retain(|project| {
            normalize::name_key(&project.name).contains(&query) || project.slug.contains(&query)
        });
        Ok(ProjectListOutput {
            total: i64::try_from(projects.len()).unwrap_or(i64::MAX),
            items: projects
                .into_iter()
                .skip(input.offset as usize)
                .take(input.limit as usize)
                .collect(),
        })
    }
}

/// Reads a project.
pub struct ProjectGet;

/// The project to read.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectGetInput {
    /// Id or slug of the project.
    pub project: String,
}

/// A project and the stock it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectGetOutput {
    /// The project.
    pub project: Project,
    /// The number of lines of its BOM.
    pub bom_lines: i64,
    /// The parts it has used and not returned, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allocations: Vec<ProjectAllocation>,
}

/// The stock of a part that the project has used and not returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectAllocation {
    /// The part.
    pub part_id: PartId,
    /// The name of the part.
    pub name: String,
    /// The number of stock units.
    pub quantity: i64,
    /// The unit the part is counted in.
    pub stock_unit: String,
}

impl Op for ProjectGet {
    const NAME: &'static str = "project_get";
    const DESCRIPTION: &'static str = "Read a project by id or slug: its fields, the number of \
        its BOM lines, and the parts it has taken from the stock and not returned. `stock_log` \
        with this project has the single movements.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = ProjectGetInput;
    type Output = ProjectGetOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let project = resolve_project(tx, &input.project)?;
        let bom_lines = tx
            .conn()
            .prepare_cached("SELECT count(*) FROM bom_lines WHERE project_id = ?1")?
            .query_row([project.id], |row| row.get(0))?;
        // The rule of `ledger::net_use`, for every part at once.
        let allocations = tx
            .conn()
            .prepare_cached(
                "SELECT p.id, p.name, -sum(m.delta) AS quantity, p.stock_unit
                 FROM stock_movements m JOIN parts p ON p.id = m.part_id
                 WHERE m.project_id = ?1 AND m.reason IN ('use', 'return')
                 GROUP BY p.id HAVING quantity > 0 ORDER BY p.name_key, p.seq",
            )?
            .query_map([project.id], |row| {
                Ok(ProjectAllocation {
                    part_id: row.get(0)?,
                    name: row.get(1)?,
                    quantity: row.get(2)?,
                    stock_unit: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ProjectGetOutput {
            project,
            bom_lines,
            allocations,
        })
    }
}

/// Changes, archives or restores a project.
pub struct ProjectUpdate;

/// The project to change and what to change.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectUpdateInput {
    /// Id or slug of the project.
    pub project: String,
    /// The `revision` the change is based on. The call fails if the project has another by now.
    #[serde(default)]
    pub expected_revision: Option<i64>,
    /// The fields to change. An absent field is kept.
    pub patch: ProjectPatch,
}

/// New values for a project.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectPatch {
    /// What the project is called.
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub name: Option<String>,
    /// Another short unique name: lowercase letters, digits and single hyphens. The old one stops
    /// working.
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub slug: Option<String>,
    /// What it is. `null` clears it.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    pub description: Patch<String>,
    /// The currency to cost its BOM in. `null` clears it.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    pub currency: Patch<Currency>,
    /// `archived` closes the project, `active` restores it.
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "ProjectStatus")]
    pub status: Option<ProjectStatus>,
}

/// The changed project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectUpdateOutput {
    /// The project.
    pub project: Project,
}

impl Op for ProjectUpdate {
    const NAME: &'static str = "project_update";
    const DESCRIPTION: &'static str = "Change a project: only the fields in `patch` change, and \
        `null` clears `description` or `currency`. Archive a finished project with `status: \
        \"archived\"`; it then refuses every change until `status: \"active\"` \
        restores it, alone or together with other changes. Send the `revision` you read as \
        `expected_revision` so that you do not overwrite the change of someone else.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = ProjectUpdateInput;
    type Output = ProjectUpdateOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let patch = input.patch.clone();
        if let Some(name) = &patch.name {
            validate::name("patch.name", name)?;
        }
        if let Some(slug) = &patch.slug {
            check_slug("patch.slug", slug)?;
        }
        if let Patch::Set(description) = &patch.description {
            validate::long_text("patch.description", description)?;
        }

        let stored = resolve_project(tx, &input.project)?;
        if let Some(expected) = input.expected_revision
            && expected != stored.revision
        {
            return Err(Error::revision_conflict(expected, stored.revision));
        }
        if stored.status == ProjectStatus::Archived && patch.status != Some(ProjectStatus::Active) {
            return Err(ledger::archived("project", &stored.name));
        }
        if let Some(slug) = &patch.slug
            && let Some(existing) = find_project(tx, slug)?
            && existing.id != stored.id
        {
            return Err(slug_taken(existing));
        }

        let mut project = stored.clone();
        project.name = patch.name.unwrap_or(project.name);
        project.slug = patch.slug.unwrap_or(project.slug);
        project.status = patch.status.unwrap_or(project.status);
        patch.currency.apply_to(&mut project.currency);
        let mut description = Some(project.description);
        patch.description.apply_to(&mut description);
        project.description = description.unwrap_or_default();
        if project == stored {
            return Ok(ProjectUpdateOutput { project });
        }

        project.revision += 1;
        project.updated_at = tx.now();
        tx.conn()
            .prepare_cached(
                "UPDATE projects SET slug = ?2, name = ?3, description = ?4, currency = ?5,
                   status = ?6, revision = ?7, updated_at = ?8
                 WHERE id = ?1",
            )?
            .execute(params![
                project.id,
                project.slug,
                project.name,
                project.description,
                project.currency,
                project.status,
                project.revision,
                project.updated_at,
            ])?;
        Ok(ProjectUpdateOutput { project })
    }
}

/// A slug has to be given as it is stored, so that nobody gets another one than they sent.
fn check_slug(field: &str, slug: &str) -> Result<()> {
    let valid = normalize::slug(slug);
    if slug == valid {
        return Ok(());
    }
    Err(Error::invalid_input(
        field,
        format!(
            "`{field}` must be at most 64 lowercase letters and digits with single hyphens between them"
        ),
    )
    .with_hint(format!("Send `{valid}`, or no slug.")))
}

fn slug_taken(existing: Project) -> Error {
    Error::conflict(
        ConflictReason::UniqueKey,
        format!("there is already a project `{}`", existing.slug),
    )
    .with_hint("Use the existing project, or send another slug.")
    .with_detail("existing", existing)
}

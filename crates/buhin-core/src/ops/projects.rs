//! Projects.

use rusqlite::params;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ConflictReason, Error, Result};
use crate::model::{Project, ProjectStatus};
use crate::money::Currency;
use crate::normalize;
use crate::op::{Idempotency, Op, OpKind, Paths, Tx};
use crate::store::projects::find_project;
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
                let valid = normalize::slug(slug);
                if *slug != valid {
                    return Err(Error::invalid_input(
                        "slug",
                        "`slug` must be at most 64 lowercase letters and digits with single hyphens between them",
                    )
                    .with_hint(format!("Send `{valid}`, or no slug.")));
                }
                valid
            }
        };
        if let Some(existing) = find_project(tx, &slug)? {
            return Err(Error::conflict(
                ConflictReason::UniqueKey,
                format!("there is already a project `{slug}`"),
            )
            .with_hint("Use the existing project, or send another slug.")
            .with_detail("existing", existing));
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

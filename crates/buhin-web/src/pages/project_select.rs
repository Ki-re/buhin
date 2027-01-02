//! The options of a select "Project" (DESIGN section 3.8, "Options from the store").

use buhin_core::model::ProjectStatus;
use buhin_core::ops::projects::{
    ProjectGet, ProjectGetInput, ProjectList, ProjectListInput, ProjectStatusFilter,
};
use buhin_core::{ErrorCode, validate};

use super::parts::first_choice;
use crate::format::project_text;
use crate::page::{Failure, PageRequest};
use crate::ui::controls::Choice;

/// The projects that a select offers.
pub(super) struct ProjectSelect {
    /// Slugs and texts.
    projects: Vec<(String, String)>,
    more: Option<String>,
    is_gone: bool,
}

impl ProjectSelect {
    /// Loads the projects with this status, and the submitted one when it is not one of the
    /// first. `chosen` is its slug.
    pub(super) fn load(
        request: &PageRequest,
        status: ProjectStatusFilter,
        chosen: Option<&str>,
    ) -> Result<Self, Failure> {
        let list = request.run::<ProjectList>(ProjectListInput {
            status,
            query: None,
            limit: validate::MAX_LIMIT,
            offset: 0,
        })?;
        let (items, total) = (list.output.items, list.output.total.unsigned_abs());
        let listed = items.len();
        let more = (total > listed as u64)
            .then(|| format!("Only the first {listed} of {total} projects are listed."));
        let mut projects: Vec<_> = items
            .iter()
            .map(|project| (project.slug.clone(), project_text(project)))
            .collect();

        let mut is_gone = false;
        if let Some(slug) = chosen
            && projects.iter().all(|(listed, _)| listed != slug)
        {
            let project = slug.to_owned();
            match request.run::<ProjectGet>(ProjectGetInput { project }) {
                Ok(found)
                    if found.output.project.slug == slug
                        && (status == ProjectStatusFilter::All
                            || found.output.project.status == ProjectStatus::Active) =>
                {
                    projects.push((slug.to_owned(), project_text(&found.output.project)));
                }
                Err(error) if error.code() != ErrorCode::NOT_FOUND => return Err(error.into()),
                _ => is_gone = true,
            }
        }
        Ok(Self {
            projects,
            more,
            is_gone,
        })
    }

    /// The choices, "None" first.
    pub(super) fn options(&self) -> Vec<Choice<'_>> {
        self.options_with("None")
    }

    /// The choices, with `first` as the empty option.
    pub(super) fn options_with(&self, first: &'static str) -> Vec<Choice<'_>> {
        options_with(&self.projects, first)
    }

    /// The end of the hint, when not all projects are listed.
    pub(super) fn more(&self) -> Option<&str> {
        self.more.as_deref()
    }

    /// Whether the submitted project cannot be chosen any more.
    pub(super) fn is_gone(&self) -> bool {
        self.is_gone
    }
}

/// The choices of a select that may stay empty, from the values and texts of its records.
pub(super) fn options(records: &[(String, String)]) -> Vec<Choice<'_>> {
    options_with(records, "None")
}

/// The choices of a select that may stay empty, with `first` as the empty option.
fn options_with<'a>(records: &'a [(String, String)], first: &'static str) -> Vec<Choice<'a>> {
    let records = records.iter().map(|(value, text)| Choice {
        value,
        text,
        recorded: true,
    });
    [first_choice(first)].into_iter().chain(records).collect()
}

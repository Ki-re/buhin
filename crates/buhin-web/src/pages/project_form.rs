//! The form that adds or changes a project (DESIGN section 4.6).

use axum::http::StatusCode;
use axum::response::Response;
use buhin_core::error;
use buhin_core::model::Project;
use buhin_core::money::Currency;
use buhin_core::ops::projects::{
    ProjectCreate, ProjectCreateInput, ProjectGet, ProjectGetInput, ProjectPatch, ProjectUpdate,
    ProjectUpdateInput,
};
use buhin_core::patch::Patch;
use buhin_core::{Error, ErrorCode, Result};

use super::projects::{
    LIST, Page, address, again, crumbs, currency, keep, of_active, plain_header, site_page,
};
use crate::format::parse_whole;
use crate::page::{Failure, Notice, PageRequest, Values, percent_encoded, redirect};
use crate::problem::{ControlPlace, FormPlace, Problem};
use crate::ui::button::{Variant, button, link_button};
use crate::ui::controls::Control;
use crate::ui::form::{Field, Form, Prefix, Submit, field, form};
use crate::ui::join;

const CONTROLS: &[ControlPlace<'_>] = &[
    ControlPlace::new(Prefix::Project, "name", "Name"),
    ControlPlace::new(Prefix::Project, "slug", "Slug"),
    ControlPlace::new(Prefix::Project, "currency", "Costing currency"),
    ControlPlace::new(Prefix::Project, "description", "Description"),
];

const REVISION: &str = "expected_revision";

pub(super) fn add_page(request: &PageRequest) -> Page {
    let key = request.new_key()?;
    Ok(form_page(
        request,
        StatusCode::OK,
        &ProjectForm {
            project: None,
            values: &Values::default(),
            stored: None,
            problem: None,
            key: &key,
        },
    ))
}

pub(super) fn create(request: &PageRequest, values: &Values) -> Page {
    let mut errors = Vec::new();
    let name = keep(needed(values, "name"), &mut errors);
    let currency = keep(currency(values), &mut errors);
    let (Some(name), Some(currency)) = (name, currency) else {
        return Err(Failure::Invalid(errors));
    };
    let text = |name| values.optional(name).map(str::to_owned);
    let input = ProjectCreateInput {
        name,
        slug: text("slug"),
        description: text("description").unwrap_or_default(),
        currency,
    };
    let created = request.run::<ProjectCreate>(input)?.output.project;
    Ok(redirect(address(&created), Notice::Saved)?)
}

pub(super) fn create_again(request: &PageRequest, values: &Values, failure: &Failure) -> Page {
    again_with(request, values, failure, None)
}

pub(super) fn edit_page(request: &PageRequest) -> Page {
    of_active(request, |found| {
        let key = request.new_key()?;
        Ok(form_page(
            request,
            StatusCode::OK,
            &ProjectForm {
                project: Some(&found.project),
                values: &form_values(&found.project),
                stored: None,
                problem: None,
                key: &key,
            },
        ))
    })
}

pub(super) fn update(request: &PageRequest, values: &Values) -> Page {
    let stored = existing(request, request.param("slug"))?;
    let stored = stored.as_ref().map(form_values);
    let patch = patch(stored.as_ref(), values)?;
    // Without a revision the operation would overwrite what somebody else saved meanwhile.
    let expected_revision = Some(revision(values)?);
    let result = request.run::<ProjectUpdate>(ProjectUpdateInput {
        project: request.param("slug").to_owned(),
        expected_revision,
        patch,
    });
    let slug = match result {
        Ok(reply) => reply.output.project.slug,
        // The first submit of this form changed what the patch is made from, so the second one
        // is another request, although the user sent the same form.
        Err(error) if error.code() == ErrorCode::IDEMPOTENCY_CONFLICT => {
            let slug = values.get("slug");
            let saved = existing(request, slug)?.map(|project| form_values(&project));
            let is_same = |saved: &Values| {
                let mut names = CONTROLS.iter().map(|control| control.name);
                names.all(|name| saved.get(name) == values.get(name))
            };
            if !saved.as_ref().is_some_and(is_same) {
                return Err(error.into());
            }
            slug.to_owned()
        }
        Err(error) => return Err(error.into()),
    };
    Ok(redirect(format!("{LIST}/{slug}"), Notice::Saved)?)
}

pub(super) fn update_again(request: &PageRequest, values: &Values, failure: &Failure) -> Page {
    let slug = request.param("slug");
    let project = existing(request, slug)?;
    let is_reused =
        matches!(failure, Failure::Op(one) if one.code() == ErrorCode::IDEMPOTENCY_CONFLICT);
    if project.is_none() && !is_reused {
        return Err(Error::not_found("project", slug).into());
    }
    again_with(request, values, failure, project.as_ref())
}

/// The project with this slug, if there is one.
fn existing(request: &PageRequest, slug: &str) -> Result<Option<Project>> {
    let project = slug.to_owned();
    match request.run::<ProjectGet>(ProjectGetInput { project }) {
        Ok(reply) => Ok(Some(reply.output.project)),
        Err(error) if error.code() == ErrorCode::NOT_FOUND => Ok(None),
        Err(error) => Err(error),
    }
}

/// The texts that the form shows for a stored project, with the line breaks of a submitted one.
fn form_values(project: &Project) -> Values {
    let currency = project.currency.as_ref().map_or("", Currency::as_str);
    let revision = project.revision.to_string();
    let values = [
        ("name", project.name.as_str()),
        ("slug", &project.slug),
        ("currency", currency),
        ("description", &project.description),
        (REVISION, &revision),
    ];
    let pairs = values.map(|(name, value)| (name.to_owned(), value.to_owned()));
    Vec::from(pairs).into()
}

/// The value of a field that cannot be empty.
fn needed(values: &Values, name: &str) -> Result<String> {
    let value = values.optional(name).map(str::to_owned);
    value.ok_or_else(|| Error::invalid_input(name, format!("enter a {name}.")))
}

fn revision(values: &Values) -> Result<i64> {
    parse_whole(REVISION, values.get(REVISION)).map_err(|_| {
        let message = "the form did not arrive completely. Submit it again.";
        Error::invalid_input(REVISION, message)
    })
}

/// What the form changes: everything when there is no stored project to compare with.
fn patch(stored: Option<&Values>, sent: &Values) -> Result<ProjectPatch, Failure> {
    let is_changed = |name: &str| stored.is_none_or(|stored| stored.get(name) != sent.get(name));
    let mut errors = Vec::new();
    let name = keep(needed(sent, "name"), &mut errors);
    let slug = keep(needed(sent, "slug"), &mut errors);
    let currency = keep(currency(sent), &mut errors).flatten();
    if !errors.is_empty() {
        return Err(Failure::Invalid(errors));
    }
    let description = sent.optional("description").map(str::to_owned);
    Ok(ProjectPatch {
        name: name.filter(|_| is_changed("name")),
        slug: slug.filter(|_| is_changed("slug")),
        description: patch_of(is_changed("description"), description),
        currency: patch_of(is_changed("currency"), currency),
        status: None,
    })
}

fn patch_of<T>(is_changed: bool, value: Option<T>) -> Patch<T> {
    match value {
        _ if !is_changed => Patch::Keep,
        Some(value) => Patch::Set(value),
        None => Patch::Clear,
    }
}

/// The form with the entered values after a failure.
fn again_with(
    request: &PageRequest,
    values: &Values,
    failure: &Failure,
    project: Option<&Project>,
) -> Page {
    let is_changed = matches!(failure, Failure::Op(one) if one.code() == error::REVISION_CONFLICT);
    // Without a revision nobody knows whether it was changed, so the form shows what is stored
    // before it can replace that.
    let is_unknown = revision(values).is_err();
    let stored = project
        .filter(|_| is_changed || is_unknown)
        .map(form_values);
    let differing: Vec<_> = CONTROLS
        .iter()
        .map(|control| control.name)
        .filter(|name| {
            let stored = stored.as_ref();
            stored.is_some_and(|stored| stored.get(name) != values.get(name))
        })
        .collect();
    let form = FormPlace {
        not_done: "the project was not saved",
        controls: CONTROLS,
        differing: &differing,
        ..FormPlace::default()
    };
    again(request, project, failure, form, |problem| {
        Ok(form_page(
            request,
            problem.status,
            &ProjectForm {
                project,
                values,
                stored: stored.as_ref(),
                problem: Some(problem),
                key: request.submitted_key(),
            },
        ))
    })
}

struct ProjectForm<'a> {
    /// The project that is changed. `None` for a new one, and when it is gone.
    project: Option<&'a Project>,
    values: &'a Values,
    /// The stored texts, when the entered ones may be based on others.
    stored: Option<&'a Values>,
    problem: Option<&'a Problem>,
    key: &'a str,
}

fn form_page(request: &PageRequest, status: StatusCode, content: &ProjectForm<'_>) -> Response {
    let ProjectForm {
        project,
        values,
        stored,
        problem,
        key,
    } = *content;
    let slug = request.param("slug");
    let is_new = slug.is_empty();
    let title = if is_new {
        "Add project"
    } else {
        "Edit project"
    };
    let action = match is_new {
        true => LIST.to_owned(),
        false => format!("{LIST}/{}", percent_encoded(slug)),
    };
    let text = |name| Control::Text {
        value: values.get(name),
        suggestions: &[],
    };
    let one = |place: &ControlPlace<'_>, required, hint: Option<&str>, control| {
        let name = place.name;
        let stored = stored.map(|stored| stored.get(name));
        field(&Field {
            prefix: place.prefix,
            name,
            label: place.label,
            required,
            hint: hint.map(|hint| join(&[&hint])),
            stored: stored.filter(|stored| *stored != values.get(name)),
            error: problem.and_then(|problem| problem.error(name)),
            control,
        })
    };
    let slug_hint = match is_new {
        true => "Used in links and commands. Left empty, it is made from the name.",
        false => "Used in links and commands.",
    };
    let fields: Vec<_> = CONTROLS
        .iter()
        .map(|place| match place.name {
            "name" => one(place, true, None, text("name")),
            "slug" => one(place, !is_new, Some(slug_hint), text("slug")),
            "description" => {
                let value = values.get("description");
                one(place, false, None, Control::Textarea { value })
            }
            name => one(place, false, None, text(name)),
        })
        .collect();
    // The revision that the entered values are based on, or the current one after the page
    // showed what is stored now.
    let revision = stored.unwrap_or(values).get(REVISION).to_owned();
    let hidden = [(REVISION, revision.as_str())];
    let form = form(&Form {
        prefix: Prefix::Project,
        action: &action,
        submit: Submit::Post {
            csrf: request.csrf(),
            idempotency_key: Some(key),
        },
        hidden: if is_new { &[] } else { &hidden },
        values: None,
        fields: &fields,
        actions: &[
            button("Save project", Variant::Primary),
            link_button(
                "Cancel",
                &project.map_or_else(|| LIST.to_owned(), address),
                Variant::Secondary,
            ),
        ],
    });
    let blocks = vec![
        Some(crumbs(project, &[], join(&[&title]))),
        problem.map(|problem| problem.alert.clone()),
        Some(plain_header(join(&[&title]))),
        Some(form),
    ];
    site_page(status, title, blocks)
}

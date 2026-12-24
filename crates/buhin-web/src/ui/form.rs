//! Form and field, DESIGN section 3.7.

use maud::{Html, html};

use super::button::{Variant, actions, button};
use super::controls::{Context, Control, control};
use super::recorded_text;

/// The start of the ids of a form and its controls. No page has the same one twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefix {
    /// Every filter form and search.
    Filter,
    /// The part form.
    Part,
    /// The offer form.
    Offer,
    /// The project form.
    Project,
    /// The BOM line form.
    Line,
    /// "Change stock".
    Stock,
    /// "Add file".
    File,
    /// "Take parts from stock".
    Take,
    /// The import.
    Import,
    /// The export.
    Export,
    /// The login.
    Login,
}

impl Prefix {
    fn as_str(self) -> &'static str {
        match self {
            Self::Filter => "filter",
            Self::Part => "part",
            Self::Offer => "offer",
            Self::Project => "project",
            Self::Line => "line",
            Self::Stock => "stock",
            Self::File => "file",
            Self::Take => "take",
            Self::Import => "import",
            Self::Export => "export",
            Self::Login => "login",
        }
    }

    /// The id of a control. An error summary links to it; a radio adds `-` and its value.
    pub fn control_id(self, name: &str) -> String {
        format!("{}-{name}", self.as_str())
    }
}

/// How a form is sent.
#[derive(Debug, Clone, Copy)]
pub enum Submit<'a> {
    /// It changes nothing, like the export.
    Get,
    /// It changes data.
    Post {
        /// The CSRF token.
        csrf: &'a str,
        /// The key that makes a repeated submit harmless. Only the login has none.
        idempotency_key: Option<&'a str>,
    },
    /// It sends a file.
    Upload {
        /// The CSRF token.
        csrf: &'a str,
    },
}

/// A form with visible controls.
#[derive(Debug, Clone)]
pub struct Form<'a> {
    /// The start of its ids.
    pub prefix: Prefix,
    /// Where it is sent.
    pub action: &'a str,
    /// How it is sent.
    pub submit: Submit<'a>,
    /// Further hidden values, such as `expected_revision`.
    pub hidden: &'a [(&'a str, &'a str)],
    /// The description list of the values that cannot be edited.
    pub values: Option<Html>,
    /// Fields, groups, checkboxes, radio groups and disclosures.
    pub fields: &'a [Html],
    /// The buttons, the main one first.
    pub actions: &'a [Html],
}

/// A form.
pub fn form(form: &Form<'_>) -> Html {
    let (method, csrf, idempotency_key, enctype) = match form.submit {
        Submit::Get => ("get", None, None, None),
        Submit::Post {
            csrf,
            idempotency_key,
        } => ("post", Some(csrf), idempotency_key, None),
        Submit::Upload { csrf } => ("post", Some(csrf), None, Some("multipart/form-data")),
    };
    html! {
        form class="form" id=(form.prefix.control_id("form")) method=(method)
            action=(form.action) enctype=[enctype] novalidate[csrf.is_some()] {
            @if let Some(csrf) = csrf { (hidden("csrf", csrf)) }
            @if let Some(key) = idempotency_key { (hidden("idempotency_key", key)) }
            @for (name, value) in form.hidden { (hidden(name, value)) }
            @if let Some(values) = &form.values { (values) }
            @for field in form.fields { (field) }
            (actions(form.actions))
        }
    }
}

pub(super) fn hidden(name: &str, value: &str) -> Html {
    html! { input type="hidden" name=(name) value=(value); }
}

/// A control with its label and texts.
#[derive(Debug, Clone)]
pub struct Field<'a> {
    /// The form it belongs to.
    pub prefix: Prefix,
    /// The name of the value.
    pub name: &'a str,
    /// The label, without "(required)".
    pub label: &'a str,
    /// Whether a value is needed.
    pub required: bool,
    /// How to fill it in.
    pub hint: Option<Html>,
    /// After a revision conflict, the stored value when it differs from the submitted one.
    pub stored: Option<&'a str>,
    /// What is wrong, without "Error: ".
    pub error: Option<Html>,
    /// The control.
    pub control: Control<'a>,
}

/// A field.
pub fn field(field: &Field<'_>) -> Html {
    let id = field.prefix.control_id(field.name);
    let described_by: Vec<String> = [
        (field.hint.is_some(), "hint"),
        (field.stored.is_some(), "stored"),
        (field.error.is_some(), "error"),
    ]
    .into_iter()
    .filter(|(exists, _)| *exists)
    .map(|(_, part)| format!("{id}-{part}"))
    .collect();
    let described_by = (!described_by.is_empty()).then(|| described_by.join(" "));
    let lines = matches!(
        field.control,
        Control::Textarea { .. } | Control::Lines { .. }
    );
    html! {
        div class="field" {
            label for=(id) { (field.label) @if field.required { " (required)" } }
            @if let Some(hint) = &field.hint {
                p class="field-hint" id={ (id) "-hint" } { (hint) }
            }
            @if let Some(stored) = field.stored {
                div class="field-hint" id={ (id) "-stored" } {
                    "Now stored: " (stored_value(stored, lines))
                }
            }
            (error_text(&id, field.error.as_ref()))
            (control(&field.control, &Context {
                id: &id,
                name: field.name,
                required: field.required,
                filter: field.prefix == Prefix::Filter,
                invalid: field.error.is_some(),
                described_by: described_by.as_deref(),
            }))
        }
    }
}

fn stored_value(stored: &str, lines: bool) -> Html {
    if stored.is_empty() {
        html! { "nothing" }
    } else if lines {
        recorded_text::block(stored)
    } else {
        recorded_text::line(stored)
    }
}

/// The error of the control or radio group with this id.
pub(super) fn error_text(id: &str, error: Option<&Html>) -> Html {
    html! {
        @if let Some(error) = error {
            p class="field-error" id={ (id) "-error" } { "Error: " (error) }
        }
    }
}

/// Fields that belong together under one name.
pub fn field_group(legend: &str, fields: &[Html]) -> Html {
    html! {
        fieldset class="field-group" {
            legend { (legend) }
            @for field in fields { (field) }
        }
    }
}

/// A write that needs no field, such as "Restore part".
#[derive(Debug, Clone, Copy)]
pub struct ButtonForm<'a> {
    /// Where it is sent.
    pub action: &'a str,
    /// The CSRF token.
    pub csrf: &'a str,
    /// The key that makes a repeated submit harmless.
    pub idempotency_key: &'a str,
    /// The text of the button.
    pub text: &'a str,
}

/// A form with one secondary button. Its place is a row of actions.
pub fn button_form(form: &ButtonForm<'_>) -> Html {
    one_button(
        form.action,
        form.csrf,
        form.idempotency_key,
        form.text,
        Variant::Secondary,
    )
}

pub(super) fn one_button(
    action: &str,
    csrf: &str,
    idempotency_key: &str,
    text: &str,
    variant: Variant,
) -> Html {
    html! {
        form method="post" action=(action) {
            (hidden("csrf", csrf))
            (hidden("idempotency_key", idempotency_key))
            (button(text, variant))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::button::link_button;
    use crate::ui::description_list::description_list;
    use crate::ui::join;
    use crate::ui::testing::{
        HOSTILE, assert_escaped, assert_same, attribute, elements, example, text,
    };

    const LOCATION: Field<'_> = Field {
        prefix: Prefix::Part,
        name: "location",
        label: "Location",
        required: false,
        hint: None,
        stored: None,
        error: None,
        control: Control::Text {
            value: "Drawer A3",
            suggestions: &[],
        },
    };

    fn simple<'a>(submit: Submit<'a>, hidden: &'a [(&'a str, &'a str)]) -> Html {
        form(&Form {
            prefix: Prefix::Login,
            action: "/x",
            submit,
            hidden,
            values: None,
            fields: &[],
            actions: &[],
        })
    }

    #[test]
    fn renders_the_form_example() {
        let name = field(&Field {
            name: "name",
            label: "Name",
            required: true,
            hint: Some(join(&[
                &"What you would search for, for example “10k 0805 1% resistor”.",
            ])),
            error: Some(join(&[&"enter a name."])),
            control: Control::Text {
                value: "",
                suggestions: &[],
            },
            ..LOCATION
        });
        let length = field(&Field {
            name: "dimensions-length_mm",
            label: "Length in mm",
            control: Control::Number {
                value: "2.0",
                whole: false,
            },
            ..LOCATION
        });
        let markup = form(&Form {
            prefix: Prefix::Part,
            action: "/parts",
            submit: Submit::Post {
                csrf: "example",
                idempotency_key: Some("example"),
            },
            hidden: &[],
            values: None,
            fields: &[name, field_group("Dimensions", &[length])],
            actions: &[
                button("Save part", Variant::Primary),
                link_button("Cancel", "/parts", Variant::Secondary),
            ],
        });
        assert_same(&markup, &example("3.7", 0));
    }

    #[test]
    fn renders_the_stored_value_example() {
        let markup = field(&Field {
            stored: Some("Drawer B1"),
            ..LOCATION
        });
        assert_same(&markup, &example("3.7", 2));
    }

    #[test]
    fn renders_the_one_button_example() {
        let restore = button_form(&ButtonForm {
            action: "/parts/0193f1c0-0000-7000-8000-000000000001/restore",
            csrf: "example",
            idempotency_key: "example",
            text: "Restore part",
        });
        assert_same(&actions(&[restore]), &example("3.7", 3));
    }

    #[test]
    fn every_way_of_sending_has_its_attributes_and_hidden_fields() {
        let revision = &[("expected_revision", "7")];
        assert_same(
            &simple(Submit::Get, &[]),
            r#"<form class="form" id="login-form" method="get" action="/x"></form>"#,
        );
        assert_same(
            &simple(
                Submit::Post {
                    csrf: "c",
                    idempotency_key: Some("k"),
                },
                revision,
            ),
            r#"<form class="form" id="login-form" method="post" action="/x" novalidate>
                <input type="hidden" name="csrf" value="c">
                <input type="hidden" name="idempotency_key" value="k">
                <input type="hidden" name="expected_revision" value="7">
            </form>"#,
        );
        assert_same(
            &simple(
                Submit::Post {
                    csrf: "c",
                    idempotency_key: None,
                },
                &[],
            ),
            r#"<form class="form" id="login-form" method="post" action="/x" novalidate>
                <input type="hidden" name="csrf" value="c">
            </form>"#,
        );
        assert_same(
            &simple(Submit::Upload { csrf: "c" }, &[]),
            r#"<form class="form" id="login-form" method="post" action="/x"
                enctype="multipart/form-data" novalidate>
                <input type="hidden" name="csrf" value="c">
            </form>"#,
        );
    }

    #[test]
    fn values_that_cannot_be_edited_come_before_the_fields() {
        let markup = form(&Form {
            prefix: Prefix::Line,
            action: "/x",
            submit: Submit::Get,
            hidden: &[("part", "1")],
            values: Some(description_list(&[])),
            fields: &[field(&LOCATION)],
            actions: &[],
        });
        assert_eq!(
            elements(&markup, "[type=hidden] + .description-list + .field"),
            1
        );
    }

    #[test]
    fn a_control_is_described_by_the_texts_that_exist() {
        for bits in 0..8 {
            let (hint, stored, error) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let markup = field(&Field {
                hint: hint.then(|| join(&[&"h"])),
                stored: stored.then_some("s"),
                error: error.then(|| join(&[&"e"])),
                ..LOCATION
            });
            let ids: Vec<_> = [
                (hint, "part-location-hint"),
                (stored, "part-location-stored"),
                (error, "part-location-error"),
            ]
            .into_iter()
            .filter_map(|(exists, id)| exists.then_some(id))
            .collect();
            let described_by = attribute(&markup, "input", "aria-describedby");
            assert_eq!(described_by.unwrap_or_default(), ids.join(" "));
            for id in ids {
                assert_eq!(elements(&markup, &format!("#{id}")), 1);
            }
            let invalid = attribute(&markup, "input", "aria-invalid");
            assert_eq!(invalid.as_deref(), error.then_some("true"));
        }
    }

    #[test]
    fn a_stored_value_keeps_its_lines_or_reads_nothing() {
        let empty = field(&Field {
            stored: Some(""),
            ..LOCATION
        });
        assert_eq!(text(&empty, "#part-location-stored"), "Now stored: nothing");
        for control in [
            Control::Textarea { value: "" },
            Control::Lines { value: "" },
        ] {
            let lines = field(&Field {
                stored: Some("a\nb"),
                control,
                ..LOCATION
            });
            assert_eq!(text(&lines, ".field-hint > .recorded-text"), "a\nb");
        }
    }

    #[test]
    fn a_filter_has_no_autocomplete() {
        let markup = field(&Field {
            prefix: Prefix::Filter,
            ..LOCATION
        });
        assert_eq!(attribute(&markup, "input", "autocomplete"), None);
    }

    #[test]
    fn every_prefix_has_the_id_of_its_form() {
        for (prefix, id) in [
            (Prefix::Filter, "filter-form"),
            (Prefix::Part, "part-form"),
            (Prefix::Offer, "offer-form"),
            (Prefix::Project, "project-form"),
            (Prefix::Line, "line-form"),
            (Prefix::Stock, "stock-form"),
            (Prefix::File, "file-form"),
            (Prefix::Take, "take-form"),
            (Prefix::Import, "import-form"),
            (Prefix::Export, "export-form"),
            (Prefix::Login, "login-form"),
        ] {
            assert_eq!(prefix.control_id("form"), id);
        }
    }

    #[test]
    fn escapes_every_text() {
        let markup = form(&Form {
            prefix: Prefix::Part,
            action: HOSTILE,
            submit: Submit::Post {
                csrf: HOSTILE,
                idempotency_key: Some(HOSTILE),
            },
            hidden: &[(HOSTILE, HOSTILE)],
            values: None,
            fields: &[field_group(HOSTILE, &[])],
            actions: &[],
        });
        assert_escaped(&markup, 6);
        assert_escaped(&simple(Submit::Upload { csrf: HOSTILE }, &[]), 1);
        let one = button_form(&ButtonForm {
            action: HOSTILE,
            csrf: HOSTILE,
            idempotency_key: HOSTILE,
            text: HOSTILE,
        });
        assert_escaped(&one, 4);
        // Label, hint, stored value and error; the name; and the name inside eight ids.
        let markup = field(&Field {
            name: HOSTILE,
            label: HOSTILE,
            hint: Some(join(&[&HOSTILE])),
            stored: Some(HOSTILE),
            error: Some(join(&[&HOSTILE])),
            ..LOCATION
        });
        assert_escaped(&markup, 13);
    }
}

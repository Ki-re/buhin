//! Controls, DESIGN section 3.8.

use maud::{Html, html};

use super::form::{Prefix, error_text};

/// An option of a select.
#[derive(Debug, Clone, Copy)]
pub struct Choice<'a> {
    /// What the form sends.
    pub value: &'a str,
    /// What the user reads.
    pub text: &'a str,
    /// Whether the text is recorded text, such as the name of a project.
    pub recorded: bool,
}

/// The control of a field.
#[derive(Debug, Clone, Copy)]
pub enum Control<'a> {
    /// One line of text. Suggestions are known values; any other is accepted too.
    Text {
        /// The current text.
        value: &'a str,
        /// The known values.
        suggestions: &'a [&'a str],
    },
    /// The search field.
    Search {
        /// The current text.
        value: &'a str,
    },
    /// A listing URL.
    Url {
        /// The current text.
        value: &'a str,
    },
    /// The login token. It is never shown again.
    Password,
    /// A quantity, amount or measure.
    Number {
        /// The current text.
        value: &'a str,
        /// Whether only whole numbers are accepted.
        whole: bool,
    },
    /// Text of several lines.
    Textarea {
        /// The current text.
        value: &'a str,
    },
    /// A list with one entry per line, or extra data.
    Lines {
        /// The current text.
        value: &'a str,
    },
    /// One choice out of a known list. A selected value that is no option selects nothing.
    Select {
        /// The choices, the empty one first.
        options: &'a [Choice<'a>],
        /// The value of the current choice.
        selected: &'a str,
    },
    /// One file.
    File {
        /// The file extension that is accepted, or any.
        accept: Option<&'a str>,
    },
}

/// What a field knows about its control.
pub(super) struct Context<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub required: bool,
    pub filter: bool,
    pub invalid: bool,
    pub described_by: Option<&'a str>,
}

pub(super) fn control(control: &Control<'_>, context: &Context<'_>) -> Html {
    let text = Input {
        class: "input",
        kind: "text",
        value: None,
        inputmode: None,
        autocomplete: (!context.filter).then_some("off"),
        suggestions: &[],
        accept: None,
    };
    let input = match *control {
        Control::Text { value, suggestions } => Input {
            value: Some(value),
            suggestions,
            ..text
        },
        Control::Search { value } => Input {
            kind: "search",
            value: Some(value),
            ..text
        },
        Control::Url { value } => Input {
            kind: "url",
            value: Some(value),
            ..text
        },
        Control::Password => Input {
            kind: "password",
            autocomplete: Some("current-password"),
            ..text
        },
        Control::Number { value, whole } => Input {
            class: "input input-number",
            value: Some(value),
            inputmode: whole.then_some("numeric"),
            ..text
        },
        Control::File { accept } => Input {
            kind: "file",
            autocomplete: None,
            accept,
            ..text
        },
        Control::Textarea { value } => return textarea(context, "input", value),
        Control::Lines { value } => return textarea(context, "input input-lines", value),
        Control::Select { options, selected } => return select(context, options, selected),
    };
    render_input(context, &input)
}

struct Input<'a> {
    class: &'a str,
    kind: &'a str,
    value: Option<&'a str>,
    inputmode: Option<&'a str>,
    autocomplete: Option<&'a str>,
    suggestions: &'a [&'a str],
    accept: Option<&'a str>,
}

fn render_input(context: &Context<'_>, input: &Input<'_>) -> Html {
    let list = (!input.suggestions.is_empty()).then(|| format!("{}-options", context.id));
    html! {
        input class=(input.class) id=(context.id) name=(context.name) type=(input.kind)
            value=[input.value] inputmode=[input.inputmode] accept=[input.accept]
            required[context.required] autocomplete=[input.autocomplete]
            aria-invalid=[context.invalid.then_some("true")] aria-describedby=[context.described_by]
            list=[&list];
        @if let Some(list) = &list {
            datalist id=(list) {
                @for suggestion in input.suggestions { option value=(suggestion) {} }
            }
        }
    }
}

fn textarea(context: &Context<'_>, class: &str, value: &str) -> Html {
    html! {
        textarea class=(class) id=(context.id) name=(context.name) rows="4"
            required[context.required] aria-invalid=[context.invalid.then_some("true")]
            aria-describedby=[context.described_by] {
            // A browser drops a line break directly after the tag.
            @if value.starts_with(['\n', '\r']) { "\n" }
            (value)
        }
    }
}

fn select(context: &Context<'_>, options: &[Choice<'_>], selected: &str) -> Html {
    html! {
        select class="input" id=(context.id) name=(context.name) required[context.required]
            aria-invalid=[context.invalid.then_some("true")]
            aria-describedby=[context.described_by] {
            @for option in options {
                option value=(option.value) dir=[option.recorded.then_some("auto")]
                    selected[!selected.is_empty() && option.value == selected] {
                    (option.text)
                }
            }
        }
    }
}

/// One independent yes or no.
#[derive(Debug, Clone)]
pub struct Checkbox<'a> {
    /// The form it belongs to.
    pub prefix: Prefix,
    /// The name of the value.
    pub name: &'a str,
    /// What a tick sends: `true`, or `apply` for the stock of an import.
    pub value: &'a str,
    /// What a tick means.
    pub label: &'a str,
    /// Whether it is ticked.
    pub checked: bool,
    /// What is wrong, without "Error: ".
    pub error: Option<Html>,
}

/// A checkbox with its label.
pub fn checkbox(checkbox: &Checkbox<'_>) -> Html {
    let id = checkbox.prefix.control_id(checkbox.name);
    let error_id = checkbox.error.is_some().then(|| format!("{id}-error"));
    html! {
        div class="choice" {
            (error_text(&id, checkbox.error.as_ref()))
            input id=(id) name=(checkbox.name) type="checkbox" value=(checkbox.value)
                checked[checkbox.checked] aria-invalid=[error_id.is_some().then_some("true")]
                aria-describedby=[&error_id];
            label for=(id) { (checkbox.label) }
        }
    }
}

/// One choice out of two to four, all visible.
#[derive(Debug, Clone)]
pub struct Radios<'a> {
    /// The form they belong to.
    pub prefix: Prefix,
    /// The name of the value.
    pub name: &'a str,
    /// What is chosen.
    pub legend: &'a str,
    /// The value and the label of each choice.
    pub options: &'a [(&'a str, &'a str)],
    /// The value of the current choice. If it is none of the options, the first one is chosen.
    pub selected: &'a str,
    /// What is wrong, without "Error: ".
    pub error: Option<Html>,
}

/// A radio group.
pub fn radios(radios: &Radios<'_>) -> Html {
    let id = radios.prefix.control_id(radios.name);
    let error_id = radios.error.is_some().then(|| format!("{id}-error"));
    let current = radios
        .options
        .iter()
        .position(|(value, _)| *value == radios.selected)
        .unwrap_or(0);
    html! {
        fieldset class="choices" aria-describedby=[&error_id] {
            legend { (radios.legend) }
            (error_text(&id, radios.error.as_ref()))
            @for (index, (value, label)) in radios.options.iter().enumerate() {
                @let id = format!("{id}-{value}");
                div class="choice" {
                    input id=(id) name=(radios.name) type="radio" value=(value)
                        checked[index == current];
                    label for=(id) { (label) }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::form::{Field, field};
    use crate::ui::join;
    use crate::ui::testing::{
        HOSTILE, assert_escaped, assert_same, attribute, elements, example, text,
    };

    const PLAIN: Field<'_> = Field {
        prefix: Prefix::Part,
        name: "x",
        label: "X",
        required: false,
        hint: None,
        stored: None,
        error: None,
        control: Control::Password,
    };

    /// The control alone, in a form that changes data.
    fn alone(control: Control<'_>) -> Html {
        super::control(
            &control,
            &Context {
                id: "part-x",
                name: "x",
                required: false,
                filter: false,
                invalid: false,
                described_by: None,
            },
        )
    }

    #[test]
    fn renders_the_supplier_example() {
        let markup = field(&Field {
            prefix: Prefix::Offer,
            name: "supplier",
            label: "Supplier",
            required: true,
            control: Control::Text {
                value: "",
                suggestions: &["Example Parts"],
            },
            ..PLAIN
        });
        assert_same(&markup, &example("3.8", 0));
    }

    #[test]
    fn renders_the_line_list_example() {
        let markup = field(&Field {
            name: "params",
            label: "Parameters",
            hint: Some(join(&[&"One per line, for example “resistance: 4k7”."])),
            control: Control::Lines {
                value: "resistance: 10 kΩ\ntolerance: 1 %",
            },
            ..PLAIN
        });
        assert_same(&markup, &example("3.8", 1));
    }

    #[test]
    fn renders_the_select_examples() {
        let choice = |value, text, recorded| Choice {
            value,
            text,
            recorded,
        };
        let category = field(&Field {
            name: "category",
            label: "Category",
            required: true,
            control: Control::Select {
                options: &[
                    choice("", "Choose a category", false),
                    choice("resistor", "resistor", false),
                ],
                selected: "resistor",
            },
            ..PLAIN
        });
        assert_same(&category, &example("3.8", 2));

        let retired = "0193f1c1-0000-7000-8000-000000000002";
        let offer = field(&Field {
            prefix: Prefix::Line,
            name: "offer_id",
            label: "Offer",
            hint: Some(join(&[
                &"The pinned offer is retired, so costs use the cheapest one. \
                  Saving keeps the pin unless you choose something else.",
            ])),
            control: Control::Select {
                options: &[
                    choice("", "Cheapest", false),
                    choice(
                        "0193f1c1-0000-7000-8000-000000000001",
                        "Example Parts, C17414",
                        true,
                    ),
                    choice(retired, "Example Shop, example.com/item/7 (retired)", true),
                ],
                selected: retired,
            },
            ..PLAIN
        });
        assert_same(&offer, &example("3.8", 3));
    }

    #[test]
    fn renders_the_choice_examples() {
        let conflict = radios(&Radios {
            prefix: Prefix::Import,
            name: "on_conflict",
            legend: "Parts that already exist",
            options: &[
                ("skip", "Keep my version"),
                (
                    "replace",
                    "Replace the description, parameters and notes with those in the file. \
                     This cannot be undone.",
                ),
            ],
            selected: "everything",
            error: Some(join(&[
                &"this value is not one of the options. Choose one of them.",
            ])),
        });
        let partial = checkbox(&Checkbox {
            prefix: Prefix::Take,
            name: "partial",
            value: "true",
            label: "Take what is available when stock is short",
            checked: false,
            error: Some(join(&[
                &"this value is not valid. Tick the box or leave it empty.",
            ])),
        });
        assert_same(&join(&[&conflict, &partial]), &example("3.8", 4));
    }

    #[test]
    fn renders_the_file_example() {
        let markup = field(&Field {
            prefix: Prefix::File,
            name: "file",
            label: "File",
            required: true,
            hint: Some(join(&[&"Any type, at most 256 MiB."])),
            control: Control::File { accept: None },
            ..PLAIN
        });
        assert_same(&markup, &example("3.8", 5));
    }

    #[test]
    fn renders_every_input() {
        let value = "7";
        for (control, attributes) in [
            (
                Control::Text {
                    value,
                    suggestions: &[],
                },
                r#"class="input" type="text" value="7" autocomplete="off""#,
            ),
            (
                Control::Search { value },
                r#"class="input" type="search" value="7" autocomplete="off""#,
            ),
            (
                Control::Url { value },
                r#"class="input" type="url" value="7" autocomplete="off""#,
            ),
            (
                Control::Password,
                r#"class="input" type="password" autocomplete="current-password""#,
            ),
            (
                Control::Number { value, whole: true },
                r#"class="input input-number" type="text" value="7" autocomplete="off" inputmode="numeric""#,
            ),
            (
                Control::Number {
                    value,
                    whole: false,
                },
                r#"class="input input-number" type="text" value="7" autocomplete="off""#,
            ),
            (
                Control::File {
                    accept: Some(".buhin"),
                },
                r#"class="input" type="file" accept=".buhin""#,
            ),
        ] {
            assert_same(
                &alone(control),
                &format!(r#"<input id="part-x" name="x" {attributes}>"#),
            );
        }
        assert_same(
            &alone(Control::Textarea { value }),
            r#"<textarea class="input" id="part-x" name="x" rows="4">7</textarea>"#,
        );
    }

    #[test]
    fn every_kind_of_control_carries_its_state() {
        for control in [
            Control::Password,
            Control::Textarea { value: "" },
            Control::Select {
                options: &[],
                selected: "",
            },
        ] {
            let markup = super::control(
                &control,
                &Context {
                    id: "part-x",
                    name: "x",
                    required: true,
                    filter: false,
                    invalid: true,
                    described_by: Some("part-x-error"),
                },
            );
            let state = r#"[required][aria-invalid="true"][aria-describedby="part-x-error"]"#;
            assert_eq!(elements(&markup, state), 1);
        }
    }

    #[test]
    fn a_leading_line_break_survives() {
        for value in ["\nx", "\n\nx", "x\n"] {
            let markup = alone(Control::Textarea { value });
            assert_eq!(text(&markup, "textarea"), value);
        }
    }

    #[test]
    fn a_value_that_is_no_option_selects_nothing() {
        let options = &[
            Choice {
                value: "",
                text: "None",
                recorded: false,
            },
            Choice {
                value: "lamp",
                text: "Desk lamp (lamp)",
                recorded: true,
            },
        ];
        for selected in ["", "gone"] {
            let markup = alone(Control::Select { options, selected });
            assert_eq!(elements(&markup, "[selected]"), 0);
        }
    }

    #[test]
    fn a_choice_without_an_error_has_its_state_only() {
        let stock = checkbox(&Checkbox {
            prefix: Prefix::Import,
            name: "stock",
            value: "apply",
            label: "Add the stock in the file",
            checked: true,
            error: None,
        });
        assert_same(
            &stock,
            r#"<div class="choice">
                <input id="import-stock" name="stock" type="checkbox" value="apply" checked>
                <label for="import-stock">Add the stock in the file</label>
            </div>"#,
        );
        let parts = radios(&Radios {
            prefix: Prefix::Export,
            name: "parts",
            legend: "Parts to export",
            options: &[("all", "All parts"), ("project", "The parts of a project")],
            selected: "project",
            error: None,
        });
        assert_eq!(
            attribute(&parts, "[checked]", "id").unwrap(),
            "export-parts-project"
        );
        assert_eq!(elements(&parts, "[aria-describedby], .field-error"), 0);
    }

    #[test]
    fn escapes_every_text() {
        let text = Control::Text {
            value: HOSTILE,
            suggestions: &[HOSTILE],
        };
        assert_escaped(&alone(text), 2);
        assert_escaped(&alone(Control::Search { value: HOSTILE }), 1);
        assert_escaped(&alone(Control::Url { value: HOSTILE }), 1);
        let number = Control::Number {
            value: HOSTILE,
            whole: false,
        };
        assert_escaped(&alone(number), 1);
        assert_escaped(&alone(Control::Textarea { value: HOSTILE }), 1);
        assert_escaped(&alone(Control::Lines { value: HOSTILE }), 1);
        let accept = Some(HOSTILE);
        assert_escaped(&alone(Control::File { accept }), 1);
        let options = &[Choice {
            value: HOSTILE,
            text: HOSTILE,
            recorded: true,
        }];
        let selected = HOSTILE;
        assert_escaped(&alone(Control::Select { options, selected }), 2);

        // Name, value, label, error; the id occurs in four attributes.
        let hostile = checkbox(&Checkbox {
            prefix: Prefix::Part,
            name: HOSTILE,
            value: HOSTILE,
            label: HOSTILE,
            checked: false,
            error: Some(join(&[&HOSTILE])),
        });
        assert_escaped(&hostile, 8);
        // Legend, error with its id twice, then name, value, label and, twice, both in the id.
        let hostile = radios(&Radios {
            prefix: Prefix::Part,
            name: HOSTILE,
            legend: HOSTILE,
            options: &[(HOSTILE, HOSTILE)],
            selected: "",
            error: Some(join(&[&HOSTILE])),
        });
        assert_escaped(&hostile, 11);
    }
}

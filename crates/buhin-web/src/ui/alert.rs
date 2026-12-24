//! Alert, DESIGN section 3.20.

use maud::{Html, html};

/// What an alert says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alert {
    /// The error summary.
    Error,
    /// A warning after a write.
    Warning,
    /// A success after a write.
    Success,
    /// A condition of the page, such as "This part is archived."
    Info,
}

/// The one alert of a page. An error starts with "Error: " and a warning with "Warning: ".
pub fn alert(kind: Alert, title: Html, items: &[Html]) -> Html {
    let (class, role, prefix) = match kind {
        Alert::Error => ("alert alert-danger", Some("alert"), "Error: "),
        Alert::Warning => ("alert alert-warning", Some("status"), "Warning: "),
        Alert::Success => ("alert alert-success", Some("status"), ""),
        Alert::Info => ("alert alert-info", None, ""),
    };
    html! {
        div class=(class) id="alert" role=[role] tabindex=[role.map(|_| "-1")]
            autofocus[role.is_some()] {
            p class="alert-title" { (prefix) (title) }
            @if !items.is_empty() {
                ul { @for item in items { li { (item) } } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};
    use crate::ui::{join, link};

    #[test]
    fn renders_the_example() {
        let summary = alert(
            Alert::Error,
            join(&[&"the part was not saved."]),
            &[link::link("#part-name", join(&[&"Name: enter a name."]))],
        );
        assert_same(&summary, &example("3.20", 0));
    }

    #[test]
    fn renders_every_variant() {
        let focused = r#"tabindex="-1" autofocus"#;
        for (kind, attributes, title) in [
            (
                Alert::Error,
                format!(r#"class="alert alert-danger" role="alert" {focused}"#),
                "Error: x",
            ),
            (
                Alert::Warning,
                format!(r#"class="alert alert-warning" role="status" {focused}"#),
                "Warning: x",
            ),
            (
                Alert::Success,
                format!(r#"class="alert alert-success" role="status" {focused}"#),
                "x",
            ),
            (Alert::Info, r#"class="alert alert-info""#.to_owned(), "x"),
        ] {
            assert_same(
                &alert(kind, join(&[&"x"]), &[]),
                &format!(
                    r#"<div id="alert" {attributes}><p class="alert-title">{title}</p></div>"#
                ),
            );
        }
    }

    #[test]
    fn escapes_every_text() {
        let markup = alert(Alert::Info, join(&[&HOSTILE]), &[join(&[&HOSTILE])]);
        assert_escaped(&markup, 2);
    }
}

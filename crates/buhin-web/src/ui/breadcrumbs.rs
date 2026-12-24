//! Breadcrumbs, DESIGN section 3.24.

use maud::{Html, html};

/// The path to a page: the pages above it with their addresses, then its own name.
pub fn breadcrumbs(parents: &[(&str, Html)], current: Html) -> Html {
    html! {
        nav class="breadcrumbs" aria-label="Breadcrumbs" {
            ol {
                @for (href, name) in parents { li { a href=(href) { (name) } } }
                li aria-current="page" { (current) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};
    use crate::ui::{join, recorded_text};

    #[test]
    fn renders_the_example() {
        let path = breadcrumbs(
            &[
                ("/parts", join(&[&"Parts"])),
                (
                    "/parts/0193f1c0-0000-7000-8000-000000000001",
                    recorded_text::line("10k 0805 1% resistor"),
                ),
            ],
            join(&[&"Edit part"]),
        );
        assert_same(&path, &example("3.24", 0));
        let hostile = breadcrumbs(&[(HOSTILE, join(&[&HOSTILE]))], join(&[&HOSTILE]));
        assert_escaped(&hostile, 3);
    }
}

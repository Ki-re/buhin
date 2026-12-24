//! Disclosure, DESIGN section 3.9.

use maud::{Html, html};

/// Rarely used fields of a form. It is open when one of them has a value or an error.
pub fn disclosure(summary: &str, open: bool, content: &[Html]) -> Html {
    html! {
        details class="disclosure" open[open] {
            summary { (summary) }
            @for block in content { (block) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::controls::Control;
    use crate::ui::form::{Field, Prefix, field};
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, elements, example};

    #[test]
    fn renders_the_example() {
        let from = field(&Field {
            prefix: Prefix::Filter,
            name: "min",
            label: "From",
            required: false,
            hint: None,
            stored: None,
            error: None,
            control: Control::Text {
                value: "",
                suggestions: &[],
            },
        });
        let closed = disclosure("More filters (none active)", false, &[from]);
        assert_same(&closed, &example("3.9", 0));
    }

    #[test]
    fn opens_and_escapes() {
        let open = disclosure(HOSTILE, true, &[]);
        assert_eq!(elements(&open, "details[open]"), 1);
        assert_escaped(&open, 1);
    }
}

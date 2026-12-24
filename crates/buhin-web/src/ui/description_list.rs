//! Description list, DESIGN section 3.16.

use maud::{Html, html};

/// The properties of one thing, as terms and values. Leave out a property without a value.
pub fn description_list(items: &[(Html, Html)]) -> Html {
    html! {
        dl class="description-list" {
            @for (term, value) in items { div { dt { (term) } dd { (value) } } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};
    use crate::ui::{code, join, recorded_text};

    #[test]
    fn renders_the_example() {
        let list = description_list(&[
            (join(&[&"Package"]), recorded_text::line("0805")),
            (code::code("resistance"), join(&[&"10 kΩ"])),
        ]);
        assert_same(&list, &example("3.16", 0));
        let hostile = description_list(&[(join(&[&HOSTILE]), join(&[&HOSTILE]))]);
        assert_escaped(&hostile, 2);
    }
}

//! Empty state, DESIGN section 3.21.

use maud::{Html, html};

/// Takes the place of a list without rows: what is missing, then what to do.
pub fn empty_state(sentences: &[Html]) -> Html {
    html! {
        div class="empty-state" { @for sentence in sentences { p { (sentence) } } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};
    use crate::ui::{join, link::link};

    #[test]
    fn renders_the_example() {
        let state = empty_state(&[
            join(&[&"No part matches “10k 0805”."]),
            join(&[
                &link("/parts", join(&[&"Clear the filters"])),
                &" or ",
                &link("/parts/new", join(&[&"add a part"])),
                &".",
            ]),
        ]);
        assert_same(&state, &example("3.21", 0));
        assert_escaped(&empty_state(&[join(&[&HOSTILE])]), 1);
    }
}

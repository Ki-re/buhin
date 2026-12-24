//! Sentence, DESIGN section 3.25.

use maud::{Html, html};

/// One or two sentences that the interface itself says.
pub fn sentence(content: Html) -> Html {
    html! { p class="sentence" { (content) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};
    use crate::ui::{join, recorded_text};

    #[test]
    fn renders_the_example() {
        let content = join(&[&"250 pcs in ", &recorded_text::line("Drawer A3")]);
        assert_same(&sentence(content), &example("3.25", 0));
        assert_escaped(&sentence(join(&[&HOSTILE])), 1);
    }
}

//! Recorded text, DESIGN section 3.18.

use maud::{Html, html};

/// A free text of one line that came from an operation.
pub fn line(text: &str) -> Html {
    html! { span dir="auto" { (text) } }
}

/// A description or notes, with their line breaks.
pub fn block(text: &str) -> Html {
    html! { div class="recorded-text" dir="auto" { (text) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};

    #[test]
    fn renders_the_examples() {
        let markup = html! {
            p { (line("Yageo")) }
            (block("First line of the notes.\nSecond line."))
        };
        assert_same(&markup, &example("3.18", 0));
    }

    #[test]
    fn escapes_the_text() {
        assert_escaped(&line(HOSTILE), 1);
        assert_escaped(&block(HOSTILE), 1);
    }
}

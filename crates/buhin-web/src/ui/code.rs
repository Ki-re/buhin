//! Code, DESIGN section 3.17.

use maud::{Html, html};

/// A part number, SKU, id, slug, parameter key, hash or command.
pub fn code(text: &str) -> Html {
    html! { code { (text) } }
}

/// Extra data as JSON, indented by two spaces.
pub fn code_block(json: &str) -> Html {
    html! {
        pre class="code-block" tabindex="0" role="region" aria-label="Extra data" {
            code { (json) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};

    #[test]
    fn renders_the_examples() {
        let markup = html! {
            p { (code("RC0805FR-0710KL")) }
            (code_block("{\n  \"reel\": \"7 inch\"\n}"))
        };
        assert_same(&markup, &example("3.17", 0));
    }

    #[test]
    fn escapes_the_text() {
        assert_escaped(&code(HOSTILE), 1);
        assert_escaped(&code_block(HOSTILE), 1);
    }
}

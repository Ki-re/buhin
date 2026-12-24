//! Visually hidden text, DESIGN section 3.19.

use maud::{Html, html};

/// Text that only a screen reader needs.
pub fn hidden_text(text: &str) -> Html {
    html! { span class="visually-hidden" { (text) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same};

    #[test]
    fn renders_the_markup() {
        assert_same(
            &hidden_text("Actions"),
            r#"<span class="visually-hidden">Actions</span>"#,
        );
        assert_escaped(&hidden_text(HOSTILE), 1);
    }
}

//! List region and loading, DESIGN section 3.12.

use maud::{Html, html};

/// The part of a list page that htmx may replace. One per page.
pub fn list(blocks: &[Html]) -> Html {
    html! { div class="stack" id="list" { @for block in blocks { (block) } } }
}

/// The loading text in the action row of a filter form.
pub(super) fn loading() -> Html {
    html! { span class="list-loading" id="list-loading" aria-hidden="true" { "Loading…" } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{assert_same, example};

    #[test]
    fn renders_the_example() {
        let content = html! { p { "Filter form, table and pagination" } };
        assert_same(&list(&[content]), &example("3.12", 0));
    }
}

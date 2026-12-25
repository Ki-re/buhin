//! Panel, DESIGN section 3.4.

use maud::{Html, html};

use super::button::actions;
use super::text_id;

/// A titled section of a page.
pub fn panel(title: &str, header_actions: &[Html], content: &[Html]) -> Html {
    let id = text_id(title, "-title");
    html! {
        section class="panel" aria-labelledby=(id) {
            div class="panel-header" {
                h2 id=(id) { (title) }
                (actions(header_actions))
            }
            @for block in content { (block) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::button::link_button_small;
    use crate::ui::join;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, attribute, elements, example};

    #[test]
    fn renders_the_example() {
        let add = link_button_small(
            join(&[&"Add offer"]),
            "/parts/0193f1c0-0000-7000-8000-000000000001/offers/new",
        );
        let content = html! { p { "Unit prices are calculated from the pack price." } };
        assert_same(&panel("Offers", &[add], &[content]), &example("3.4", 0));
    }

    #[test]
    fn has_an_id_from_its_title_and_no_empty_row() {
        let panel = panel("Import a .buhin file", &[], &[]);
        assert_eq!(
            attribute(&panel, "h2", "id").unwrap(),
            "import-a-buhin-file-title"
        );
        assert_eq!(elements(&panel, ".actions"), 0);
    }

    #[test]
    fn escapes_the_title() {
        assert_escaped(&panel(HOSTILE, &[], &[]), 1);
    }
}

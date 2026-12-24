//! Page header, DESIGN section 3.2.

use maud::{Html, html};

use super::button::actions;

/// The title of a page, its status and its actions.
#[derive(Debug, Clone)]
pub struct PageHeader<'a> {
    /// The text of the `<h1>`.
    pub title: Html,
    /// Badges that follow the title, such as "Archived".
    pub badges: &'a [Html],
    /// The status line of a list page, such as "128 parts".
    pub list_count: Option<&'a str>,
    /// At most three actions, the primary one first.
    pub actions: &'a [Html],
}

/// The page header. Exactly one per page.
pub fn page_header(header: &PageHeader<'_>) -> Html {
    html! {
        div class="page-header" {
            div class="page-title" {
                h1 { (header.title) }
                @for badge in header.badges { (badge) }
                @if let Some(count) = header.list_count {
                    p id="list-count" role="status" { (count) }
                }
            }
            (actions(header.actions))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::badge::{Badge, badge};
    use crate::ui::button::{Variant, link_button};
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};
    use crate::ui::{join, recorded_text};

    #[test]
    fn renders_the_example() {
        let header = page_header(&PageHeader {
            title: join(&[&"Parts"]),
            badges: &[],
            list_count: Some("128 parts"),
            actions: &[link_button("Add part", "/parts/new", Variant::Primary)],
        });
        assert_same(&header, &example("3.2", 0));
    }

    #[test]
    fn a_record_page_has_a_badge_and_no_empty_parts() {
        let header = page_header(&PageHeader {
            title: recorded_text::line("Desk lamp"),
            badges: &[badge(Badge::Archived)],
            list_count: None,
            actions: &[],
        });
        assert_same(
            &header,
            r#"<div class="page-header"><div class="page-title">
                <h1><span dir="auto">Desk lamp</span></h1>
                <span class="badge">Archived</span>
            </div></div>"#,
        );
    }

    #[test]
    fn escapes_the_status_line() {
        let header = page_header(&PageHeader {
            title: join(&[&HOSTILE]),
            badges: &[],
            list_count: Some(HOSTILE),
            actions: &[],
        });
        assert_escaped(&header, 2);
    }
}

//! Pagination, DESIGN section 3.13.

use maud::{Html, html};

/// The place of a page in a longer list.
#[derive(Debug, Clone, Copy)]
pub struct Pagination<'a> {
    /// The number of the first row on this page, from 1.
    pub first: u64,
    /// The number of the last row on this page.
    pub last: u64,
    /// The number of all rows.
    pub total: u64,
    /// The address of the page before, unless this is the first.
    pub previous: Option<&'a str>,
    /// The address of the page after, unless this is the last.
    pub next: Option<&'a str>,
}

/// The way through a list. Without a page before or after it renders nothing.
pub fn pagination(page: &Pagination<'_>) -> Html {
    html! {
        @if page.previous.is_some() || page.next.is_some() {
            nav class="pagination" aria-label="Pages" {
                p { (page.first) " to " (page.last) " of " (page.total) }
                ul {
                    @if let Some(href) = page.previous {
                        li { a class="button" href=(href) rel="prev" { "Previous page" } }
                    }
                    @if let Some(href) = page.next {
                        li { a class="button" href=(href) rel="next" { "Next page" } }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, elements, example};

    fn page<'a>(previous: Option<&'a str>, next: Option<&'a str>) -> Html {
        pagination(&Pagination {
            first: 51,
            last: 100,
            total: 128,
            previous,
            next,
        })
    }

    #[test]
    fn renders_the_example() {
        let middle = page(
            Some("/parts?query=10k&page=1"),
            Some("/parts?query=10k&page=3"),
        );
        assert_same(&middle, &example("3.13", 0));
    }

    #[test]
    fn the_ends_of_the_list_have_one_link() {
        let first = page(None, Some("/parts?page=2"));
        assert_eq!(elements(&first, "[rel=prev]"), 0);
        assert_eq!(elements(&first, "[rel=next]"), 1);
        let last = page(Some("/parts?page=1"), None);
        assert_eq!(elements(&last, "[rel=prev]"), 1);
        assert_eq!(elements(&last, "[rel=next]"), 0);
        assert_eq!(page(None, None).into_string(), "");
    }

    #[test]
    fn escapes_the_addresses() {
        assert_escaped(&page(Some(HOSTILE), Some(HOSTILE)), 2);
    }
}

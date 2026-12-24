//! Stats, DESIGN section 3.15.

use maud::{Html, html};

/// A count on the dashboard.
#[derive(Debug, Clone, Copy)]
pub struct Stat<'a> {
    /// What is counted.
    pub term: &'a str,
    /// The number.
    pub count: u64,
    /// The list it counts.
    pub href: &'a str,
}

/// The counts of the dashboard.
pub fn stats(items: &[Stat<'_>]) -> Html {
    html! {
        dl class="stats" {
            @for stat in items {
                div class="stat" {
                    dt { (stat.term) }
                    dd { a href=(stat.href) { (stat.count) } }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};

    #[test]
    fn renders_the_example() {
        let markup = stats(&[
            Stat {
                term: "Parts",
                count: 128,
                href: "/parts",
            },
            Stat {
                term: "Out of stock",
                count: 9,
                href: "/parts?in_stock=false",
            },
        ]);
        assert_same(&markup, &example("3.15", 0));
    }

    #[test]
    fn escapes_every_text() {
        let markup = stats(&[Stat {
            term: HOSTILE,
            count: 1,
            href: HOSTILE,
        }]);
        assert_escaped(&markup, 2);
    }
}

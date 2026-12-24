//! Badge, DESIGN section 3.14.

use maud::{Html, html};

/// The state or kind of a thing. This list is complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Badge<'a> {
    /// The stock is 0.
    OutOfStock,
    /// A BOM line has a shortage.
    Short,
    /// A BOM line is unpriced.
    NoPrice,
    /// A part or project is archived.
    Archived,
    /// An offer is retired.
    Retired,
    /// The id of a category.
    Category(&'a str),
}

/// A short fixed word.
pub fn badge(badge: Badge<'_>) -> Html {
    let (class, text) = match badge {
        Badge::OutOfStock => ("badge badge-danger", "Out of stock"),
        Badge::Short => ("badge badge-warning", "Short"),
        Badge::NoPrice => ("badge badge-warning", "No price"),
        Badge::Archived => ("badge", "Archived"),
        Badge::Retired => ("badge", "Retired"),
        Badge::Category(id) => ("badge", id),
    };
    html! { span class=(class) { (text) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};

    #[test]
    fn renders_the_example() {
        let markup = html! {
            p { (badge(Badge::OutOfStock)) " " (badge(Badge::Category("resistor"))) }
        };
        assert_same(&markup, &example("3.14", 0));
    }

    #[test]
    fn renders_every_badge() {
        for (kind, class, text) in [
            (Badge::OutOfStock, "badge badge-danger", "Out of stock"),
            (Badge::Short, "badge badge-warning", "Short"),
            (Badge::NoPrice, "badge badge-warning", "No price"),
            (Badge::Archived, "badge", "Archived"),
            (Badge::Retired, "badge", "Retired"),
            (Badge::Category("capacitor"), "badge", "capacitor"),
        ] {
            assert_same(
                &badge(kind),
                &format!(r#"<span class="{class}">{text}</span>"#),
            );
        }
        assert_escaped(&badge(Badge::Category(HOSTILE)), 1);
    }
}

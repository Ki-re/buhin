//! Stack and split, DESIGN section 3.3.

use maud::{Html, html};

/// Blocks below each other.
pub fn stack(blocks: &[Html]) -> Html {
    html! { div class="stack" { @for block in blocks { (block) } } }
}

/// A main column and an aside beside each other, each a stack of blocks.
pub fn split(main: &[Html], aside: &[Html]) -> Html {
    html! { div class="split" { (stack(main)) (stack(aside)) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::{assert_same, example};

    #[test]
    fn renders_the_example() {
        let split = split(
            &[html! { p { "Main column" } }],
            &[html! { p { "Side column" } }],
        );
        assert_same(&split, &example("3.3", 0));
    }
}

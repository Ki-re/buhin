//! Button and link-button, DESIGN section 3.5.

use maud::{Html, html};

/// How a button looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// Every action that is not primary.
    Secondary,
    /// The one main action of the page.
    Primary,
    /// The button of a confirmation page only.
    Danger,
}

impl Variant {
    fn class(self) -> &'static str {
        match self {
            Self::Secondary => "button",
            Self::Primary => "button button-primary",
            Self::Danger => "button button-danger",
        }
    }
}

/// A button that submits its form.
pub fn button(text: &str, variant: Variant) -> Html {
    html! { button class=(variant.class()) type="submit" { (text) } }
}

/// A secondary button that submits its form to another address.
pub fn button_to(text: &str, address: &str) -> Html {
    html! { button class="button" type="submit" formaction=(address) { (text) } }
}

/// A link to a page that looks like a button.
pub fn link_button(text: &str, href: &str, variant: Variant) -> Html {
    html! { a class=(variant.class()) href=(href) { (text) } }
}

/// The small link-button of panel headers and lists.
pub fn link_button_small(content: Html, href: &str) -> Html {
    html! { a class="button button-small" href=(href) { (content) } }
}

/// A link-button that downloads a file.
pub fn download_button(text: &str, href: &str) -> Html {
    html! { a class="button" href=(href) download { (text) } }
}

/// The row that holds buttons. Without any it renders nothing.
pub fn actions(items: &[Html]) -> Html {
    html! {
        @if !items.is_empty() {
            div class="actions" { @for item in items { (item) } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::join;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};

    #[test]
    fn renders_the_example() {
        let row = actions(&[
            button("Save part", Variant::Primary),
            link_button("Cancel", "/parts", Variant::Secondary),
        ]);
        assert_same(&row, &example("3.5", 0));
        assert_eq!(actions(&[]).into_string(), "");
    }

    #[test]
    fn renders_every_variant() {
        for (variant, class) in [
            (Variant::Secondary, "button"),
            (Variant::Primary, "button button-primary"),
            (Variant::Danger, "button button-danger"),
        ] {
            assert_same(
                &button("Go", variant),
                &format!(r#"<button class="{class}" type="submit">Go</button>"#),
            );
            assert_same(
                &link_button("Go", "/x", variant),
                &format!(r#"<a class="{class}" href="/x">Go</a>"#),
            );
        }
    }

    #[test]
    fn renders_small_other_address_and_download() {
        assert_same(
            &link_button_small(join(&[&"Add offer"]), "/x"),
            r#"<a class="button button-small" href="/x">Add offer</a>"#,
        );
        assert_same(
            &button_to("Check file", "/sharing/check"),
            r#"<button class="button" type="submit" formaction="/sharing/check">Check file</button>"#,
        );
        assert_same(
            &download_button("Download CSV", "/x"),
            r#"<a class="button" href="/x" download>Download CSV</a>"#,
        );
    }

    #[test]
    fn escapes_every_text() {
        assert_escaped(&button(HOSTILE, Variant::Primary), 1);
        assert_escaped(&button_to(HOSTILE, HOSTILE), 2);
        assert_escaped(&link_button(HOSTILE, HOSTILE, Variant::Secondary), 2);
        assert_escaped(&link_button_small(join(&[&HOSTILE]), HOSTILE), 2);
        assert_escaped(&download_button(HOSTILE, HOSTILE), 2);
    }
}

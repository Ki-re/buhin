//! The components of the web view: `docs/DESIGN.md` section 3, one module per heading.
//!
//! A `&str` argument is plain text and is escaped. A [`Html`] argument holds the result of
//! other functions of this module; [`join`] puts text and components on one line.

pub mod alert;
pub mod attachment_list;
pub mod badge;
pub mod breadcrumbs;
pub mod button;
pub mod code;
pub mod confirmation;
pub mod controls;
pub mod description_list;
pub mod disclosure;
pub mod empty_state;
pub mod filter_form;
pub mod form;
pub mod hidden_text;
pub mod layout;
pub mod link;
pub mod list;
pub mod page_header;
pub mod pagination;
pub mod panel;
pub mod recorded_text;
pub mod sentence;
pub mod shell;
pub mod stats;
pub mod table;
#[cfg(test)]
pub(crate) mod testing;
pub mod time;

use maud::{Html, ToHtml, html};

/// `/static/buhin.css`: the tokens, then the components.
pub const STYLESHEET: &str = concat!(
    include_str!("tokens.css"),
    "\n",
    include_str!("components.css")
);

/// `/static/htmx.min.js`.
// The unmodified release file of htmx 2.0.11, licence in `htmx.LICENSE`.
// Source: https://github.com/bigskysoftware/htmx/releases/download/v2.0.11/htmx.min.js,
// equal to dist/htmx.min.js of the npm package htmx.org 2.0.11.
// A test below checks its SHA-256.
pub const HTMX_JS: &str = include_str!("htmx.min.js");

/// `/static/logo.svg`.
pub const LOGO_SVG: &str = include_str!("../../../../assets/logo.svg");

/// Puts texts and components after each other, for example a sentence around a recorded value.
pub fn join(parts: &[&dyn ToHtml]) -> Html {
    html! { @for part in parts { (part) } }
}

/// The id made from a visible text, for the title of a panel and the caption of a table.
fn text_id(text: &str, suffix: &str) -> String {
    let mut id = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if !id.ends_with('-') {
            id.push('-');
        }
    }
    id + suffix
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;

    #[test]
    fn the_stylesheet_is_the_tokens_then_the_components() {
        let (tokens, components) = STYLESHEET
            .split_once(include_str!("components.css"))
            .unwrap();
        assert_eq!(tokens.trim_end(), include_str!("tokens.css").trim_end());
        assert_eq!(components, "");
    }

    #[test]
    fn htmx_is_the_release_file() {
        let sha256: String = Sha256::digest(HTMX_JS)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            sha256,
            "d6fdc75f204e6bdefa99b69bf1e6d4ac69b8a364f77929f45c13476b4000f717"
        );
    }

    #[test]
    fn the_logo_is_embedded() {
        assert!(LOGO_SVG.starts_with("<svg "));
    }

    #[test]
    fn join_escapes_text_and_keeps_components() {
        let joined = join(&[&"250 pcs in ", &recorded_text::line("A<3")]);
        assert_eq!(
            joined.into_string(),
            r#"250 pcs in <span dir="auto">A&lt;3</span>"#
        );
        testing::assert_escaped(&join(&[&testing::HOSTILE]), 1);
    }

    #[test]
    fn ids_follow_from_the_text() {
        for (text, id) in [
            ("Change stock", "change-stock-title"),
            ("Import a .buhin file", "import-a-buhin-file-title"),
            ("Größe 2", "gr-e-2-title"),
        ] {
            assert_eq!(text_id(text, "-title"), id);
        }
    }
}

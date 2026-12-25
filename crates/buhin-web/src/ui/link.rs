//! Link, DESIGN section 3.6.

use buhin_core::validate;
use maud::{Html, html};

use super::hidden_text::hidden_text;

/// A link to a page of the web view. A stored URL never comes here: it becomes a link only
/// through [`external_link`], which checks it.
pub fn link(href: &str, content: Html) -> Html {
    html! { a href=(href) { (content) } }
}

/// A link to an exported or attached file.
pub fn download_link(href: &str, content: Html) -> Html {
    html! { a href=(href) download { (content) } }
}

/// An action of a table row, such as "Edit", that repeats the name of the row in hidden text.
pub fn row_link(href: &str, text: &str, row_name: &str) -> Html {
    html! { a href=(href) { (text) (hidden_text(&format!(" {row_name}"))) } }
}

/// A link to a stored listing URL, ending with "on" and the host. `None` when the URL is not
/// valid: it is then shown as recorded text.
pub fn external_link(url: &str, content: Html) -> Option<Html> {
    let host = host(url)?;
    Some(html! { a href=(url) rel="noopener noreferrer" { (content) " on " (host) } })
}

/// The host of a URL that `validate::url` accepts, without the port.
fn host(url: &str) -> Option<&str> {
    validate::url("url", url).ok()?;
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    match authority.find(']') {
        Some(end) => authority.get(..=end),
        None => authority.split(':').next(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::join;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};

    #[test]
    fn renders_the_examples() {
        let project = link("/projects/lamp", join(&[&"Desk lamp"]));
        let listing = external_link("https://example.com/item/C17414", join(&[&"C17414"])).unwrap();
        assert_same(
            &html! { p { (project) } p { (listing) } },
            &example("3.6", 0),
        );
    }

    #[test]
    fn renders_downloads_and_row_actions() {
        assert_same(
            &download_link("/x", join(&[&"reel.png"])),
            r#"<a href="/x" download>reel.png</a>"#,
        );
        assert_same(
            &row_link("/x", "Edit", "Resistor"),
            r#"<a href="/x">Edit<span class="visually-hidden"> Resistor</span></a>"#,
        );
    }

    #[test]
    fn names_the_host_of_a_listing() {
        for (url, expected) in [
            ("https://example.com", "example.com"),
            ("http://example.com:8080/a:b", "example.com"),
            (
                "https://shop.example.com?u=http://example.org",
                "shop.example.com",
            ),
            ("https://example.com#x", "example.com"),
            ("HTTPS://example.com/x", "example.com"),
            ("http://[::1]:8080/x", "[::1]"),
            ("http://[::1]/x", "[::1]"),
        ] {
            assert_eq!(host(url), Some(expected), "{url}");
        }
    }

    #[test]
    fn refuses_a_url_that_is_not_valid() {
        for url in [
            "",
            "javascript:alert(1)",
            "data:text/html,x",
            "//example.com/x",
            "https://user@example.com/x",
            "https://example.com/a b",
            "https://example.com\\@example.org",
        ] {
            assert!(external_link(url, join(&[&"x"])).is_none(), "{url}");
        }
    }

    #[test]
    fn escapes_every_text() {
        assert_escaped(&link(HOSTILE, join(&[&HOSTILE])), 2);
        assert_escaped(&download_link(HOSTILE, join(&[&HOSTILE])), 2);
        assert_escaped(&row_link(HOSTILE, HOSTILE, HOSTILE), 3);
        let url = r#"https://example.com/<b/title="x">&'"#;
        let listing = external_link(url, join(&[&HOSTILE])).unwrap();
        assert_escaped(&listing, 1);
        assert_eq!(
            crate::ui::testing::attribute(&listing, "a", "href").unwrap(),
            url
        );
    }
}

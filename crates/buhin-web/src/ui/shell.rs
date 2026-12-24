//! Page shell, DESIGN section 3.1.

use maud::{DOCTYPE, Html, html};

const HTMX_CONFIG: &str = r##"{"includeIndicatorStyles":false,"allowEval":false,"allowScriptTags":false,"selfRequestsOnly":true,"historyCacheSize":0,"refreshOnHistoryMiss":true,"responseHandling":[{"code":"[23]..","swap":true},{"code":"[45]..","swap":true,"error":true,"target":"#main","select":"#main"}]}"##;

const NAVIGATION: [(NavEntry, &str, &str); 6] = [
    (NavEntry::Dashboard, "/", "Dashboard"),
    (NavEntry::Parts, "/parts", "Parts"),
    (NavEntry::Stock, "/stock", "Stock"),
    (NavEntry::Projects, "/projects", "Projects"),
    (NavEntry::Suppliers, "/suppliers", "Suppliers"),
    (NavEntry::Sharing, "/sharing", "Import and export"),
];

/// An entry of the navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavEntry {
    /// `/`
    Dashboard,
    /// `/parts`
    Parts,
    /// `/stock`
    Stock,
    /// `/projects`
    Projects,
    /// `/suppliers`
    Suppliers,
    /// `/sharing`
    Sharing,
}

/// What the header holds.
#[derive(Debug, Clone, Copy)]
pub enum Frame {
    /// The navigation, with the entry whose section contains the page.
    Site(Option<NavEntry>),
    /// The name only, for the login page.
    Login,
}

/// The frame of a page.
#[derive(Debug, Clone, Copy)]
pub struct Shell<'a> {
    /// The text of the `<h1>`.
    pub title: &'a str,
    /// Whether the page shows an error summary.
    pub error: bool,
    /// What the header holds.
    pub frame: Frame,
}

/// A complete page. `main` is in the order breadcrumbs, alert, page header, content.
pub fn shell(shell: &Shell<'_>, main: &[Html]) -> Html {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="color-scheme" content="light dark";
                meta name="htmx-config" content=(HTMX_CONFIG);
                title { @if shell.error { "Error: " } (shell.title) " · Buhin" }
                link rel="icon" href="/static/logo.svg" type="image/svg+xml";
                link rel="stylesheet" href="/static/buhin.css";
                script src="/static/htmx.min.js" defer {}
            }
            body {
                a class="skip-link" href="#main" { "Skip to content" }
                header class="site-header" {
                    @match shell.frame {
                        Frame::Site(current) => {
                            a class="site-name" href="/" { (name()) }
                            (navigation(current))
                        }
                        Frame::Login => { p class="site-name" { (name()) } }
                    }
                }
                main id="main" class="page" tabindex="-1" {
                    @for block in main { (block) }
                }
                footer class="site-footer" { p { "Buhin " (env!("CARGO_PKG_VERSION")) } }
            }
        }
    }
}

fn name() -> Html {
    html! { img class="site-logo" src="/static/logo.svg" alt=""; " Buhin" }
}

fn navigation(current: Option<NavEntry>) -> Html {
    html! {
        nav class="site-nav" aria-label="Main" {
            ul {
                @for (entry, href, text) in NAVIGATION {
                    li {
                        a href=(href) aria-current=[(current == Some(entry)).then_some("page")] {
                            (text)
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::page_header::{PageHeader, page_header};
    use crate::ui::testing::{
        HOSTILE, assert_escaped, assert_same, attribute, elements, example, text,
    };

    fn page(title: &str, error: bool, frame: Frame) -> Html {
        let header = page_header(&PageHeader {
            title: html! { (title) },
            badges: &[],
            list_count: None,
            actions: &[],
        });
        shell(
            &Shell {
                title,
                error,
                frame,
            },
            &[header],
        )
    }

    #[test]
    fn renders_the_example() {
        let page = page("Parts", false, Frame::Site(Some(NavEntry::Parts)));
        let version = format!("Buhin {}", env!("CARGO_PKG_VERSION"));
        let expected = example("3.1", 0);
        assert!(expected.contains("Buhin 0.2.0"));
        assert_same(&page, &expected.replace("Buhin 0.2.0", &version));
        assert!(
            page.into_string()
                .starts_with("<!DOCTYPE html><html lang=\"en\">")
        );
    }

    #[test]
    fn marks_the_entry_of_the_page_only() {
        for (entry, href, text_of_entry) in NAVIGATION {
            let page = page("x", false, Frame::Site(Some(entry)));
            assert_eq!(text(&page, "[aria-current]"), text_of_entry);
            assert_eq!(
                attribute(&page, "[aria-current=page]", "href").unwrap(),
                href
            );
        }
        let outside = page("x", false, Frame::Site(None));
        assert_eq!(elements(&outside, "[aria-current]"), 0);
        assert_eq!(elements(&outside, "nav a"), 6);
    }

    #[test]
    fn login_has_the_name_without_links() {
        let page = page("Log in", false, Frame::Login);
        assert_eq!(elements(&page, "nav, header a"), 0);
        assert_eq!(text(&page, "header > p.site-name"), " Buhin");
        assert_eq!(elements(&page, "p.site-name > img.site-logo"), 1);
    }

    #[test]
    fn an_error_is_named_in_the_title() {
        let page = page("Edit part", true, Frame::Site(None));
        assert_eq!(text(&page, "title"), "Error: Edit part · Buhin");
    }

    #[test]
    fn escapes_the_title() {
        assert_escaped(&page(HOSTILE, false, Frame::Site(None)), 2);
    }
}

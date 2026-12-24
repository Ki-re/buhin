//! Compares components with the examples of `docs/DESIGN.md`.

use std::fmt::Write;

use maud::Html;
use scraper::{ElementRef, Selector};

/// Text that would become an element if it were not escaped.
pub const HOSTILE: &str = r#"<b title="x">&'"#;

/// The HTML example `number`, from 0, of a section such as `3.4`.
pub fn example(section: &str, number: usize) -> String {
    let design = include_str!("../../../../docs/DESIGN.md");
    let (_, rest) = design.split_once(&format!("\n### {section} ")).unwrap();
    let body = rest.split("\n## ").next().unwrap();
    let body = body.split("\n### ").next().unwrap();
    let block = body.split("```html\n").nth(number + 1).unwrap();
    block.split("```").next().unwrap().to_owned()
}

/// Fails unless both have the same elements, attributes and text in the same order. The line
/// breaks between the tags of an example do not count.
#[track_caller]
pub fn assert_same(markup: &Html, expected: &str) {
    assert_eq!(outline(&markup.clone().into_string()), outline(expected));
}

/// Fails unless [`HOSTILE`] occurs `count` times as text or attribute value and never as markup.
#[track_caller]
pub fn assert_escaped(markup: &Html, count: usize) {
    assert_eq!(elements(markup, "b"), 0);
    assert_eq!(
        outline(&markup.clone().into_string())
            .matches(HOSTILE)
            .count(),
        count
    );
}

/// How many elements match a selector.
pub fn elements(markup: &Html, selector: &str) -> usize {
    parse(&markup.clone().into_string())
        .select(&Selector::parse(selector).unwrap())
        .count()
}

/// The text of the only element that matches a selector.
#[track_caller]
pub fn text(markup: &Html, selector: &str) -> String {
    let html = parse(&markup.clone().into_string());
    let selector = Selector::parse(selector).unwrap();
    let found: Vec<_> = html.select(&selector).collect();
    assert_eq!(found.len(), 1);
    found[0].text().collect()
}

/// An attribute of the only element that matches a selector.
#[track_caller]
pub fn attribute(markup: &Html, selector: &str, name: &str) -> Option<String> {
    let html = parse(&markup.clone().into_string());
    let selector = Selector::parse(selector).unwrap();
    let found: Vec<_> = html.select(&selector).collect();
    assert_eq!(found.len(), 1);
    found[0].attr(name).map(str::to_owned)
}

fn parse(html: &str) -> scraper::Html {
    if html.starts_with("<!DOCTYPE") {
        scraper::Html::parse_document(html)
    } else {
        scraper::Html::parse_fragment(html)
    }
}

fn outline(html: &str) -> String {
    let mut lines = String::new();
    add(parse(html).root_element(), 0, &mut lines);
    lines
}

fn add(element: ElementRef<'_>, depth: usize, lines: &mut String) {
    let mut attributes: Vec<_> = element.value().attrs().collect();
    attributes.sort_unstable();
    write!(lines, "{:depth$}{}", "", element.value().name()).unwrap();
    for (name, value) in attributes {
        write!(lines, " {name}=[{value}]").unwrap();
    }
    lines.push('\n');
    for child in element.children() {
        if let Some(child) = ElementRef::wrap(child) {
            add(child, depth + 1, lines);
        } else if let Some(text) = child.value().as_text()
            && !(text.trim().is_empty() && text.contains('\n'))
        {
            writeln!(lines, "{:depth$} “{}”", "", &**text).unwrap();
        }
    }
}

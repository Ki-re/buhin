//! Rules S1 to S11 and the class list of `docs/DESIGN.md` section 8, checked against the source
//! files. Each rule is a function that returns what breaks it, so that a test can also show that
//! it rejects a bad input.

use std::collections::BTreeSet;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use cssparser::color::parse_named_color;
use cssparser::{ParseError, Parser, Token};

// ---------------------------------------------------------------------------------------------
// Source files

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// Without the file the text is empty, and no real source passes as empty.
fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(crate_dir().join(path)).unwrap_or_default()
}

fn design() -> String {
    read("../../docs/DESIGN.md")
}

fn tokens_css() -> String {
    read("src/ui/tokens.css")
}

fn components_css() -> String {
    read("src/ui/components.css")
}

/// The files below a directory, relative to the crate and with `/`.
fn files(directory: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut open = vec![directory.to_owned()];
    while let Some(directory) = open.pop() {
        for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
            let path: PathBuf = entry.path();
            if path.is_dir() {
                open.push(path);
            } else if let Ok(path) = path.strip_prefix(crate_dir()) {
                found.push(path.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found
}

fn token_block(design: &str) -> &str {
    design
        .split("### 2.2 ")
        .nth(1)
        .and_then(|section| section.split("```css\n").nth(1))
        .and_then(|block| block.split("```").next())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// CSS

/// A token with the tokens inside its brackets and its place in the file.
#[derive(Clone)]
struct Node<'i> {
    token: Token<'i>,
    children: Vec<Node<'i>>,
    span: Range<usize>,
}

impl Node<'_> {
    fn ident(&self) -> Option<String> {
        match &self.token {
            Token::Ident(name) => Some(name.to_ascii_lowercase()),
            _ => None,
        }
    }

    fn function(&self) -> Option<String> {
        match &self.token {
            Token::Function(name) => Some(name.to_ascii_lowercase()),
            _ => None,
        }
    }

    fn is_var(&self) -> bool {
        self.function().as_deref() == Some("var")
    }

    fn is_zero(&self) -> bool {
        matches!(self.token, Token::Number { value: 0.0, .. })
    }
}

fn nodes<'i>(parser: &mut Parser<'i>) -> Vec<Node<'i>> {
    let mut found = Vec::new();
    loop {
        parser.skip_whitespace();
        let start = parser.position().byte_index();
        let Ok(token) = parser.next().cloned() else {
            return found;
        };
        let children = match token {
            Token::Function(_)
            | Token::ParenthesisBlock
            | Token::SquareBracketBlock
            | Token::CurlyBracketBlock => parser
                .parse_nested_block(|inner| Ok::<_, ParseError<()>>(nodes(inner)))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let span = start..parser.position().byte_index();
        found.push(Node {
            token,
            children,
            span,
        });
    }
}

fn css_nodes(css: &str) -> Vec<Node<'_>> {
    nodes(&mut Parser::new(css))
}

/// These tokens and all those inside their brackets.
fn flat<'a, 'i>(nodes: &'a [Node<'i>]) -> Vec<&'a Node<'i>> {
    nodes
        .iter()
        .flat_map(|node| std::iter::once(node).chain(flat(&node.children)))
        .collect()
}

/// The source text from the first to the last of these tokens, with single spaces.
fn text(css: &str, nodes: &[Node<'_>]) -> String {
    let span = nodes.first().zip(nodes.last());
    let span = span.map_or(0..0, |(first, last)| first.span.start..last.span.end);
    let text = css.get(span).unwrap_or_default();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `name: value` with the selector around it and the at-rule around that. What does not have this
/// form has an empty name.
#[derive(Clone)]
struct Declaration<'i> {
    at_rule: String,
    selector: String,
    name: String,
    value: Vec<Node<'i>>,
    text: String,
}

impl Declaration<'_> {
    fn selects(&self, selector: &str) -> bool {
        self.selector.split(',').any(|one| one.trim() == selector)
    }

    fn breaks(&self, why: &str) -> String {
        let Self {
            selector,
            name,
            text,
            ..
        } = self;
        format!("{selector} {{ {name}: {text} }}: {why}")
    }

    /// Whether the value is one `var()` or one of these words, or 0 when `0` is among them.
    fn is_token_or(&self, words: &[&str]) -> bool {
        match self.value.as_slice() {
            [only] => {
                only.is_var()
                    || only
                        .ident()
                        .is_some_and(|word| words.contains(&word.as_str()))
                    || only.is_zero() && words.contains(&"0")
            }
            _ => false,
        }
    }
}

fn declarations(css: &str) -> Vec<Declaration<'_>> {
    let mut found = Vec::new();
    add_rules(css, &css_nodes(css), "", &mut found);
    found
}

fn add_rules<'i>(
    css: &'i str,
    nodes: &[Node<'i>],
    at_rule: &str,
    found: &mut Vec<Declaration<'i>>,
) {
    let ends_a_rule =
        |node: &Node<'_>| matches!(node.token, Token::CurlyBracketBlock | Token::Semicolon);
    for rule in nodes.split_inclusive(ends_a_rule) {
        let Some((block, prelude)) = rule.split_last() else {
            continue;
        };
        let selector = text(css, prelude);
        if selector.starts_with('@') {
            add_rules(css, &block.children, &selector, found);
            continue;
        }
        for one in block
            .children
            .split(|node| matches!(node.token, Token::Semicolon))
            .filter(|one| !one.is_empty())
        {
            let (name, value) = match one {
                [name, colon, value @ ..] if matches!(colon.token, Token::Colon) => {
                    (name.ident().unwrap_or_default(), value)
                }
                _ => (String::new(), one),
            };
            found.push(Declaration {
                at_rule: at_rule.to_owned(),
                selector: selector.clone(),
                name,
                value: value.to_vec(),
                text: text(css, value),
            });
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Rust

/// A character of code, or the content of a string literal. White space and comments are dropped.
enum Piece {
    Code(char),
    Literal(String),
}

fn pieces(source: &str) -> Vec<Piece> {
    let mut found = Vec::new();
    let mut rest = source;
    let mut in_word = false;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("//") {
            rest = rest.split_once('\n').map_or("", |(_, rest)| rest);
        } else if rest.starts_with("/*") {
            rest = after_block_comment(rest);
        } else if let Some((literal, after)) = raw_string(rest).filter(|_| !in_word) {
            found.push(Piece::Literal(literal.to_owned()));
            rest = after;
        } else if c == '"' {
            let (literal, after) = until_quote(rest.get(1..).unwrap_or_default(), '"');
            found.push(Piece::Literal(literal.to_owned()));
            rest = after;
        } else if let Some(after) = after_char_literal(rest) {
            rest = after;
        } else {
            if !c.is_whitespace() {
                found.push(Piece::Code(c));
            }
            rest = rest.get(c.len_utf8()..).unwrap_or_default();
            // `br"` and `cr"` start a raw string too.
            in_word = (c.is_alphanumeric() || c == '_') && !matches!(c, 'b' | 'c');
            continue;
        }
        in_word = false;
    }
    found
}

fn after_block_comment(comment: &str) -> &str {
    let mut depth = 0_usize;
    let mut rest = comment;
    while !rest.is_empty() {
        if let Some(inner) = rest.strip_prefix("/*") {
            depth += 1;
            rest = inner;
        } else if let Some(after) = rest.strip_prefix("*/") {
            depth -= 1;
            rest = after;
            if depth == 0 {
                break;
            }
        } else {
            let mut chars = rest.chars();
            chars.next();
            rest = chars.as_str();
        }
    }
    rest
}

fn raw_string(source: &str) -> Option<(&str, &str)> {
    let rest = source.strip_prefix('r')?;
    let text = rest.trim_start_matches('#');
    let hashes = rest.get(..rest.len() - text.len())?;
    text.strip_prefix('"')?.split_once(&format!("\"{hashes}"))
}

/// Splits after the first quote that no backslash escapes.
fn until_quote(text: &str, quote: char) -> (&str, &str) {
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            let after = text.get(index + 1..).unwrap_or_default();
            return (text.get(..index).unwrap_or_default(), after);
        }
    }
    (text, "")
}

/// `'a'` or `'\n'`, but not the lifetime `'a`.
fn after_char_literal(source: &str) -> Option<&str> {
    let text = source.strip_prefix('\'')?;
    let mut chars = text.chars();
    if chars.next()? == '\\' {
        Some(until_quote(text, '\'').1)
    } else {
        chars.as_str().strip_prefix('\'')
    }
}

/// The code outside items marked `#[cfg(test)]`, and the string literals in it.
fn outside_tests(source: &str) -> (String, Vec<String>) {
    let mut code = String::new();
    let mut literals = Vec::new();
    let mut pieces = pieces(source).into_iter();
    while let Some(piece) = pieces.next() {
        match piece {
            Piece::Code(c) => code.push(c),
            Piece::Literal(literal) => {
                code.push('"');
                literals.push(literal);
            }
        }
        if code.ends_with("#[cfg(test)]") {
            let mut depth = 0_usize;
            for piece in pieces.by_ref() {
                match piece {
                    Piece::Code('{') => depth += 1,
                    Piece::Code('}') if depth <= 1 => break,
                    Piece::Code('}') => depth -= 1,
                    Piece::Code(';') if depth == 0 => break,
                    _ => {}
                }
            }
        }
    }
    (code, literals)
}

// ---------------------------------------------------------------------------------------------
// The rules. Each returns what breaks it.

/// Text without white space.
fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

fn s1(tokens: &str, design: &str) -> Vec<String> {
    let block = squeezed(token_block(design));
    if !block.is_empty() && squeezed(tokens) == block {
        Vec::new()
    } else {
        vec!["tokens.css differs from section 2.2".to_owned()]
    }
}

const COLOR_FUNCTIONS: [&str; 12] = [
    "rgb",
    "rgba",
    "hsl",
    "hsla",
    "hwb",
    "lab",
    "lch",
    "oklab",
    "oklch",
    "color",
    "color-mix",
    "light-dark",
];

/// The system colours of CSS Color 4, then its deprecated ones.
const SYSTEM_COLORS: [&str; 42] = [
    "accentcolor",
    "accentcolortext",
    "activetext",
    "buttonborder",
    "buttonface",
    "buttontext",
    "canvas",
    "canvastext",
    "field",
    "fieldtext",
    "graytext",
    "highlight",
    "highlighttext",
    "linktext",
    "mark",
    "marktext",
    "selecteditem",
    "selecteditemtext",
    "visitedtext",
    "activeborder",
    "activecaption",
    "appworkspace",
    "background",
    "buttonhighlight",
    "buttonshadow",
    "captiontext",
    "inactiveborder",
    "inactivecaption",
    "inactivecaptiontext",
    "infobackground",
    "infotext",
    "menu",
    "menutext",
    "scrollbar",
    "threeddarkshadow",
    "threedface",
    "threedhighlight",
    "threedlightshadow",
    "threedshadow",
    "window",
    "windowframe",
    "windowtext",
];

fn s2(css: &str) -> Vec<String> {
    let is_color = |node: &Node<'_>| match &node.token {
        Token::Hash(_) | Token::IDHash(_) => true,
        Token::Function(name) => COLOR_FUNCTIONS.contains(&name.to_ascii_lowercase().as_str()),
        Token::Ident(name) => {
            let name = name.to_ascii_lowercase();
            parse_named_color(&name).is_ok() || SYSTEM_COLORS.contains(&name.as_str())
        }
        _ => false,
    };
    declarations(css)
        .iter()
        .filter(|one| flat(&one.value).into_iter().any(is_color))
        .map(|one| one.breaks("a colour outside the tokens"))
        .collect()
}

const MEDIA: [&str; 2] = ["@media (width < 48rem)", "@media (width < 72rem)"];

fn s3(css: &str) -> Vec<String> {
    declarations(css)
        .iter()
        .flat_map(|one| {
            let number = has_literal(&one.value, takes_numbers(&one.name))
                .then(|| one.breaks("a number outside the tokens"));
            let media = !one.at_rule.is_empty() && !MEDIA.contains(&one.at_rule.as_str());
            number
                .into_iter()
                .chain(media.then(|| one.breaks("a condition that is not in section 2.7")))
        })
        .collect()
}

fn takes_numbers(property: &str) -> bool {
    [
        "flex",
        "flex-grow",
        "flex-shrink",
        "order",
        "grid-column",
        "grid-row",
    ]
    .contains(&property)
}

/// Whether a value has a number that rule S3 does not allow at its place.
fn has_literal(nodes: &[Node<'_>], numbers: bool) -> bool {
    nodes.iter().any(|node| {
        let numbers = match node.function().as_deref() {
            Some("calc" | "min" | "max" | "minmax" | "clamp") => true,
            Some("repeat") => {
                // Only the count may be a plain number.
                let (count, tracks) = node.children.split_at(node.children.len().min(1));
                return has_literal(count, true) || has_literal(tracks, false);
            }
            _ => numbers,
        };
        match &node.token {
            Token::Dimension { unit, .. } => !unit.eq_ignore_ascii_case("fr"),
            Token::Number { .. } => !numbers && !node.is_zero(),
            _ => has_literal(&node.children, numbers),
        }
    })
}

fn s4(css: &str) -> Vec<String> {
    let allowed = |one: &Declaration<'_>| match one.name.as_str() {
        "font"
        | "font-size"
        | "font-family"
        | "font-weight"
        | "line-height"
        | "z-index"
        | "transition-duration"
        | "transition-delay" => one.is_token_or(&["inherit", "none", "0"]),
        "transition" => {
            one.is_token_or(&["inherit", "none", "0"])
                || one
                    .value
                    .split(|node| matches!(node.token, Token::Comma))
                    .all(|part| match part {
                        [property, times @ ..] => {
                            property.ident().is_some()
                                && (2..=3).contains(&times.len())
                                && times.iter().all(Node::is_var)
                        }
                        [] => false,
                    })
        }
        _ => true,
    };
    declarations(css)
        .iter()
        .filter(|one| !allowed(one))
        .map(|one| one.breaks("not one token"))
        .collect()
}

fn s5(tokens: &str, components: &str) -> Vec<String> {
    let token_rules = declarations(tokens);
    let component_rules = declarations(components);
    let declared: BTreeSet<_> = token_rules
        .iter()
        .filter(|one| one.name.starts_with("--"))
        .map(|one| one.name.clone())
        .collect();
    let mut used = BTreeSet::new();
    let mut broken = Vec::new();
    for one in token_rules.iter().chain(&component_rules) {
        for var in flat(&one.value).into_iter().filter(|node| node.is_var()) {
            match var.children.as_slice() {
                [name] if name.ident().is_some_and(|name| declared.contains(&name)) => {
                    used.extend(name.ident());
                }
                _ => broken.push(one.breaks("not a property of section 2.2, or with a fallback")),
            }
        }
    }
    let own = component_rules
        .iter()
        .filter(|one| one.name.starts_with("--"));
    broken.extend(own.map(|one| one.breaks("a custom property outside tokens.css")));
    let unused = declared.difference(&used);
    broken.extend(unused.map(|name| format!("{name} is not used")));
    broken
}

/// What neither file may contain.
fn s6(css: &str) -> Vec<String> {
    let nodes = css_nodes(css);
    let nodes = flat(&nodes);
    let mut broken = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let next = nodes.get(index + 1).and_then(|next| next.ident());
        let banned = match &node.token {
            Token::AtKeyword(name) => !name.eq_ignore_ascii_case("media"),
            Token::UnquotedUrl(_) | Token::BadUrl(_) => true,
            Token::Function(name) => name.eq_ignore_ascii_case("url"),
            Token::Delim('!') => next.as_deref() == Some("important"),
            _ => false,
        };
        if banned {
            broken.push(css.get(node.span.clone()).unwrap_or_default().to_owned());
        }
    }
    let banned = |one: &&Declaration<'_>| match one.name.as_str() {
        "box-shadow" => true,
        "outline" => one.value.iter().any(|node| {
            node.is_zero()
                || matches!(node.token, Token::Dimension { value: 0.0, .. })
                || node.ident().as_deref() == Some("none")
        }),
        "position" => matches!(one.text.as_str(), "fixed" | "sticky"),
        _ => false,
    };
    let declarations = declarations(css);
    broken.extend(
        declarations
            .iter()
            .filter(banned)
            .map(|one| one.breaks("not allowed")),
    );
    broken
}

/// Checks paths relative to the crate.
fn s7(paths: &[String]) -> Vec<String> {
    let allowed = |path: &str| match path.rsplit_once('.') {
        Some((_, "js")) => path == "src/ui/htmx.min.js",
        Some((_, "css")) => path.starts_with("src/ui/"),
        _ => true,
    };
    paths
        .iter()
        .filter(|path| !allowed(path))
        .cloned()
        .collect()
}

/// Whether a `use` names the macro of `maud`, or gives the crate another name. The macro would
/// then not be found by its own. The code has no white space.
fn imports_the_macro(code: &str) -> bool {
    code.split(';').any(|statement| {
        let Some((_, names)) = ["usemaud", "use::maud"]
            .iter()
            .find_map(|start| statement.split_once(start))
        else {
            return false;
        };
        names.starts_with("as")
            || names.contains('*')
            || names
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|word| word.starts_with("html") || word.starts_with("selfas"))
    })
}

/// Checks a Rust file outside `ui/`.
fn s8(source: &str) -> Vec<String> {
    let (code, literals) = outside_tests(source);
    let words = ["html!", "html_lazy!", "PreEscaped", "already_escaped"];
    let words = words.into_iter().filter(|word| code.contains(word));
    let is_markup = |literal: &&String| {
        literal
            .split('<')
            .skip(1)
            .any(|after| after.starts_with(|c: char| c.is_ascii_alphabetic() || "/!".contains(c)))
    };
    words
        .map(str::to_owned)
        .chain(imports_the_macro(&code).then(|| "an import of maud::html".to_owned()))
        .chain(literals.iter().filter(is_markup).cloned())
        .collect()
}

/// The declarations that keep a page from scrolling sideways: selector, property, and the whole
/// value or, when it is empty, any value.
const NEEDED: [(&str, &str, &str); 13] = [
    (".page", "grid-template-columns", "minmax(0, 1fr)"),
    (".stack", "grid-template-columns", "minmax(0, 1fr)"),
    (".panel", "grid-template-columns", "minmax(0, 1fr)"),
    (
        ".split",
        "grid-template-columns",
        "minmax(0, 1fr) var(--size-aside)",
    ),
    (".table .cell-location", "overflow-wrap", "anywhere"),
    (".table tbody th", "min-width", "var(--size-cell-min)"),
    (".table td", "overflow-wrap", "break-word"),
    (".page", "gap", ""),
    (".alert ul", "gap", ""),
    (".input", "width", "100%"),
    (".input-number", "max-width", "100%"),
    (".filter-form .field", "min-width", "0"),
    (".field-group .field", "min-width", "0"),
];

fn s9(declarations: &[Declaration<'_>]) -> Vec<String> {
    NEEDED
        .iter()
        .filter(|(selector, name, value)| {
            // The last one wins.
            let last = declarations
                .iter()
                .rfind(|one| one.at_rule.is_empty() && one.selects(selector) && one.name == *name);
            !last.is_some_and(|one| value.is_empty() || one.text == *value)
        })
        .map(|(selector, name, value)| format!("{selector} {{ {name}: {value} }} is missing"))
        .collect()
}

/// Checks a Rust file of `ui/`, its tests and comments included.
fn s10(source: &str) -> Vec<String> {
    ["PreEscaped", "already_escaped"]
        .into_iter()
        .filter(|word| source.contains(word))
        .map(str::to_owned)
        .collect()
}

/// Whether one of the selectors ends in `input`, `select`, `textarea` or a class `input*`.
fn selects_a_control(selector: &str) -> bool {
    selector.split(',').any(|one| {
        let last = one.trim().rsplit([' ', '>', '+', '~']).next();
        flat(&css_nodes(last.unwrap_or_default()))
            .iter()
            .filter_map(|node| node.ident())
            .any(|name| name.starts_with("input") || name == "select" || name == "textarea")
    })
}

/// Below 16 px a phone zooms into a focused field.
fn s11(tokens: &str, components: &str) -> Vec<String> {
    let tokens = declarations(tokens);
    let mut broken: Vec<String> = ["--text-body", "--text-code"]
        .into_iter()
        .filter(|name| {
            !tokens.iter().any(|one| {
                one.at_rule == "@media (width < 48rem)"
                    && one.name == *name
                    && one.text.contains(" 1rem/")
            })
        })
        .map(|name| format!("{name} is not 1rem on a narrow screen"))
        .collect();
    let components = declarations(components);
    for control in ["input", "select", "textarea"] {
        let inherits = components
            .iter()
            .any(|one| one.selects(control) && one.name == "font" && one.text == "inherit");
        if !inherits {
            broken.push(format!("{control} does not inherit its font"));
        }
    }
    let text = |one: &&Declaration<'_>| {
        one.name.starts_with("font")
            && selects_a_control(&one.selector)
            && !["var(--text-body)", "var(--text-code)", "inherit"].contains(&one.text.as_str())
    };
    broken.extend(
        components
            .iter()
            .filter(text)
            .map(|one| one.breaks("smaller than 16 px on a phone")),
    );
    broken
}

/// The classes of section 8.2.
fn design_classes(design: &str) -> BTreeSet<&str> {
    let section = design.split("### 8.2 Classes").nth(1).unwrap_or_default();
    let list = section.split("`components.css`").next().unwrap_or_default();
    list.split('`').skip(1).step_by(2).collect()
}

/// Checks that only listed classes are selected and no id.
fn selectors(css: &str, design: &str) -> Vec<String> {
    let classes = design_classes(design);
    let mut broken = Vec::new();
    for one in declarations(css) {
        let nodes = css_nodes(&one.selector);
        let nodes = flat(&nodes);
        for (index, node) in nodes.iter().enumerate() {
            let class = match node.token {
                Token::Delim('.') => nodes.get(index + 1).and_then(|next| next.ident()),
                _ => None,
            };
            let unknown = class
                .is_some_and(|class| class != "htmx-request" && !classes.contains(class.as_str()));
            if unknown || matches!(node.token, Token::IDHash(_) | Token::Hash(_)) {
                broken.push(one.selector.clone());
            }
        }
    }
    broken
}

// ---------------------------------------------------------------------------------------------
// Tests: the real files pass, and a bad input does not

const NOTHING: [String; 0] = [];

#[test]
fn s1_tokens_are_those_of_the_design() {
    let (tokens, design) = (tokens_css(), design());
    assert_eq!(s1(&tokens, &design), NOTHING);
    assert_eq!(s1(&tokens.replace("#F6F6F7", "#F6F6F8"), &design).len(), 1);
    assert_eq!(s1("", "").len(), 1);
}

#[test]
fn s2_components_have_no_colour() {
    assert_eq!(s2(&components_css()), NOTHING);
    for value in [
        "#fff",
        "#1D57B0",
        "rgb(0 0 0)",
        "color-mix(in srgb, currentcolor, transparent)",
        "light-dark(var(--a), var(--b))",
        "red",
        "RebeccaPurple",
        "CanvasText",
        "Window",
        "WindowText",
        "ButtonShadow",
        "Menu",
        "InfoBackground",
        "Background",
        "var(--border-width) solid black",
    ] {
        assert_eq!(s2(&format!(".x {{ border: {value} }}")).len(), 1, "{value}");
    }
    let allowed = ".red { color: currentcolor; white-space: nowrap; fill: transparent; \
                   background-color: inherit; border: 0 solid var(--color-red) }";
    assert_eq!(s2(allowed), NOTHING);
    // The property and not the deprecated colour `Background`.
    let transition = ".x { transition: background-color var(--duration) }";
    assert_eq!(s2(transition), NOTHING);
}

#[test]
fn s3_components_have_no_size() {
    assert_eq!(s3(&components_css()), NOTHING);
    for declaration in [
        "margin: 4px",
        "margin: 1rem",
        "margin: 0px",
        "transition-delay: 0s",
        "width: calc(1px + 2%)",
        "width: min(100%, 20rem)",
        "line-height: 1.5",
        "opacity: 0.5",
        "grid-template-columns: repeat(2, 4px)",
    ] {
        let css = format!(".x {{ {declaration} }}");
        assert_eq!(s3(&css).len(), 1, "{declaration}");
    }
    for condition in [
        "(width < 40rem)",
        "(max-width: 48rem)",
        "print",
        "(width < 48rem) and (height < 48rem)",
    ] {
        let css = format!("@media {condition} {{ .x {{ margin: 0 }} }}");
        assert_eq!(s3(&css).len(), 1, "{condition}");
    }
    let allowed = "@media (width < 48rem) { .x { margin: 0; width: 50%; flex: 0 1 50%; \
                   grid-template-columns: repeat(2, minmax(0, 1fr)); order: 1; \
                   height: calc(2 * var(--space-1)) } }";
    assert_eq!(s3(allowed), NOTHING);
}

#[test]
fn s4_text_layers_and_motion_use_tokens() {
    assert_eq!(s4(&components_css()), NOTHING);
    for declaration in [
        "font-weight: 600",
        "font: 600 var(--text)",
        "font-family: serif",
        "line-height: 0.5",
        "z-index: 1",
        "transition-delay: 1ms",
        "transition: color 120ms var(--easing-state)",
        "transition: color var(--duration-state) ease-out",
        "transition: color var(--duration-state)",
    ] {
        let css = format!(".x {{ {declaration} }}");
        assert_eq!(s4(&css).len(), 1, "{declaration}");
    }
    let allowed = ".x { font: inherit; z-index: var(--a); transition: none; transition-delay: 0 } \
                   .y { transition: color var(--a) var(--b), border-color var(--a) var(--b) }";
    assert_eq!(s4(allowed), NOTHING);
}

#[test]
fn s5_every_property_is_declared_and_used() {
    assert_eq!(s5(&tokens_css(), &components_css()), NOTHING);
    let tokens = ":root { --a: 0 }";
    assert_eq!(s5(tokens, ".x { margin: var(--a) }"), NOTHING);
    for (components, count) in [
        // The first property is then unused as well.
        (".x { margin: var(--b) }", 2),
        (".x { margin: var(--a, 0) }", 2),
        (".x { margin: 0 }", 1),
        (".x { --c: 0; margin: var(--a) }", 1),
    ] {
        assert_eq!(s5(tokens, components).len(), count, "{components}");
    }
}

#[test]
fn s6_neither_file_has_a_forbidden_construct() {
    assert_eq!(s6(&tokens_css()), NOTHING);
    assert_eq!(s6(&components_css()), NOTHING);
    for css in [
        "@import 'x.css';",
        "@font-face { font-family: x }",
        "@keyframes x { from { top: 0 } }",
        "@supports (color: red) { .x { top: 0 } }",
        ".x { background: url(x.png) }",
        ".x { background: url('x.png') }",
        ".x { top: 0 !important }",
        ".x { box-shadow: none }",
        ".x { outline: none }",
        ".x { outline: 0 }",
        ".x { position: fixed }",
        ".x { position: sticky }",
    ] {
        assert_eq!(s6(css).len(), 1, "{css}");
    }
}

#[test]
fn s7_styles_and_scripts_are_in_ui() {
    let paths = files(crate_dir());
    assert!(paths.iter().any(|path| path == "src/ui/htmx.min.js"));
    assert_eq!(s7(&paths), NOTHING);
    for path in [
        "src/site.css",
        "src/app.js",
        "src/ui/extra.js",
        "assets/ui/x.css",
    ] {
        assert_eq!(s7(&[path.to_owned()]), [path]);
    }
}

#[test]
fn s8_pages_write_no_markup() {
    let mut checked = 0;
    for path in files(&crate_dir().join("src")) {
        if path.ends_with(".rs") && !path.starts_with("src/ui/") {
            assert_eq!(s8(&read(&path)), NOTHING, "{path}");
            checked += 1;
        }
    }
    assert!(checked > 0);
    for source in [
        "fn x() { html! { p {} } }",
        "fn x() { maud::html_lazy!(p {}) }",
        "use maud::PreEscaped;",
        "fn x() { Html::from_already_escaped(y) }",
        r#"const X: &str = "<p";"#,
        r#"const X: &str = "a \" </p";"#,
        r#"const X: &str = "<!";"#,
        r###"const X: &str = r#"" <p"#;"###,
        r#"const X: &[u8] = br"<p";"#,
        r#"const Q: char = '"'; const X: &str = "<p";"#,
        r#"const Q: char = '\''; const X: &str = "<p";"#,
        r#"fn x<'a>(y: &'a str) { y == "<p" }"#,
        "#[cfg(test)] mod tests { fn a() {} } fn x() { html! {} }",
        "#[cfg(test)] mod tests; fn x() { html! {} }",
        "use maud::html as h;",
        "use maud::{Html, html as h};",
        "pub use ::maud::{html\n as h};",
        "use maud as m;",
        "use maud::{self as m};",
        "use maud::*;",
    ] {
        assert_eq!(s8(source).len(), 1, "{source}");
    }
    for source in [
        r#"const X: &str = "a < b <";"#,
        "// html! and \"<p\"\nfn x() {}",
        "use maud::Html; fn html() {}",
        "use maud::{Html, Render as R}; use axum::response::html;",
        "/* html! /* nested */ PreEscaped */ fn x() {}",
        "#[cfg(test)]\nmod tests { fn x() { html! {} } const X: &str = \"<p\"; }",
        "#[cfg(test)] fn x() { if a { b(\"}\") } html! {} }",
    ] {
        assert_eq!(s8(source), NOTHING, "{source}");
    }
}

#[test]
fn s9_nothing_widens_the_page() {
    let css = components_css();
    let real = declarations(&css);
    assert_eq!(s9(&real), NOTHING);
    for (selector, name, value) in NEEDED {
        let without: Vec<_> = real
            .iter()
            .filter(|one| !(one.selects(selector) && one.name == name))
            .cloned()
            .collect();
        let missing = format!("{selector} {{ {name}: {value} }} is missing");
        assert!(s9(&without).contains(&missing), "{missing}");
        if !value.is_empty() {
            let changed = format!("{css}\n{selector} {{ {name}: calc({value} + 50%) }}");
            assert_eq!(s9(&declarations(&changed)), [missing]);
        }
    }
}

#[test]
fn s10_components_escape_everything() {
    let paths = files(&crate_dir().join("src/ui"));
    let sources: Vec<_> = paths.iter().filter(|path| path.ends_with(".rs")).collect();
    assert!(sources.len() > 25);
    for path in sources {
        assert_eq!(s10(&read(path)), NOTHING, "{path}");
    }
    assert_eq!(s10("PreEscaped(x)").len(), 1);
    assert_eq!(s10("output.push_already_escaped(x)").len(), 1);
}

#[test]
fn s11_no_control_has_small_text_on_a_phone() {
    let (tokens, components) = (tokens_css(), components_css());
    assert_eq!(s11(&tokens, &components), NOTHING);
    let small = tokens.replace("400 1rem/1.5rem var(--font-sans)", "400 0.875rem/1.5rem x");
    assert_eq!(s11(&small, &components).len(), 1);
    for rule in [
        ".input-lines { font: var(--text-small) }",
        "select.input { font-size: var(--text-small) }",
        ".field .input { font: var(--text-small) }",
        ".filter-form select { font: var(--text-small) }",
        ".field input { font: var(--text-small) }",
        ".field>textarea:focus, .x { font-size: var(--text-small) }",
    ] {
        let css = format!("{components}\n{rule}");
        assert_eq!(s11(&tokens, &css).len(), 1, "{rule}");
    }
    assert_eq!(s11(&tokens, "").len(), 3);
}

#[test]
fn components_select_only_the_listed_classes() {
    let (components, design) = (components_css(), design());
    assert_eq!(selectors(&components, &design), NOTHING);
    for selector in [
        ".card",
        ".field .card",
        "p:not(.card)",
        "#main",
        "main#main",
    ] {
        let css = format!("{selector} {{ margin: 0 }}");
        assert_eq!(selectors(&css, &design).len(), 1, "{selector}");
    }
}

#[test]
fn every_declaration_of_the_components_is_well_formed() {
    let css = components_css();
    let broken: Vec<_> = declarations(&css)
        .iter()
        .filter(|one| one.name.is_empty() || one.value.is_empty())
        .map(|one| one.breaks("no property"))
        .collect();
    assert_eq!(broken, NOTHING);
}

#[test]
fn every_state_of_a_component_has_its_tokens() {
    let css = components_css();
    let rules = declarations(&css);
    for (selector, name, token) in [
        (".button", "background-color", "surface"),
        (".button:hover", "background-color", "subtle"),
        (".button:active", "background-color", "pressed"),
        (".button-primary", "background-color", "accent"),
        (".button-primary:hover", "background-color", "accent-hover"),
        (
            ".button-primary:active",
            "background-color",
            "accent-active",
        ),
        (".button-danger", "background-color", "danger-fill"),
        (
            ".button-danger:hover",
            "background-color",
            "danger-fill-hover",
        ),
        (
            ".button-danger:active",
            "background-color",
            "danger-fill-active",
        ),
        (".button-danger:hover", "border-color", "danger-fill-hover"),
        (
            ".button-danger:active",
            "border-color",
            "danger-fill-active",
        ),
        (".input:hover", "border-color", "text"),
        (".input[aria-invalid=\"true\"]", "border-color", "danger"),
        (".table tbody tr:hover", "background-color", "subtle"),
        (".site-nav a:hover", "background-color", "subtle"),
        (".site-nav a[aria-current]", "background-color", "selected"),
        (".disclosure summary:hover", "color", "link-hover"),
        (":where(a:hover, a:active)", "color", "link-hover"),
    ] {
        let value = format!("var(--color-{token})");
        // `:where()` has a comma of its own.
        let found = rules.iter().any(|one| {
            (one.selects(selector) || one.selector == selector)
                && one.name == name
                && one.text == value
        });
        assert!(found, "{selector} {{ {name}: {value} }}");
    }
}

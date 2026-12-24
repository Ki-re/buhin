//! Data table, DESIGN section 3.11.

use maud::{Html, html};

use super::hidden_text::hidden_text;
use super::text_id;

/// What a column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    /// Text, also the row header.
    Text,
    /// The location, in the parts list.
    Location,
    /// A number, amount or quantity.
    Number,
    /// The links of a row. The last column; its header is hidden.
    Actions,
}

/// The order of a sorted column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// `▲`
    Ascending,
    /// `▼`
    Descending,
}

/// The link of a sortable header.
#[derive(Debug, Clone, Copy)]
pub struct Sort<'a> {
    /// The value of the query parameter `sort`.
    pub column: &'a str,
    /// The address of the next order.
    pub href: &'a str,
    /// The current order, when the table is sorted by this column.
    pub current: Option<Direction>,
    /// Whether htmx replaces the list. Not on a page with an error summary.
    pub htmx: bool,
}

/// A column.
#[derive(Debug, Clone, Copy)]
pub struct Column<'a> {
    /// The text of its header.
    pub header: &'a str,
    /// What it holds.
    pub kind: ColumnKind,
    /// Whether a narrow screen hides it. Only in the parts list.
    pub optional: bool,
    /// The link that sorts by it.
    pub sort: Option<Sort<'a>>,
}

impl Column<'_> {
    fn class(&self) -> Option<String> {
        let kind = match self.kind {
            ColumnKind::Text => None,
            ColumnKind::Location => Some("cell-location"),
            ColumnKind::Number => Some("cell-number"),
            ColumnKind::Actions => Some("cell-actions"),
        };
        let classes: Vec<_> = kind
            .into_iter()
            .chain(self.optional.then_some("cell-optional"))
            .collect();
        (!classes.is_empty()).then(|| classes.join(" "))
    }
}

/// A table with one row of cells per record. The first cell of a row is its header; a cell that
/// is missing stays empty. Without rows, use the empty state instead.
pub fn table(caption: &str, columns: &[Column<'_>], rows: &[Vec<Html>]) -> Html {
    let title = caption.split(',').next().unwrap_or_default();
    let id = text_id(title, "-caption");
    html! {
        div class="table-scroll" role="region" aria-labelledby=(id) tabindex="0" {
            table class="table" {
                caption class="visually-hidden" id=(id) { (caption) }
                thead { tr { @for column in columns { (header(column)) } } }
                tbody {
                    @for row in rows {
                        tr {
                            @for (index, column) in columns.iter().enumerate() {
                                @let cell = html! { @if let Some(cell) = row.get(index) { (cell) } };
                                @if index == 0 {
                                    th scope="row" class=[column.class()] { (cell) }
                                } @else {
                                    td class=[column.class()] { (cell) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn header(column: &Column<'_>) -> Html {
    if column.kind == ColumnKind::Actions {
        return html! { th scope="col" { (hidden_text(column.header)) } };
    }
    let current = column.sort.and_then(|sort| sort.current);
    let aria_sort = current.map(|direction| match direction {
        Direction::Ascending => "ascending",
        Direction::Descending => "descending",
    });
    html! {
        th scope="col" class=[column.class()] aria-sort=[aria_sort] {
            @match &column.sort {
                Some(sort) => (sort_link(column.header, sort)),
                None => (column.header),
            }
        }
    }
}

fn sort_link(text: &str, sort: &Sort<'_>) -> Html {
    let htmx = |value| sort.htmx.then_some(value);
    html! {
        a id={ "sort-" (sort.column) } href=(sort.href) hx-get=[htmx(sort.href)]
            hx-target=[htmx("#list")] hx-select=[htmx("#list")]
            hx-select-oob=[htmx("#list-count:innerHTML")] hx-swap=[htmx("outerHTML")]
            hx-push-url=[htmx("true")] hx-indicator=[htmx("#list-loading")] {
            (text)
            @if let Some(direction) = sort.current {
                " "
                span aria-hidden="true" {
                    @match direction {
                        Direction::Ascending => "▲",
                        Direction::Descending => "▼",
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::link::{link, row_link};
    use crate::ui::testing::{
        HOSTILE, assert_escaped, assert_same, attribute, elements, example, text,
    };
    use crate::ui::{join, recorded_text};

    fn column(header: &str, kind: ColumnKind) -> Column<'_> {
        Column {
            header,
            kind,
            optional: false,
            sort: None,
        }
    }

    fn sorted(current: Option<Direction>, htmx: bool) -> Html {
        let part = Column {
            sort: Some(Sort {
                column: "part",
                href: "/projects/lamp?sort=part&dir=desc",
                current,
                htmx,
            }),
            ..column("Part", ColumnKind::Text)
        };
        table("BOM lines", &[part], &[])
    }

    #[test]
    fn renders_the_example() {
        let part = "0193f1c0-0000-7000-8000-000000000001";
        let name = "10k 0805 1% resistor";
        let columns = [
            Column {
                sort: Some(Sort {
                    column: "part",
                    href: "/projects/lamp?sort=part&dir=desc",
                    current: Some(Direction::Ascending),
                    htmx: true,
                }),
                ..column("Part", ColumnKind::Text)
            },
            column("References", ColumnKind::Text),
            column("Short", ColumnKind::Number),
            column("Actions", ColumnKind::Actions),
        ];
        let row = vec![
            link(&format!("/parts/{part}"), recorded_text::line(name)),
            recorded_text::line("R1, R2"),
            join(&[&"4 pcs"]),
            row_link(&format!("/projects/lamp/bom/{part}"), "Edit", name),
        ];
        assert_same(&table("BOM lines", &columns, &[row]), &example("3.11", 0));
    }

    #[test]
    fn every_kind_has_its_class_in_header_and_cell() {
        let optional = |header, kind| Column {
            optional: true,
            ..column(header, kind)
        };
        let columns = [
            column("Name", ColumnKind::Text),
            column("Location", ColumnKind::Location),
            optional("Category", ColumnKind::Text),
            optional("Best price", ColumnKind::Number),
        ];
        let markup = table("Parts", &columns, &[vec![join(&[&"x"])]]);
        assert_same(
            &markup,
            r#"<div class="table-scroll" role="region" aria-labelledby="parts-caption" tabindex="0">
            <table class="table"><caption class="visually-hidden" id="parts-caption">Parts</caption>
            <thead><tr>
                <th scope="col">Name</th>
                <th scope="col" class="cell-location">Location</th>
                <th scope="col" class="cell-optional">Category</th>
                <th scope="col" class="cell-number cell-optional">Best price</th>
            </tr></thead>
            <tbody><tr>
                <th scope="row">x</th>
                <td class="cell-location"></td>
                <td class="cell-optional"></td>
                <td class="cell-number cell-optional"></td>
            </tr></tbody></table></div>"#,
        );
    }

    #[test]
    fn marks_the_sorted_column_only() {
        for (direction, name, arrow) in [
            (Direction::Ascending, "ascending", "▲"),
            (Direction::Descending, "descending", "▼"),
        ] {
            let markup = sorted(Some(direction), true);
            assert_eq!(attribute(&markup, "th", "aria-sort").unwrap(), name);
            assert_eq!(text(&markup, "#sort-part > [aria-hidden=true]"), arrow);
        }
        let markup = sorted(None, true);
        assert_eq!(attribute(&markup, "th", "aria-sort"), None);
        assert_eq!(text(&markup, "#sort-part"), "Part");
    }

    #[test]
    fn without_htmx_a_sort_is_a_plain_link() {
        assert_same(
            &sort_link(
                "Part",
                &Sort {
                    column: "part",
                    href: "/x",
                    current: None,
                    htmx: false,
                },
            ),
            r#"<a id="sort-part" href="/x">Part</a>"#,
        );
        assert_eq!(elements(&sorted(None, true), "a[hx-get]"), 1);
    }

    #[test]
    fn the_id_of_a_caption_ends_at_the_first_comma() {
        let markup = table("Stock movements, newest first", &[], &[]);
        assert_eq!(text(&markup, "caption"), "Stock movements, newest first");
        for (selector, name) in [("caption", "id"), ("[role=region]", "aria-labelledby")] {
            assert_eq!(
                attribute(&markup, selector, name).unwrap(),
                "stock-movements-caption"
            );
        }
    }

    #[test]
    fn escapes_every_text() {
        let sort = Sort {
            column: HOSTILE,
            href: HOSTILE,
            current: None,
            htmx: true,
        };
        let columns = [
            Column {
                sort: Some(sort),
                ..column(HOSTILE, ColumnKind::Text)
            },
            column(HOSTILE, ColumnKind::Number),
            column(HOSTILE, ColumnKind::Actions),
        ];
        let row = vec![join(&[&HOSTILE]), join(&[&HOSTILE])];
        // The caption, three headers, the id and two addresses of the sort link, two cells.
        assert_escaped(&table(HOSTILE, &columns, &[row]), 9);
    }
}

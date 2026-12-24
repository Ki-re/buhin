//! Filter form, DESIGN section 3.10.

use maud::{Html, html};

use super::form::{Prefix, hidden};
use super::link::link;
use super::list::loading;

/// A form that changes what a list shows.
#[derive(Debug, Clone)]
pub struct FilterForm<'a> {
    /// The address of the list.
    pub action: &'a str,
    /// Values without a control, such as the current `sort` and `dir`.
    pub hidden: &'a [(&'a str, &'a str)],
    /// The description list of the values that cannot be edited.
    pub values: Option<Html>,
    /// The fields that are always visible.
    pub fields: &'a [Html],
    /// The disclosure with the rarely used fields. It follows the action row.
    pub disclosure: Option<Html>,
    /// Whether it has a search field.
    pub search: bool,
    /// The address without a filter, when one is active.
    pub clear: Option<&'a str>,
    /// Whether htmx replaces the list. Not on a page with an error summary or without a list.
    pub htmx: bool,
}

/// The filter form. Its fields have [`Prefix::Filter`].
pub fn filter_form(form: &FilterForm<'_>) -> Html {
    let htmx = |value| form.htmx.then_some(value);
    html! {
        form class="filter-form" id=(Prefix::Filter.control_id("form")) method="get"
            action=(form.action) hx-get=[htmx(form.action)] hx-target=[htmx("#list")]
            hx-select=[htmx("#list")] hx-select-oob=[htmx("#list-count:innerHTML")]
            hx-swap=[htmx("outerHTML")] hx-push-url=[htmx("true")]
            hx-indicator=[htmx("#list-loading")] {
            @for (name, value) in form.hidden { (hidden(name, value)) }
            @if let Some(values) = &form.values { (values) }
            @for field in form.fields { (field) }
            div class="actions" {
                button class="button" id="filter-submit" type="submit" {
                    @if form.search { "Search" } @else { "Apply" }
                }
                @if let Some(href) = form.clear { (link(href, html! { "Clear filters" })) }
                @if form.htmx { (loading()) }
            }
            @if let Some(disclosure) = &form.disclosure { (disclosure) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::controls::{Choice, Control};
    use crate::ui::description_list::description_list;
    use crate::ui::disclosure::disclosure;
    use crate::ui::form::{Field, field};
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, elements, example, text};
    use crate::ui::{join, recorded_text};

    const BARE: FilterForm<'_> = FilterForm {
        action: "/stock",
        hidden: &[],
        values: None,
        fields: &[],
        disclosure: None,
        search: false,
        clear: None,
        htmx: false,
    };

    #[test]
    fn renders_the_example() {
        let search = field(&Field {
            prefix: Prefix::Filter,
            name: "query",
            label: "Search",
            required: false,
            hint: None,
            stored: None,
            error: None,
            control: Control::Search { value: "10k 0805" },
        });
        let category = field(&Field {
            prefix: Prefix::Filter,
            name: "category",
            label: "Category",
            required: false,
            hint: None,
            stored: None,
            error: None,
            control: Control::Select {
                options: &[
                    Choice {
                        value: "",
                        text: "Any category",
                        recorded: false,
                    },
                    Choice {
                        value: "resistor",
                        text: "resistor",
                        recorded: false,
                    },
                ],
                selected: "",
            },
        });
        let form = filter_form(&FilterForm {
            action: "/parts",
            fields: &[search, category],
            search: true,
            clear: Some("/parts"),
            htmx: true,
            ..BARE
        });
        assert_same(&form, &example("3.10", 0));
    }

    #[test]
    fn renders_the_example_with_a_value_that_cannot_be_edited() {
        let part = "0193f1c0-0000-7000-8000-000000000001";
        let name = recorded_text::line("10k 0805 1% resistor");
        let form = filter_form(&FilterForm {
            hidden: &[("part", part)],
            values: Some(description_list(&[(
                join(&[&"Part"]),
                link(&format!("/parts/{part}"), name),
            )])),
            ..BARE
        });
        assert_same(&form, &example("3.7", 1));
    }

    #[test]
    fn the_disclosure_follows_the_action_row() {
        let form = filter_form(&FilterForm {
            fields: &[html! { div class="field" {} }],
            disclosure: Some(disclosure("More filters (none active)", false, &[])),
            ..BARE
        });
        let order = ".filter-form > .field + .actions + .disclosure:last-child";
        assert_eq!(elements(&form, order), 1);
    }

    #[test]
    fn without_htmx_it_is_a_plain_form() {
        let form = filter_form(&BARE);
        assert!(!form.clone().into_string().contains("hx-"));
        assert_eq!(elements(&form, "#list-loading, a"), 0);
        assert_eq!(text(&form, "#filter-submit"), "Apply");
    }

    #[test]
    fn escapes_every_text() {
        let form = filter_form(&FilterForm {
            action: HOSTILE,
            hidden: &[(HOSTILE, HOSTILE)],
            clear: Some(HOSTILE),
            htmx: true,
            ..BARE
        });
        assert_escaped(&form, 5);
    }
}

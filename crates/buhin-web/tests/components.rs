//! Every component of `ui/`, with the example data of DESIGN section 3 inside the shell, passes
//! the checker of rendered pages.
#![cfg(test)]

mod support;

use buhin_core::model::{Attachment, AttachmentKind};
use buhin_web::ui::alert::{Alert, alert};
use buhin_web::ui::attachment_list::attachment_list;
use buhin_web::ui::badge::{Badge, badge};
use buhin_web::ui::breadcrumbs::breadcrumbs;
use buhin_web::ui::button::{
    Variant, actions, button, button_to, download_button, link_button, link_button_small,
};
use buhin_web::ui::code::{code, code_block};
use buhin_web::ui::confirmation::{Confirmation, confirmation};
use buhin_web::ui::controls::{Checkbox, Choice, Control, Radios, checkbox, radios};
use buhin_web::ui::description_list::description_list;
use buhin_web::ui::disclosure::disclosure;
use buhin_web::ui::empty_state::empty_state;
use buhin_web::ui::filter_form::{FilterForm, filter_form};
use buhin_web::ui::form::{
    ButtonForm, Field, Form, Prefix, Submit, button_form, field, field_group, form,
};
use buhin_web::ui::hidden_text::hidden_text;
use buhin_web::ui::layout::{split, stack};
use buhin_web::ui::link::{download_link, external_link, link};
use buhin_web::ui::list::list;
use buhin_web::ui::page_header::{PageHeader, page_header};
use buhin_web::ui::pagination::{Pagination, pagination};
use buhin_web::ui::panel::panel;
use buhin_web::ui::sentence::sentence;
use buhin_web::ui::shell::{Frame, NavEntry, Shell, shell};
use buhin_web::ui::stats::{Stat, stats};
use buhin_web::ui::table::{Column, ColumnKind, Direction, Sort, table};
use buhin_web::ui::time::{date, date_time};
use buhin_web::ui::{join, recorded_text};
use maud::Html;
use support::check::{Page, assert_page_ok};

const PART: &str = "/parts/0193f1c0-0000-7000-8000-000000000001";
const PART_ID: &str = "0193f1c0-0000-7000-8000-000000000001";
const NAME: &str = "10k 0805 1% resistor";

fn header(title: &str, badges: &[Html], count: Option<&str>) -> Html {
    page_header(&PageHeader {
        title: join(&[&title]),
        badges,
        list_count: count,
        actions: &[],
    })
}

fn shown(title: &str, error: bool, blocks: &[Html]) -> String {
    let frame = Shell {
        title,
        error,
        frame: Frame::Site(Some(NavEntry::Parts)),
    };
    shell(&frame, blocks).into_string()
}

/// Checks a page with a header and this content.
#[track_caller]
fn check(url: &str, content: &[Html]) {
    let blocks = [&[header("Example", &[], Some("128 parts"))], content].concat();
    assert_page_ok(&Page::new(url, &shown("Example", false, &blocks)));
}

/// The same with an error summary that links to this control.
#[track_caller]
fn check_error(url: &str, control: &str, content: &[Html]) {
    let item = link(&format!("#{control}"), join(&[&"Field: it is wrong."]));
    let summary = alert(Alert::Error, join(&[&"the part was not saved."]), &[item]);
    let blocks = [&[summary, header("Example", &[], None)], content].concat();
    assert_page_ok(&Page::new(url, &shown("Example", true, &blocks)));
}

fn text(value: &str) -> Control<'_> {
    Control::Text {
        value,
        suggestions: &[],
    }
}

fn plain<'a>(prefix: Prefix, name: &'a str, label: &'a str, control: Control<'a>) -> Field<'a> {
    Field {
        prefix,
        name,
        label,
        required: false,
        hint: None,
        stored: None,
        error: None,
        control,
    }
}

const POST: Submit<'_> = Submit::Post {
    csrf: "example",
    idempotency_key: Some("example"),
};

fn form_of(prefix: Prefix, action: &str, submit: Submit<'_>, fields: &[Html]) -> Html {
    form(&Form {
        prefix,
        action,
        submit,
        hidden: &[],
        values: None,
        fields,
        actions: &[
            button("Save part", Variant::Primary),
            link_button("Cancel", "/parts", Variant::Secondary),
        ],
    })
}

#[test]
fn the_frame_of_a_page() {
    let badges = [
        Badge::OutOfStock,
        Badge::Short,
        Badge::NoPrice,
        Badge::Archived,
        Badge::Retired,
        Badge::Category("resistor"),
    ];
    let page = page_header(&PageHeader {
        title: recorded_text::line(NAME),
        badges: &badges.map(badge),
        list_count: Some("128 parts"),
        actions: &[link_button("Add part", "/parts/new", Variant::Primary)],
    });
    let trail = breadcrumbs(
        &[
            ("/parts", join(&[&"Parts"])),
            (PART, recorded_text::line(NAME)),
        ],
        join(&[&"Edit part"]),
    );
    let page = shown(NAME, false, &[trail, page]);
    assert_page_ok(&Page::new("/parts", &page));
    for kind in [Alert::Warning, Alert::Success, Alert::Info] {
        let warnings = alert(kind, join(&[&"check these points."]), &[join(&[&"One."])]);
        let page = shown("Parts", false, &[warnings, header("Parts", &[], None)]);
        assert_page_ok(&Page::new("/parts", &page));
    }
}

#[test]
fn text_components() {
    let external = external_link("https://example.com/item/C17414", join(&[&"C17414"]));
    check(
        "/parts",
        &[
            sentence(join(&[&"250 pcs in ", &recorded_text::line("Drawer A3")])),
            sentence(join(&[&link("/projects/lamp", join(&[&"Desk lamp"]))])),
            sentence(external.unwrap()),
            sentence(download_link("/sharing/export", join(&[&"parts.buhin"]))),
            recorded_text::block("First line of the notes.\nSecond line."),
            description_list(&[
                (join(&[&"Package"]), recorded_text::line("0805")),
                (code("resistance"), join(&[&"10 kΩ"])),
            ]),
            panel("Extra data", &[], &[code_block("{\n  \"reel\": 7\n}")]),
            empty_state(&[
                join(&[&"No part matches “10k 0805”."]),
                join(&[&link("/parts", join(&[&"Clear the filters"])), &"."]),
            ]),
            stats(&[
                Stat {
                    term: "Parts",
                    count: 128,
                    href: "/parts",
                },
                Stat {
                    term: "Out of stock",
                    count: 9,
                    href: "/parts?in_stock=false",
                },
            ]),
            actions(&[
                link_button_small(
                    join(&[&"Edit", &hidden_text(" 10k resistor")]),
                    "/parts/new",
                ),
                download_button("Download .buhin file", &format!("{PART}/package")),
            ]),
        ],
    );
}

#[test]
fn layout_components() {
    let at = "2026-12-24T10:00:00.000Z".parse().unwrap();
    let main = panel(
        "Stock",
        &[link_button_small(join(&[&"Add offer"]), "/parts/new")],
        &[sentence(date(at))],
    );
    let aside = panel("Files", &[], &[sentence(date_time(at))]);
    check("/parts", &[split(&[main], &[aside])]);
    check("/parts", &[stack(&[sentence(join(&[&"One block."]))])]);
}

fn sorted(htmx: bool) -> Html {
    let column = |header, kind| Column {
        header,
        kind,
        optional: false,
        sort: None,
    };
    let columns = [
        Column {
            sort: Some(Sort {
                column: "part",
                href: "/projects/lamp?sort=part&dir=desc",
                current: Some(Direction::Ascending),
                htmx,
            }),
            ..column("Part", ColumnKind::Text)
        },
        column("Short", ColumnKind::Number),
        column("Actions", ColumnKind::Actions),
    ];
    let row = vec![
        link(PART, recorded_text::line(NAME)),
        join(&[&"4 pcs"]),
        buhin_web::ui::link::row_link(&format!("/projects/lamp/bom/{PART_ID}"), "Edit", NAME),
    ];
    table("BOM lines", &columns, &[row])
}

fn filter(htmx: bool, error: Option<Html>) -> Html {
    let query = Control::Search { value: "10k 0805" };
    let search = field(&plain(Prefix::Filter, "query", "Search", query));
    let options = [("", "Any category"), ("resistor", "resistor")].map(|(value, text)| Choice {
        value,
        text,
        recorded: false,
    });
    let category = Control::Select {
        options: &options,
        selected: "resistor",
    };
    let category = field(&plain(Prefix::Filter, "category", "Category", category));
    let from = field(&Field {
        error,
        ..plain(Prefix::Filter, "min", "From", text("4k7"))
    });
    filter_form(&FilterForm {
        action: "/parts",
        hidden: &[],
        values: None,
        fields: &[search, category],
        disclosure: Some(disclosure("More filters (1 active)", true, &[from])),
        search: true,
        clear: Some("/parts"),
        htmx,
    })
}

#[test]
fn a_list_with_and_without_htmx() {
    let columns = [ColumnKind::Text, ColumnKind::Location].map(|kind| Column {
        header: "Name",
        kind,
        optional: false,
        sort: None,
    });
    let optional = Column {
        header: "Category",
        optional: true,
        ..columns[0]
    };
    let columns = [columns[0], columns[1], optional];
    let parts = table("Parts", &columns, &[vec![recorded_text::line(NAME)]]);
    let pages = pagination(&Pagination {
        first: 51,
        last: 100,
        total: 128,
        previous: Some("/parts?query=10k&page=1"),
        next: Some("/parts?query=10k&page=3"),
    });
    check("/parts", &[list(&[filter(true, None), parts, pages])]);
    let builds = Control::Number {
        value: "1",
        whole: true,
    };
    let builds = filter_form(&FilterForm {
        action: "/projects/lamp",
        hidden: &[("sort", "part")],
        values: None,
        fields: &[field(&plain(Prefix::Filter, "builds", "Builds", builds))],
        disclosure: None,
        search: false,
        clear: None,
        htmx: true,
    });
    check("/projects/lamp", &[list(&[builds, sorted(true)])]);
    // A page with an error summary has no htmx.
    let error = Some(join(&[&"it is wrong."]));
    check_error("/parts", "filter-min", &[list(&[filter(false, error)])]);
    let page = shown("Lamp", false, &[header("Lamp", &[], None), sorted(false)]);
    assert_page_ok(&Page::new("/projects/lamp", &page));
}

#[test]
fn a_filter_with_a_value_that_cannot_be_edited() {
    let name = link(PART, recorded_text::line(NAME));
    let form = filter_form(&FilterForm {
        action: "/stock",
        hidden: &[("part", PART_ID)],
        values: Some(description_list(&[(join(&[&"Part"]), name)])),
        fields: &[],
        disclosure: None,
        search: false,
        clear: None,
        htmx: true,
    });
    check(&format!("/stock?part={PART_ID}"), &[list(&[form])]);
}

#[test]
fn a_form_with_every_control() {
    let error = || Some(join(&[&"it is wrong."]));
    let options = [
        Choice {
            value: "",
            text: "Choose a category",
            recorded: false,
        },
        Choice {
            value: "resistor",
            text: "resistor",
            recorded: true,
        },
    ];
    let fields = |name_error, checkbox_error| {
        let name = field(&Field {
            required: true,
            hint: Some(join(&[&"What you would search for."])),
            stored: Some("Resistor"),
            error: name_error,
            ..plain(Prefix::Part, "name", "Name", text(""))
        });
        let known = Control::Text {
            value: "",
            suggestions: &["Drawer A3"],
        };
        let category = Control::Select {
            options: &options,
            selected: "resistor",
        };
        let length = Control::Number {
            value: "2.0",
            whole: false,
        };
        let length = plain(Prefix::Part, "dimensions-length_mm", "Length in mm", length);
        let params = Control::Lines {
            value: "resistance: 10 kΩ\ntolerance: 1 %",
        };
        vec![
            name,
            field(&plain(Prefix::Part, "location", "Location", known)),
            field(&plain(Prefix::Part, "category", "Category", category)),
            field_group("Dimensions", &[field(&length)]),
            field(&plain(Prefix::Part, "params", "Parameters", params)),
            field(&plain(
                Prefix::Part,
                "notes",
                "Notes",
                Control::Textarea { value: "a\nb" },
            )),
            checkbox(&Checkbox {
                prefix: Prefix::Part,
                name: "allow_duplicate",
                value: "true",
                label: "This is a different component. Save it anyway.",
                checked: false,
                error: checkbox_error,
            }),
        ]
    };
    let empty = form_of(Prefix::Part, "/parts", POST, &fields(None, None));
    check("/parts/new", &[empty]);
    let name = form_of(Prefix::Part, "/parts", POST, &fields(error(), None));
    check_error("/parts", "part-name", &[name]);
    let duplicate = form_of(Prefix::Part, "/parts", POST, &fields(None, error()));
    check_error("/parts", "part-allow_duplicate", &[duplicate]);

    let url = field(&plain(
        Prefix::Offer,
        "url",
        "Listing URL",
        Control::Url { value: "" },
    ));
    let offers = format!("{PART}/offers");
    let offer = form_of(Prefix::Offer, &offers, POST, &[url]);
    check(&format!("{offers}/new"), &[offer]);
}

#[test]
fn forms_with_a_file() {
    let import = |error: Option<Html>| {
        let conflict = radios(&Radios {
            prefix: Prefix::Import,
            name: "on_conflict",
            legend: "Parts that already exist",
            options: &[
                ("skip", "Keep my version"),
                ("replace", "Replace the description."),
            ],
            selected: "skip",
            error,
        });
        let file = field(&Field {
            required: true,
            hint: Some(join(&[&"At most 256 MiB."])),
            ..plain(
                Prefix::Import,
                "file",
                "File",
                Control::File {
                    accept: Some(".buhin"),
                },
            )
        });
        form(&Form {
            prefix: Prefix::Import,
            action: "/sharing/import",
            submit: Submit::Upload { csrf: "example" },
            hidden: &[],
            values: None,
            fields: &[conflict, file],
            actions: &[
                button("Import file", Variant::Primary),
                button_to("Check file", "/sharing/check"),
            ],
        })
    };
    let panel = |error| panel("Import a .buhin file", &[], &[import(error)]);
    check("/sharing", &[panel(None)]);
    let error = Some(join(&[&"this value is not one of the options."]));
    check_error(
        "/sharing/import",
        "import-on_conflict-skip",
        &[panel(error)],
    );
}

#[test]
fn a_form_that_only_reads() {
    let all = radios(&Radios {
        prefix: Prefix::Export,
        name: "parts",
        legend: "Parts to export",
        options: &[("all", "All parts"), ("project", "The parts of a project")],
        selected: "all",
        error: None,
    });
    let export = form_of(Prefix::Export, "/sharing/export", Submit::Get, &[all]);
    check("/sharing", &[export]);
}

#[test]
fn confirmation_and_restore() {
    let archive = format!("{PART}/archive");
    let content = confirmation(&Confirmation {
        sentence: join(&[&"It disappears from searches."]),
        action: &archive,
        csrf: "example",
        idempotency_key: "example",
        text: "Archive part",
        cancel: PART,
    });
    let page = shown("Archive", false, &[header("Archive?", &[], None), content]);
    assert_page_ok(&Page {
        confirmation: true,
        ..Page::new(&archive, &page)
    });
    let restore = button_form(&ButtonForm {
        action: &format!("{PART}/restore"),
        csrf: "example",
        idempotency_key: "example",
        text: "Restore part",
    });
    let header = header("Resistor", &[badge(Badge::Archived)], None);
    let page = shown("Resistor", false, &[header, actions(&[restore])]);
    assert_page_ok(&Page {
        archived: true,
        ..Page::new(PART, &page)
    });
}

#[test]
fn files_of_a_part() {
    let file = Attachment {
        id: "0193f1c3-0000-7000-8000-000000000001".parse().unwrap(),
        kind: AttachmentKind::Image,
        filename: "reel-label.png".to_owned(),
        media_type: "image/png".to_owned(),
        size: 18_200,
        sha256: "0".repeat(64),
        notes: "Front".to_owned(),
        created_at: "2026-12-24T10:00:00.000Z".parse().unwrap(),
    };
    let files = attachment_list(PART, &[file], true);
    check(PART, &[panel("Files", &[], &[files])]);
}

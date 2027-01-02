//! The list region of the project page: the costed BOM with its filter, totals and downloads
//! (DESIGN section 4.7).

use std::cmp::Reverse;
use std::collections::BTreeMap;

use buhin_core::bom::{CostedBom, CostedLine};
use buhin_core::model::Project;
use buhin_core::money::{Currency, Money};
use buhin_core::normalize::name_key;
use buhin_core::ops::bom::{BomExport, BomExportInput, BomFormat, BomGet, BomGetInput};
use buhin_core::{Error, ErrorCode};
use maud::Html;

use super::project;
use super::projects::{Page, address, column, currency, filter_problem, is_archived, keep};
use crate::download::download;
use crate::format::{amounts, counted, money, parse_whole, quantity, supplier_text};
use crate::page::{Failure, PageRequest, Values, href};
use crate::problem::{ControlPlace, Problem};
use crate::ui::badge::{Badge, badge};
use crate::ui::button::{actions, download_button};
use crate::ui::controls::Control;
use crate::ui::description_list::description_list;
use crate::ui::empty_state::empty_state;
use crate::ui::filter_form::{FilterForm, filter_form};
use crate::ui::form::{Field, Prefix, field};
use crate::ui::link::{link, row_link};
use crate::ui::list::list;
use crate::ui::sentence::sentence;
use crate::ui::table::{Column, ColumnKind, Direction, Sort, table};
use crate::ui::{join, recorded_text};

const CONTROLS: &[ControlPlace<'_>] = &[
    ControlPlace::new(Prefix::Filter, "builds", "Builds"),
    ControlPlace::new(Prefix::Filter, "currency", "Currency"),
];

/// How the address asks to see the BOM.
pub(super) struct View {
    builds: String,
    currency: String,
    sort: Option<(SortColumn, Direction)>,
}

impl View {
    fn of(query: &Values) -> Self {
        let direction = match query.get("dir") {
            "desc" => Direction::Descending,
            _ => Direction::Ascending,
        };
        let text = |name| query.optional(name).unwrap_or_default().to_owned();
        Self {
            builds: text("builds"),
            currency: text("currency"),
            sort: SortColumn::from_name(query.get("sort")).map(|column| (column, direction)),
        }
    }

    /// An address with these filters.
    fn href(&self, path: &str, more: &[(&str, &str)]) -> String {
        let filters = [
            ("builds", self.builds.as_str()),
            ("currency", &self.currency),
        ];
        href(path, &[&filters, more].concat())
    }

    /// The order of a column, when the table is sorted by it.
    fn current(&self, column: SortColumn) -> Option<Direction> {
        let (_, direction) = self.sort.filter(|(sorted, _)| *sorted == column)?;
        Some(direction)
    }

    /// The address that sorts by a column, or turns its order round.
    fn sort_href(&self, project: &Project, column: SortColumn) -> String {
        let next = match self.current(column) {
            Some(Direction::Ascending) => "desc",
            _ => "asc",
        };
        let sort = [("sort", column.name()), ("dir", next)];
        self.href(&address(project), &sort)
    }
}

/// The builds and the currency to cost a BOM with, or all that is wrong with them.
fn costing(query: &Values) -> Result<(i64, Option<Currency>), Vec<Error>> {
    let builds = match query.optional("builds") {
        None => Ok(1),
        Some(text) => parse_whole("builds", text),
    };
    let mut errors = Vec::new();
    let builds = keep(builds, &mut errors);
    let currency = keep(currency(query), &mut errors);
    builds.zip(currency).ok_or(errors)
}

/// Reads the BOM as the query asks for it. `more` is another thing that is wrong with the
/// address.
pub(super) fn read(
    request: &PageRequest,
    query: &Values,
    more: Option<Error>,
) -> Result<(View, Result<CostedBom, Problem>), Failure> {
    let found = match (costing(query), more) {
        (Ok((builds, currency)), None) => request
            .run::<BomGet>(BomGetInput {
                project: request.param("slug").to_owned(),
                builds,
                currency,
            })
            .map_err(Failure::Op),
        (costing, more) => {
            let errors = costing.err().into_iter().flatten().chain(more);
            Err(Failure::Invalid(errors.collect()))
        }
    };
    let bom = match found {
        Ok(reply) => Ok(reply.output.bom),
        Err(failure) => {
            let problem = filter_problem(request, failure, "the BOM is not shown", CONTROLS)?;
            Err(problem)
        }
    };
    Ok((View::of(query), bom))
}

/// `12 lines, 2 short, 1 without a price`
pub(super) fn status_line(bom: &CostedBom) -> String {
    let mut line = counted(bom.lines.len() as u64, "line", "lines");
    if bom.short_lines > 0 {
        line += &format!(", {} short", bom.short_lines);
    }
    if bom.unpriced_lines > 0 {
        line += &format!(", {} without a price", bom.unpriced_lines);
    }
    line
}

/// The content of the panel. Without a BOM, because its filter is wrong, only the filter form.
pub(super) fn region(
    project: &Project,
    view: &View,
    bom: Result<&CostedBom, &Problem>,
    htmx: bool,
) -> Html {
    if bom.is_ok_and(|bom| bom.lines.is_empty()) {
        let add = format!("{}/bom/new", address(project));
        let mut sentences = vec![join(&[&"This project has no parts yet."])];
        if !is_archived(project) {
            sentences.push(join(&[&link(&add, join(&[&"Add a BOM line"])), &"."]));
        }
        return list(&[empty_state(&sentences)]);
    }
    let mut blocks = vec![filter(project, view, bom.err(), htmx)];
    if let Ok(bom) = bom {
        blocks.extend(totals(bom));
        blocks.extend(
            bom.warnings
                .iter()
                .map(|warning| sentence(join(&[&"Warning: ", &recorded_text::line(warning)]))),
        );
        blocks.push(lines(project, view, bom, htmx));
        blocks.push(downloads(project, view));
    }
    list(&blocks)
}

fn filter(project: &Project, view: &View, problem: Option<&Problem>, htmx: bool) -> Html {
    let builds = if view.builds.is_empty() {
        "1"
    } else {
        &view.builds
    };
    let fields: Vec<_> = CONTROLS
        .iter()
        .map(|place| {
            field(&Field {
                prefix: place.prefix,
                name: place.name,
                label: place.label,
                required: false,
                hint: None,
                stored: None,
                error: problem.and_then(|problem| problem.error(place.name)),
                control: match place.name {
                    "builds" => Control::Number {
                        value: builds,
                        whole: true,
                    },
                    _ => Control::Text {
                        value: &view.currency,
                        suggestions: &[],
                    },
                },
            })
        })
        .collect();
    let sort = view.sort.map(|(column, direction)| {
        let direction = match direction {
            Direction::Ascending => "asc",
            Direction::Descending => "desc",
        };
        [("sort", column.name()), ("dir", direction)]
    });
    let page = address(project);
    let is_set = !(view.builds.is_empty() && view.currency.is_empty());
    filter_form(&FilterForm {
        action: &page,
        hidden: sort.as_ref().map_or(&[], |sort| sort.as_slice()),
        values: None,
        fields: &fields,
        disclosure: None,
        search: false,
        clear: is_set.then_some(page.as_str()),
        htmx,
    })
}

fn totals(bom: &CostedBom) -> Option<Html> {
    let text = |sums: &BTreeMap<Currency, Money>| {
        let sums: Vec<_> = sums
            .iter()
            .map(|(code, sum)| (*sum, code.clone()))
            .collect();
        amounts(&sums)
    };
    let totals = [
        ("Parts cost", text(&bom.material_cost)),
        ("To buy", text(&bom.buy_cost)),
    ];
    let items: Vec<_> = totals
        .into_iter()
        .filter(|(_, sums)| !sums.is_empty())
        .map(|(name, sums)| (join(&[&name]), join(&[&sums])))
        .collect();
    (!items.is_empty()).then(|| description_list(&items))
}

fn lines(project: &Project, view: &View, bom: &CostedBom, htmx: bool) -> Html {
    let sorted = SortColumn::ALL.map(|column| (column, view.sort_href(project, column)));
    let sortable = |header, kind, by: SortColumn| {
        let href = sorted.iter().find(|(column, _)| *column == by);
        Column {
            sort: href.map(|(column, href)| Sort {
                column: column.name(),
                href,
                current: view.current(by),
                htmx,
            }),
            ..column(header, kind)
        }
    };
    let columns = [
        sortable("Part", ColumnKind::Text, SortColumn::Part),
        sortable("Required", ColumnKind::Number, SortColumn::Required),
        sortable("On hand", ColumnKind::Number, SortColumn::OnHand),
        sortable("Short", ColumnKind::Number, SortColumn::Short),
        column("References", ColumnKind::Text),
        sortable("Allocated", ColumnKind::Number, SortColumn::Allocated),
        column("Offer", ColumnKind::Text),
        column("Unit price", ColumnKind::Number),
        column("Line cost", ColumnKind::Number),
        column("Buy", ColumnKind::Number),
        column("Buy cost", ColumnKind::Number),
        column("Actions", ColumnKind::Actions),
    ];
    let mut lines: Vec<_> = bom.lines.iter().collect();
    if let Some((column, direction)) = view.sort {
        sort(&mut lines, column, direction);
    }
    let action = if is_archived(project) { "View" } else { "Edit" };
    let rows: Vec<_> = lines
        .into_iter()
        .map(|line| {
            let page = format!("{}/bom/{}", address(project), line.part_id);
            let figures = Figures::of(line);
            vec![
                part_link(line),
                join(&[&quantity(line.required, &line.stock_unit)]),
                figures.on_hand,
                figures.short,
                recorded_text::line(&line.refs),
                figures.allocated,
                selected_offer(line),
                figures.unit_price,
                figures.line_cost,
                figures.buy,
                figures.buy_cost,
                row_link(&page, action, &line.name),
            ]
        })
        .collect();
    table("BOM lines", &columns, &rows)
}

/// The name of the part as a link to its page.
pub(super) fn part_link(line: &CostedLine) -> Html {
    let href = format!("/parts/{}", line.part_id);
    link(&href, recorded_text::line(&line.name))
}

/// The offer that a line names, which is empty when its part has none in use.
pub(super) fn selected_offer(line: &CostedLine) -> Html {
    let Some(supplier) = &line.supplier else {
        return join(&[]);
    };
    let offer = supplier_text(supplier, line.sku.as_deref(), line.url.as_deref());
    let is_pinned = line.pinned_offer_id == line.offer_id;
    let pinned = if is_pinned { " (pinned)" } else { "" };
    join(&[&recorded_text::line(&offer), &pinned])
}

/// The cells of a line that its own page shows too. What does not apply is empty.
pub(super) struct Figures {
    pub(super) on_hand: Html,
    pub(super) short: Html,
    pub(super) allocated: Html,
    pub(super) unit_price: Html,
    pub(super) line_cost: Html,
    pub(super) buy: Html,
    pub(super) buy_cost: Html,
}

impl Figures {
    pub(super) fn of(line: &CostedLine) -> Self {
        let stock = |number| join(&[&quantity(number, &line.stock_unit)]);
        let amount = |amount: Option<Money>| match amount.zip(line.currency.as_ref()) {
            Some((amount, currency)) => join(&[&money(amount, currency)]),
            None => join(&[]),
        };
        let buys = line.buy_qty > 0;
        Self {
            on_hand: stock(line.on_hand),
            short: match line.shortage {
                0 => join(&[]),
                short => join(&[&stock(short), &" ", &badge(Badge::Short)]),
            },
            allocated: stock(line.allocated),
            unit_price: match line.unpriced {
                true => badge(Badge::NoPrice),
                false => amount(line.unit_price),
            },
            line_cost: amount(line.line_cost),
            buy: if buys { stock(line.buy_qty) } else { join(&[]) },
            buy_cost: amount(line.buy_cost.filter(|_| buys)),
        }
    }
}

fn downloads(project: &Project, view: &View) -> Html {
    let path = format!("{}/bom/export", address(project));
    let button = |text, format: BomFormat| {
        download_button(text, &view.href(&path, &[("format", format.as_str())]))
    };
    actions(&[
        button("Download CSV", BomFormat::Csv),
        button("Download Markdown", BomFormat::Markdown),
        button("Download JSON", BomFormat::Json),
    ])
}

/// The download of the BOM. The page of the project says why there is none.
pub(super) fn export(request: &PageRequest) -> Page {
    let query = request.query();
    let format = BomFormat::from_name(query.get("format")).ok_or_else(|| {
        let message = "the format must be csv, markdown or json.";
        Error::invalid_input("format", message)
    });
    let (format, (builds, currency)) = match (format, costing(query)) {
        (Ok(format), Ok(costing)) => (format, costing),
        (format, _) => return project::export_page(request, format.err()),
    };
    let input = BomExportInput {
        project: request.param("slug").to_owned(),
        format,
        builds,
        currency,
    };
    match request.run::<BomExport>(input) {
        Ok(reply) => {
            let file = reply.output;
            Ok(download(file.content, &file.filename, &file.media_type)?)
        }
        // The BOM cannot be shown for the same reason.
        Err(error) if error.code() == ErrorCode::INVALID_INPUT => {
            project::export_page(request, None)
        }
        Err(error) => Err(error.into()),
    }
}

// The order of the table.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortColumn {
    Part,
    Required,
    OnHand,
    Short,
    Allocated,
}

impl SortColumn {
    const ALL: [Self; 5] = [
        Self::Part,
        Self::Required,
        Self::OnHand,
        Self::Short,
        Self::Allocated,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Part => "part",
            Self::Required => "required",
            Self::OnHand => "on_hand",
            Self::Short => "short",
            Self::Allocated => "allocated",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|column| column.name() == name)
    }
}

/// Lines that are equal keep their order in both directions, and those without a value come last.
fn sort(lines: &mut [&CostedLine], column: SortColumn, direction: Direction) {
    let key = |line: &CostedLine| match column {
        SortColumn::Part => (false, name_key(&line.name), 0),
        SortColumn::Required => (false, String::new(), line.required),
        SortColumn::OnHand => (false, String::new(), line.on_hand),
        SortColumn::Short => (line.shortage == 0, String::new(), line.shortage),
        SortColumn::Allocated => (false, String::new(), line.allocated),
    };
    match direction {
        Direction::Ascending => lines.sort_by_cached_key(|line| key(line)),
        Direction::Descending => lines.sort_by_cached_key(|line| {
            let (is_last, text, number) = key(line);
            (is_last, Reverse((text, number)))
        }),
    }
}

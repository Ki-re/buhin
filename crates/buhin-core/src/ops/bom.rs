//! Bills of materials.

use std::collections::{BTreeMap, BTreeSet};

use dodai::text_enum;
use rusqlite::params;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::bom::{self, BomRequest, CostedBom, LineRequest};
use crate::error::{self, Error, Result};
use crate::id::{OfferId, PartId, ProjectId};
use crate::model::{self, BomLine, MovementReason, Part, Project, ProjectStatus};
use crate::money::Currency;
use crate::normalize;
use crate::op::{Idempotency, Op, OpKind, Paths};
use crate::store::ledger::{self, Movement};
use crate::store::parts::load_part;
use crate::store::projects::resolve_project;
use crate::validate;
use crate::{Env, Tx};

fn one_build() -> i64 {
    1
}

/// Adds or replaces lines of a BOM.
pub struct BomSetLines;

/// The lines to add or replace.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BomSetLinesInput {
    /// Id or slug of the project.
    pub project: String,
    /// The lines, 1 to 500, each for another part.
    #[schemars(length(min = 1, max = validate::MAX_BOM_LINES))]
    pub lines: Vec<BomLineInput>,
}

/// A part the project needs. It replaces the project's line for that part as a whole.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BomLineInput {
    /// The part.
    pub part_id: PartId,
    /// The number of stock units needed for one build.
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub quantity: i64,
    /// Reference designators such as `R1, R2`.
    #[serde(default)]
    pub refs: String,
    /// An offer of this part to pin the line to. The cheapest one is used when absent. For a line
    /// read with bom_get this is its `pinned_offer_id`, not its `offer_id`.
    #[serde(default)]
    pub offer_id: Option<OfferId>,
    /// Remarks.
    #[serde(default)]
    pub notes: String,
}

/// What changed in the BOM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BomSetLinesOutput {
    /// The project.
    pub project_id: ProjectId,
    /// The slug of the project.
    pub slug: String,
    /// The number of new lines.
    pub added: usize,
    /// The number of lines that were there and are different now.
    pub changed: usize,
    /// The number of lines the BOM has now.
    pub total: usize,
}

impl Op<Env> for BomSetLines {
    const NAME: &'static str = "bom_set_lines";
    const DESCRIPTION: &'static str = "Add parts to the bill of materials of a project, or change \
        their lines. The usual flow: project_create, then bom_set_lines with every part the \
        project needs, then bom_get for availability and costs, and bom_allocate only when the \
        user really builds it. A project has one line per part, and a line is replaced as a \
        whole: a field that is not sent returns to its default, so leaving out `offer_id` removes \
        the pin. To send back a line you read with bom_get, send its `pinned_offer_id` as \
        `offer_id`, or no `offer_id` when it has none; never send the selected `offer_id`, which \
        would pin the offer that is the cheapest today. Lines of other parts stay as they \
        are. `quantity` is for one build. All lines are saved or none. This does not move stock.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = BomSetLinesInput;
    type Output = BomSetLinesOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        check_lines(&input.lines)?;
        let project = writable_project(tx, &input.project)?;
        let stored: BTreeMap<PartId, BomLine> = stored_lines(tx, project.id)?
            .into_iter()
            .map(|line| (line.part_id, line))
            .collect();
        let (mut added, mut changed) = (0, 0);
        for (index, line) in input.lines.iter().enumerate() {
            ledger::writable_stock(tx, line.part_id)?;
            let current = stored.get(&line.part_id);
            if let Some(offer_id) = line.offer_id
                && current.and_then(|current| current.offer_id) != Some(offer_id)
            {
                check_pin(tx, index, line.part_id, offer_id)?;
            }
            let line = BomLine {
                part_id: line.part_id,
                quantity: line.quantity,
                refs: line.refs.clone(),
                offer_id: line.offer_id,
                notes: line.notes.clone(),
            };
            let statement = match current {
                Some(current) if *current == line => continue,
                Some(_) => {
                    changed += 1;
                    "UPDATE bom_lines
                     SET quantity = ?3, refs = ?4, offer_id = ?5, notes = ?6, updated_at = ?7
                     WHERE project_id = ?1 AND part_id = ?2"
                }
                None => {
                    added += 1;
                    "INSERT INTO bom_lines (project_id, part_id, quantity, refs, offer_id, notes,
                       created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)"
                }
            };
            tx.conn().prepare_cached(statement)?.execute(params![
                project.id,
                line.part_id,
                line.quantity,
                line.refs,
                line.offer_id,
                line.notes,
                tx.now(),
            ])?;
        }
        Ok(BomSetLinesOutput {
            project_id: project.id,
            slug: project.slug,
            added,
            changed,
            total: stored.len() + added,
        })
    }
}

/// The rules that need no database.
fn check_lines(lines: &[BomLineInput]) -> Result<()> {
    validate::bom_line_count("lines", lines.len())?;
    let mut seen = BTreeSet::new();
    for (index, line) in lines.iter().enumerate() {
        validate::quantity(&format!("lines[{index}].quantity"), line.quantity)?;
        validate::long_text(&format!("lines[{index}].refs"), &line.refs)?;
        validate::long_text(&format!("lines[{index}].notes"), &line.notes)?;
        if !seen.insert(line.part_id) {
            return Err(Error::invalid_input(
                &format!("lines[{index}].part_id"),
                format!("there are two lines for the part {}", line.part_id),
            )
            .with_hint("Send one line per part, with the sum of the quantities and all refs."));
        }
    }
    Ok(())
}

/// A line can be pinned to an offer of its part that is not retired.
fn check_pin(tx: &Tx<'_>, index: usize, part_id: PartId, offer_id: OfferId) -> Result<()> {
    let offers = load_part(tx, part_id)?.offers;
    let problem = match offers.iter().find(|offer| offer.id == offer_id) {
        Some(offer) if !offer.retired => return Ok(()),
        Some(_) => "is retired",
        None => "is not an offer of this part",
    };
    Err(Error::invalid_input(
        &format!("lines[{index}].offer_id"),
        format!("the offer {offer_id} {problem}"),
    )
    .with_hint("part_get lists the offers of a part; without `offer_id` the cheapest one is used."))
}

/// Removes lines of a BOM.
pub struct BomRemoveLines;

/// The lines to remove.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BomRemoveLinesInput {
    /// Id or slug of the project.
    pub project: String,
    /// The parts whose lines to remove, 1 to 500. A part without a line is ignored.
    #[schemars(length(min = 1, max = validate::MAX_BOM_LINES))]
    pub part_ids: Vec<PartId>,
}

/// What is left of the BOM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BomRemoveLinesOutput {
    /// The project.
    pub project_id: ProjectId,
    /// The slug of the project.
    pub slug: String,
    /// The number of lines that were removed.
    pub removed: usize,
    /// The number of lines the BOM has now.
    pub total: usize,
}

impl Op<Env> for BomRemoveLines {
    const NAME: &'static str = "bom_remove_lines";
    const DESCRIPTION: &'static str = "Remove parts from the bill of materials of a project. \
        Parts that have no line in it are ignored. Stock that the project already took stays \
        with it: put it back with stock_add, reason `return` and the project.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = BomRemoveLinesInput;
    type Output = BomRemoveLinesOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        validate::bom_line_count("part_ids", input.part_ids.len())?;
        let project = writable_project(tx, &input.project)?;
        let mut delete = tx
            .conn()
            .prepare_cached("DELETE FROM bom_lines WHERE project_id = ?1 AND part_id = ?2")?;
        let mut removed = 0;
        for part_id in &input.part_ids {
            removed += delete.execute(params![project.id, part_id])?;
        }
        Ok(BomRemoveLinesOutput {
            project_id: project.id,
            total: stored_lines(tx, project.id)?.len(),
            slug: project.slug,
            removed,
        })
    }
}

/// Reads a costed BOM.
pub struct BomGet;

/// Which BOM, and what to cost it for.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BomGetInput {
    /// Id or slug of the project.
    pub project: String,
    /// How many times the project is built.
    #[serde(default = "one_build")]
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub builds: i64,
    /// The currency to select offers in. The project's when absent, else the most frequent one.
    #[serde(default)]
    pub currency: Option<Currency>,
}

/// A project with its costed BOM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BomGetOutput {
    /// The project.
    pub project: BomProject,
    /// The lines by part name, and the totals.
    pub bom: CostedBom,
}

/// The project a BOM belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BomProject {
    /// The project.
    pub id: ProjectId,
    /// Its slug.
    pub slug: String,
    /// What it is called.
    pub name: String,
    /// Whether it accepts changes.
    pub status: ProjectStatus,
}

impl Op<Env> for BomGet {
    const NAME: &'static str = "bom_get";
    const DESCRIPTION: &'static str = "Read the bill of materials of a project with availability \
        and costs for `builds` builds. Each line has what is required, what the project already \
        took (`allocated`), what is on hand and the `shortage`; the selected offer with its price; \
        what to buy to cover the shortage; and the other offers as `alternatives`. An alternative \
        without `unit_price`, `line_cost` and `buy_cost` has no recorded price, or its cost is too \
        large for the line. An `unpriced` line still names a supplier when the part has an offer \
        that is not retired. \
        `pinned_offer_id` is the offer the line was pinned to, if any. Totals are per currency and \
        never converted. A line can be unpriced, or a total missing, because the amount is too \
        large. Read `bom.warnings` and `unpriced_lines` before you quote a total. This changes \
        nothing.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = BomGetInput;
    type Output = BomGetOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let (project, bom) = costed(tx, &input.project, input.builds, input.currency.as_ref())?;
        Ok(BomGetOutput {
            project: BomProject {
                id: project.id,
                slug: project.slug,
                name: project.name,
                status: project.status,
            },
            bom,
        })
    }
}

text_enum! {
    /// The text forms of a BOM.
    BomFormat {
        /// One row per line, for a spreadsheet.
        Csv = "csv",
        /// A table and the totals, for a document.
        Markdown = "markdown",
        /// The `bom` of bom_get.
        Json = "json",
    }
}

/// Writes a costed BOM as text.
pub struct BomExport;

/// Which BOM, what to cost it for, and the form.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BomExportInput {
    /// Id or slug of the project.
    pub project: String,
    /// `csv`, `markdown` or `json`.
    pub format: BomFormat,
    /// How many times the project is built.
    #[serde(default = "one_build")]
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub builds: i64,
    /// The currency to select offers in. The project's when absent, else the most frequent one.
    #[serde(default)]
    pub currency: Option<Currency>,
}

/// The BOM as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BomExportOutput {
    /// The form of `content`.
    pub format: BomFormat,
    /// A name for a file with this content.
    pub filename: String,
    /// The media type of `content`.
    pub media_type: String,
    /// The text.
    pub content: String,
}

impl Op<Env> for BomExport {
    const NAME: &'static str = "bom_export";
    const DESCRIPTION: &'static str = "Get the costed bill of materials of a project as text: \
        `csv` for a spreadsheet, `markdown` for a document, `json` for a program (the same as \
        `bom` in bom_get). It returns the text in `content` with a suggested `filename` and writes \
        no file. A cost or a total that is too large is left out; `warnings` in `json` says \
        which. The command line saves the text: `buhin bom_export project=lamp format=csv --raw \
        content --out lamp-bom.csv`.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = BomExportInput;
    type Output = BomExportOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        let (project, bom) = costed(tx, &input.project, input.builds, input.currency.as_ref())?;
        let (extension, media_type, content) = match input.format {
            BomFormat::Csv => ("csv", "text/csv", bom::to_csv(&bom)),
            BomFormat::Markdown => (
                "md",
                "text/markdown",
                bom::to_markdown(&bom, &project.name, &project.slug),
            ),
            BomFormat::Json => ("json", "application/json", bom::to_json(&bom)?),
        };
        Ok(BomExportOutput {
            format: input.format,
            filename: normalize::safe_filename(&format!("{}-bom.{extension}", project.slug)),
            media_type: media_type.to_owned(),
            content,
        })
    }
}

/// Takes the parts of a BOM from the stock.
pub struct BomAllocate;

/// Which BOM, and for how many builds.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BomAllocateInput {
    /// Id or slug of the project.
    pub project: String,
    /// How many builds the project has parts for afterwards, counting what it already took.
    #[serde(default = "one_build")]
    #[schemars(range(min = 1, max = 1_000_000_000))]
    pub builds: i64,
    /// Whether to take what is there when some parts are short, instead of nothing.
    #[serde(default)]
    pub partial: bool,
}

/// What was taken and what is missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BomAllocateOutput {
    /// The stock movements, by part name. Absent when nothing was taken.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub movements: Vec<model::Movement>,
    /// The parts that are still short, by name; only with `partial`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shortages: Vec<BomShortage>,
    /// Whether the project now has everything its BOM needs.
    pub fully_allocated: bool,
}

/// A part of which the project needs more than the stock has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BomShortage {
    /// The part.
    pub part_id: PartId,
    /// What the part is called.
    pub name: String,
    /// The unit the numbers are counted in.
    pub stock_unit: String,
    /// What the project still needed before this call.
    pub requested: i64,
    /// The stock before this call.
    pub on_hand: i64,
    /// What is missing.
    pub shortage: i64,
}

impl Op<Env> for BomAllocate {
    const NAME: &'static str = "bom_allocate";
    const DESCRIPTION: &'static str = "Take the parts of a project's bill of materials from the \
        stock. This removes them from the shelf, so call it only when the user really builds the \
        project; use bom_get to only look. Each part is taken up to `quantity` times `builds`, \
        counting what the project already has: another call takes only what is still missing. It \
        needs a new `idempotency_key`, because the same key returns the first answer again and \
        takes nothing. `builds` is the total number of builds, not a number of further \
        ones. When a part is short nothing is taken and the error lists every short part in \
        `details.shortages`; with \
        `partial: true` it takes what is there and reports the rest in `shortages`. To undo it, \
        call stock_add for each entry of `movements` with its part, its quantity without the \
        minus sign, reason `return` and the project.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Required,
    };
    const PATHS: Paths = Paths::None;
    type Input = BomAllocateInput;
    type Output = BomAllocateOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        validate::quantity("builds", input.builds)?;
        let project = writable_project(tx, &input.project)?;
        let mut needs = Vec::new();
        for loaded in load_lines(tx, project.id)? {
            let required = loaded.line.quantity.saturating_mul(input.builds);
            let need = required.saturating_sub(loaded.net_use);
            if need > 0 {
                if loaded.part.archived {
                    return Err(ledger::archived("part", &loaded.part.name));
                }
                needs.push((need, loaded));
            }
        }

        let shortages: Vec<BomShortage> = needs
            .iter()
            .filter(|(need, loaded)| *need > loaded.part.on_hand)
            .map(|(need, LoadedLine { part, .. })| BomShortage {
                part_id: part.id,
                name: part.name.clone(),
                stock_unit: part.stock_unit.clone(),
                requested: *need,
                on_hand: part.on_hand,
                shortage: need - part.on_hand,
            })
            .collect();
        if !input.partial && !shortages.is_empty() {
            return Err(error::insufficient_stock(shortages).with_hint(
                "Send `partial: true` to take what is there, or lower `builds`. If more of them \
                 are really there, record them first with `stock_add` and the reason `purchase`.",
            ));
        }

        let mut movements = Vec::new();
        for (need, LoadedLine { line, part, .. }) in needs {
            let taken = need.min(part.on_hand);
            if taken == 0 {
                continue;
            }
            // The ledger has this limit too, but would name a field that is not in this input.
            validate::quantity("builds", taken).map_err(|error| {
                error.with_hint(format!(
                    "One call takes at most 1000000000 of a part; this needs {taken} of `{}`. \
                     Allocate for fewer builds.",
                    part.name
                ))
            })?;
            let is_usable = |id: &OfferId| part.offers.iter().any(|o| o.id == *id && !o.retired);
            movements.push(ledger::post(
                tx,
                Movement {
                    part_id: part.id,
                    quantity: -taken,
                    reason: MovementReason::Use,
                    project_id: Some(project.id),
                    offer_id: line.offer_id.filter(is_usable),
                    unit_cost: None,
                    currency: None,
                    note: String::new(),
                },
            )?);
        }
        Ok(BomAllocateOutput {
            movements,
            fully_allocated: shortages.is_empty(),
            shortages,
        })
    }
}

/// The project with this id or slug, if it accepts changes.
fn writable_project(tx: &Tx<'_>, id_or_slug: &str) -> Result<Project> {
    let project = resolve_project(tx, id_or_slug)?;
    if project.status == ProjectStatus::Archived {
        return Err(ledger::archived("project", &project.name));
    }
    Ok(project)
}

/// The lines of the project by part name, then part id.
pub(super) fn stored_lines(tx: &Tx<'_>, project: ProjectId) -> Result<Vec<BomLine>> {
    let lines = tx
        .conn()
        .prepare_cached(
            "SELECT l.part_id, l.quantity, l.refs, l.offer_id, l.notes
             FROM bom_lines l JOIN parts p ON p.id = l.part_id
             WHERE l.project_id = ?1 ORDER BY p.name_key, p.id",
        )?
        .query_map([project], |row| {
            Ok(BomLine {
                part_id: row.get(0)?,
                quantity: row.get(1)?,
                refs: row.get(2)?,
                offer_id: row.get(3)?,
                notes: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(lines)
}

/// A line with its part and what the project holds of it.
struct LoadedLine {
    line: BomLine,
    part: Part,
    net_use: i64,
}

fn load_lines(tx: &Tx<'_>, project: ProjectId) -> Result<Vec<LoadedLine>> {
    stored_lines(tx, project)?
        .into_iter()
        .map(|line| {
            Ok(LoadedLine {
                part: load_part(tx, line.part_id)?,
                net_use: ledger::net_use(tx, project, line.part_id)?,
                line,
            })
        })
        .collect()
}

fn costed(
    tx: &Tx<'_>,
    project: &str,
    builds: i64,
    currency: Option<&Currency>,
) -> Result<(Project, CostedBom)> {
    let project = resolve_project(tx, project)?;
    let loaded = load_lines(tx, project.id)?;
    let lines: Vec<LineRequest<'_>> = loaded
        .iter()
        .map(
            |LoadedLine {
                 line,
                 part,
                 net_use,
             }| LineRequest {
                line,
                name: &part.name,
                manufacturer: part.manufacturer.as_deref(),
                mpn: part.mpn.as_deref(),
                package: part.package.as_deref(),
                stock_unit: &part.stock_unit,
                on_hand: part.on_hand,
                allocated: *net_use,
                offers: &part.offers,
            },
        )
        .collect();
    let bom = bom::cost(&BomRequest {
        builds: Some(builds),
        currency,
        project_currency: project.currency.as_ref(),
        lines: &lines,
    })?;
    Ok((project, bom))
}

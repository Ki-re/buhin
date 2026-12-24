//! Tests of the checker of rendered pages: documents written from the examples of
//! `docs/DESIGN.md` pass, and a document that breaks one rule is reported under that rule.

mod support;

use std::collections::BTreeSet;
use std::panic::catch_unwind;

use support::check::{Page, Violation, assert_page_ok, check_page};

// The documents. `{…}` stands for what `fill` puts in its place.

fn fill(markup: &str) -> String {
    [
        (
            "{hidden}",
            r#"{csrf}<input type="hidden" name="idempotency_key" value="example">"#,
        ),
        (
            "{csrf}",
            r#"<input type="hidden" name="csrf" value="example">"#,
        ),
        (
            "{hx}",
            r##"hx-target="#list" hx-select="#list" hx-select-oob="#list-count:innerHTML" hx-swap="outerHTML" hx-push-url="true" hx-indicator="#list-loading""##,
        ),
        ("{part}", "0193f1c0-0000-7000-8000-000000000001"),
        ("{part2}", "0193f1c0-0000-7000-8000-000000000002"),
        ("{offer}", "0193f1c1-0000-7000-8000-000000000001"),
        ("{offer2}", "0193f1c1-0000-7000-8000-000000000002"),
        ("{file}", "0193f1c3-0000-7000-8000-000000000001"),
        ("{hostile}", "&lt;b title=&quot;x&quot;&gt;&amp;'"),
        ("{hostile_file}", "_b title=_x__&amp;'"),
    ]
    .iter()
    .fold(markup.to_owned(), |text, (name, value)| {
        text.replace(name, value)
    })
}

const SHELL: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title} · Buhin</title>
  <link rel="icon" href="/static/logo.svg" type="image/svg+xml">
  <link rel="stylesheet" href="/static/buhin.css">
  <script src="/static/htmx.min.js" defer></script>
</head>
<body>
  <a class="skip-link" href="#main">Skip to content</a>
  <header class="site-header">{header}</header>
  <main id="main" class="page" tabindex="-1">{main}</main>
  <footer class="site-footer"><p>Buhin 0.2.0</p></footer>
</body>
</html>
"##;

const HEADER: &str = r#"
    <a class="site-name" href="/"><img class="site-logo" src="/static/logo.svg" alt=""> Buhin</a>
    <nav class="site-nav" aria-label="Main">
      <ul>
        <li><a href="/">Dashboard</a></li>
        <li><a href="/parts" aria-current="page">Parts</a></li>
        <li><a href="/stock">Stock</a></li>
        <li><a href="/projects">Projects</a></li>
        <li><a href="/suppliers">Suppliers</a></li>
        <li><a href="/sharing">Import and export</a></li>
      </ul>
    </nav>
  "#;

const LOGIN_HEADER: &str =
    r#"<p class="site-name"><img class="site-logo" src="/static/logo.svg" alt=""> Buhin</p>"#;

/// A valid document and its context.
struct Document {
    html: String,
    context: Page<'static>,
}

impl Document {
    fn new(url: &'static str, title: &str, main: &str) -> Self {
        let header = if title.ends_with("Log in") {
            LOGIN_HEADER
        } else {
            HEADER
        };
        let html = SHELL
            .replace("{title}", title)
            .replace("{header}", header)
            .replace("{main}", main);
        Document {
            html: fill(&html),
            context: Page::new(url, ""),
        }
    }

    fn page<'a>(&'a self, html: &'a str) -> Page<'a> {
        Page {
            html,
            ..self.context
        }
    }

    /// The document after replacements, each of a text that occurs exactly once.
    #[track_caller]
    fn with(&self, changes: &[(&str, &str)]) -> String {
        changes.iter().fold(self.html.clone(), |html, (from, to)| {
            let (from, to) = (fill(from), fill(to));
            assert_eq!(html.matches(&from).count(), 1, "occurrences of {from}");
            html.replace(&from, &to)
        })
    }
}

fn rules(violations: &[Violation]) -> BTreeSet<&'static str> {
    violations.iter().map(|v| v.rule).collect()
}

/// Asserts that a valid document breaks exactly these rules after the changes.
#[track_caller]
fn breaks(expected: &[&str], document: &Document, changes: &[(&str, &str)]) {
    let violations = check_page(&document.page(&document.with(changes)));
    let list: Vec<String> = violations.iter().map(Violation::to_string).collect();
    assert_eq!(
        rules(&violations),
        BTreeSet::from_iter(expected.iter().copied()),
        "after {changes:?}: {list:#?}"
    );
}

/// The same after adding markup at the end of `<main>`.
#[track_caller]
fn breaks_with(expected: &[&str], document: &Document, markup: &str) {
    breaks(
        expected,
        document,
        &[("</main>", &format!("{markup}</main>"))],
    );
}

fn parts_list() -> Document {
    Document::new(
        "/parts?query=10k&page=2",
        "Parts",
        r##"
<div class="page-header">
  <div class="page-title"><h1>Parts</h1><p id="list-count" role="status">128 parts</p></div>
  <div class="actions"><a class="button button-primary" href="/parts/new">Add part</a></div>
</div>
<div class="stack" id="list">
  <form class="filter-form" id="filter-form" method="get" action="/parts" hx-get="/parts" {hx}>
    <div class="field">
      <label for="filter-query">Search</label>
      <input class="input" id="filter-query" name="query" type="search" value="10k">
    </div>
    <div class="field">
      <label for="filter-category">Category</label>
      <select class="input" id="filter-category" name="category"><option value="">Any category</option><option value="resistor">resistor</option></select>
    </div>
    <details class="disclosure">
      <summary>More filters (none active)</summary>
      <div class="field">
        <label for="filter-min">From</label>
        <input class="input" id="filter-min" name="min" type="text" value="">
      </div>
      <div class="choice">
        <input id="filter-archived" name="archived" type="checkbox" value="true">
        <label for="filter-archived">Include archived parts</label>
      </div>
    </details>
    <div class="actions">
      <button class="button" id="filter-submit" type="submit">Search</button>
      <a href="/parts">Clear filters</a>
      <span class="list-loading" id="list-loading" aria-hidden="true">Loading…</span>
    </div>
  </form>
  <div class="table-scroll" role="region" aria-labelledby="parts-caption" tabindex="0">
    <table class="table">
      <caption class="visually-hidden" id="parts-caption">Parts</caption>
      <thead><tr><th scope="col">Name</th><th scope="col" class="cell-number">Stock</th><th scope="col" class="cell-location">Location</th><th scope="col" class="cell-optional">Package</th></tr></thead>
      <tbody>
        <tr>
          <th scope="row"><a href="/parts/{part}"><span dir="auto">10k 0805 1% resistor</span></a> <span class="badge">Archived</span></th>
          <td class="cell-number"><span class="badge badge-danger">Out of stock</span></td>
          <td class="cell-location"><span dir="auto">Drawer A3</span></td>
          <td class="cell-optional"><span dir="auto">0805</span></td>
        </tr>
      </tbody>
    </table>
  </div>
  <nav class="pagination" aria-label="Pages">
    <p>51 to 100 of 128</p>
    <ul>
      <li><a class="button" href="/parts?query=10k&amp;page=1" rel="prev">Previous page</a></li>
      <li><a class="button" href="/parts?query=10k&amp;page=3" rel="next">Next page</a></li>
    </ul>
  </nav>
</div>
"##,
    )
}

fn project_detail() -> Document {
    Document::new(
        "/projects/lamp",
        "Desk lamp",
        r##"
<nav class="breadcrumbs" aria-label="Breadcrumbs"><ol><li><a href="/projects">Projects</a></li><li aria-current="page"><span dir="auto">Desk lamp</span></li></ol></nav>
<div class="page-header">
  <div class="page-title"><h1><span dir="auto">Desk lamp</span></h1><p id="list-count" role="status">1 line, 1 short</p></div>
  <div class="actions">
    <a class="button button-primary" href="/projects/lamp/bom/new">Add BOM line</a>
    <a class="button" href="/projects/lamp/edit">Edit project</a>
    <a class="button" href="/projects/lamp/archive">Archive project</a>
  </div>
</div>
<section class="panel" aria-labelledby="bill-of-materials-title">
  <div class="panel-header"><h2 id="bill-of-materials-title">Bill of materials</h2></div>
  <div class="stack" id="list">
    <form class="filter-form" id="filter-form" method="get" action="/projects/lamp" hx-get="/projects/lamp" {hx}>
      <input type="hidden" name="sort" value="part">
      <div class="field"><label for="filter-builds">Builds</label><input class="input input-number" id="filter-builds" name="builds" type="text" inputmode="numeric" value="1"></div>
      <div class="actions">
        <button class="button" id="filter-submit" type="submit">Apply</button>
        <span class="list-loading" id="list-loading" aria-hidden="true">Loading…</span>
      </div>
    </form>
    <dl class="description-list"><div><dt>Parts cost</dt><dd>14.2 USD</dd></div></dl>
    <p class="sentence">Warning: <span dir="auto">the pinned offer is retired</span></p>
    <div class="table-scroll" role="region" aria-labelledby="bom-lines-caption" tabindex="0">
      <table class="table">
        <caption class="visually-hidden" id="bom-lines-caption">BOM lines</caption>
        <thead><tr>
          <th scope="col" aria-sort="ascending"><a id="sort-part" href="/projects/lamp?sort=part&amp;dir=desc" hx-get="/projects/lamp?sort=part&amp;dir=desc" {hx}>Part <span aria-hidden="true">▲</span></a></th>
          <th scope="col" class="cell-number">Short</th>
          <th scope="col"><span class="visually-hidden">Actions</span></th>
        </tr></thead>
        <tbody><tr>
          <th scope="row"><a href="/parts/{part}"><span dir="auto">10k 0805 1% resistor</span></a></th>
          <td class="cell-number">4 pcs <span class="badge badge-warning">Short</span></td>
          <td class="cell-actions"><a href="/projects/lamp/bom/{part}">Edit<span class="visually-hidden"> 10k 0805 1% resistor</span></a></td>
        </tr></tbody>
      </table>
    </div>
    <div class="actions"><a class="button" href="/projects/lamp/bom/export?builds=1&amp;format=csv" download>Download CSV</a></div>
  </div>
</section>
<section class="panel" aria-labelledby="take-parts-from-stock-title">
  <div class="panel-header"><h2 id="take-parts-from-stock-title">Take parts from stock</h2></div>
  <form class="form" id="take-form" method="post" action="/projects/lamp/take" novalidate>
    {hidden}
    <div class="field"><label for="take-builds">Builds (required)</label><input class="input input-number" id="take-builds" name="builds" type="text" inputmode="numeric" value="1" required autocomplete="off"></div>
    <div class="choice"><input id="take-partial" name="partial" type="checkbox" value="true"><label for="take-partial">Take what is available when stock is short</label></div>
    <div class="actions"><button class="button" type="submit">Take from stock</button></div>
  </form>
</section>
"##,
    )
}

/// The content of a part's page below its header, which an archived part shares.
const PART_PANELS: &str = r#"
<section class="panel" aria-labelledby="specifications-title">
  <div class="panel-header"><h2 id="specifications-title">Specifications</h2></div>
  <dl class="description-list">
    <div><dt>Package</dt><dd><span dir="auto">0805</span></dd></div>
    <div><dt><code>resistance</code></dt><dd>10 kΩ</dd></div>
  </dl>
</section>
<section class="panel" aria-labelledby="extra-data-title">
  <div class="panel-header"><h2 id="extra-data-title">Extra data</h2></div>
  <pre class="code-block" tabindex="0" role="region" aria-label="Extra data"><code>{
  "reel": "7 inch"
}</code></pre>
</section>
<section class="panel" aria-labelledby="stock-movements-title">
  <div class="panel-header"><h2 id="stock-movements-title">Stock movements</h2><a href="/stock?part={part}">All movements of this part</a></div>
  <div class="table-scroll" role="region" aria-labelledby="stock-movements-caption" tabindex="0">
    <table class="table">
      <caption class="visually-hidden" id="stock-movements-caption">Stock movements, newest first</caption>
      <thead><tr><th scope="col">When</th><th scope="col" class="cell-number">Change</th></tr></thead>
      <tbody><tr><th scope="row"><time datetime="2026-12-24T10:00:00.000Z">2026-12-24 10:00 UTC</time></th><td class="cell-number">+100 pcs</td></tr></tbody>
    </table>
  </div>
</section>
"#;

fn part_detail() -> Document {
    Document::new(
        "/parts/0193f1c0-0000-7000-8000-000000000001?notice=saved",
        "10k 0805 1% resistor",
        &(r##"
<nav class="breadcrumbs" aria-label="Breadcrumbs"><ol><li><a href="/parts">Parts</a></li><li aria-current="page"><span dir="auto">10k 0805 1% resistor</span></li></ol></nav>
<div class="alert alert-success" id="alert" role="status" tabindex="-1" autofocus><p class="alert-title">Saved.</p></div>
<div class="page-header">
  <div class="page-title"><h1><span dir="auto">10k 0805 1% resistor</span></h1></div>
  <div class="actions">
    <a class="button" href="/parts/{part}/edit">Edit part</a>
    <a class="button" href="/parts/{part}/package" download>Download .buhin file</a>
    <a class="button" href="/parts/{part}/archive">Archive part</a>
  </div>
</div>
<div class="split">
  <div class="stack">
    <section class="panel" aria-labelledby="stock-title">
      <div class="panel-header"><h2 id="stock-title">Stock</h2><div class="actions"><a class="button button-small" href="#change-stock-title">Change stock</a></div></div>
      <p class="sentence">250 pcs in <span dir="auto">Drawer A3</span></p>
    </section>
    <section class="panel" aria-labelledby="notes-title">
      <div class="panel-header"><h2 id="notes-title">Notes</h2></div>
      <div class="recorded-text" dir="auto">First line of the notes.
Second line.</div>
    </section>
  </div>
  <div class="stack">
    <section class="panel" aria-labelledby="change-stock-title">
      <div class="panel-header"><h2 id="change-stock-title">Change stock</h2></div>
      <form class="form" id="stock-form" method="post" action="/parts/{part}/stock" novalidate>
        {hidden}
        <div class="field"><label for="stock-quantity">Quantity (required)</label><p class="field-hint" id="stock-quantity-hint">For a count, enter the number you counted.</p><input class="input input-number" id="stock-quantity" name="quantity" type="text" inputmode="numeric" value="" required autocomplete="off" aria-describedby="stock-quantity-hint"></div>
        <div class="field"><label for="stock-project">Project</label><select class="input" id="stock-project" name="project"><option value="">None</option><option value="lamp" dir="auto">Desk lamp (lamp)</option><option value="lamp-2" dir="auto">Desk lamp (lamp-2)</option></select></div>
        <details class="disclosure"><summary>Purchase details</summary>
          <div class="field"><label for="stock-offer_id">Offer</label><select class="input" id="stock-offer_id" name="offer_id"><option value="">None</option><option value="{offer}" dir="auto">Example Parts, C17414</option><option value="{offer2}" dir="auto">Example Shop, example.com/item/7</option></select></div>
        </details>
        <div class="actions"><button class="button button-primary" type="submit">Record change</button></div>
      </form>
    </section>
    <section class="panel" aria-labelledby="files-title">
      <div class="panel-header"><h2 id="files-title">Files</h2></div>
      <ul class="attachment-list"><li>
        <img class="attachment-preview" src="/parts/{part}/attachments/{file}" alt="Preview of reel-label.png" loading="lazy">
        <div>
          <p><a href="/parts/{part}/attachments/{file}" download><span dir="auto">reel-label.png</span></a></p>
          <p class="attachment-meta">Image, 18.2 kB, added <time datetime="2026-12-24T10:00:00.000Z">2026-12-24</time></p>
          <a class="button button-small" href="/parts/{part}/attachments/{file}/remove">Remove file<span class="visually-hidden"> reel-label.png</span></a>
        </div>
      </li></ul>
      <form class="form" id="file-form" method="post" action="/parts/{part}/attachments" enctype="multipart/form-data" novalidate>
        {csrf}
        <div class="field"><label for="file-notes">Notes</label><textarea class="input" id="file-notes" name="notes" rows="4"></textarea></div>
        <div class="field"><label for="file-file">File (required)</label><input class="input" id="file-file" name="file" type="file" required></div>
        <div class="actions"><button class="button" type="submit">Add file</button></div>
      </form>
    </section>
  </div>
</div>
<section class="panel" aria-labelledby="offers-title">
  <div class="panel-header"><h2 id="offers-title">Offers</h2><div class="actions"><a class="button button-small" href="/parts/{part}/offers/new">Add offer</a></div></div>
  <div class="table-scroll" role="region" aria-labelledby="offers-caption" tabindex="0">
    <table class="table">
      <caption class="visually-hidden" id="offers-caption">Offers, oldest first, retired offers last</caption>
      <thead><tr><th scope="col">Supplier</th><th scope="col"><span class="visually-hidden">Actions</span></th></tr></thead>
      <tbody>
        <tr><th scope="row"><a href="HTTPS://example.com/item/C17414" rel="noopener noreferrer">Example Parts on example.com</a></th><td class="cell-actions"><a href="/parts/{part}/offers/{offer}">Edit<span class="visually-hidden"> Example Parts</span></a></td></tr>
      </tbody>
    </table>
  </div>
</section>
"##
        .to_owned()
            + PART_PANELS),
    )
}

fn archived_part() -> Document {
    let mut document = Document::new(
        "/parts/0193f1c0-0000-7000-8000-000000000001",
        "10k 0805 1% resistor",
        &(r#"
<nav class="breadcrumbs" aria-label="Breadcrumbs"><ol><li><a href="/parts">Parts</a></li><li aria-current="page"><span dir="auto">10k 0805 1% resistor</span></li></ol></nav>
<div class="alert alert-info" id="alert"><p class="alert-title">This part is archived. Restore it to change it.</p></div>
<div class="page-header">
  <div class="page-title"><h1><span dir="auto">10k 0805 1% resistor</span></h1> <span class="badge">Archived</span></div>
  <div class="actions">
    <a class="button" href="/parts/{part}/package" download>Download .buhin file</a>
    <form method="post" action="/parts/{part}/restore">{hidden}<button class="button" type="submit">Restore part</button></form>
  </div>
</div>
"#
        .to_owned()
            + PART_PANELS),
    );
    document.context.archived = true;
    document
}

/// The part form after `invalid_input`: an error at the name and a hint at the parameters.
fn part_form_with_error() -> Document {
    Document::new(
        "/parts",
        "Error: Add part",
        r##"
<nav class="breadcrumbs" aria-label="Breadcrumbs"><ol><li><a href="/parts">Parts</a></li><li aria-current="page">Add part</li></ol></nav>
<div class="alert alert-danger" id="alert" role="alert" tabindex="-1" autofocus>
  <p class="alert-title">Error: the part was not saved.</p>
  <ul><li><a href="#part-name">Name: enter a name.</a></li></ul>
</div>
<div class="page-header"><div class="page-title"><h1>Add part</h1></div></div>
<form class="form" id="part-form" method="post" action="/parts" novalidate>
  {hidden}
  <div class="field">
    <label for="part-name">Name (required)</label>
    <p class="field-hint" id="part-name-hint">What you would search for, for example “10k 0805 1% resistor”.</p>
    <p class="field-error" id="part-name-error">Error: enter a name.</p>
    <input class="input" id="part-name" name="name" type="text" value="" required autocomplete="off" aria-invalid="true" aria-describedby="part-name-hint part-name-error">
  </div>
  <div class="field">
    <label for="part-params">Parameters</label>
    <p class="field-hint" id="part-params-hint">One per line, for example “resistance: 4k7”.</p>
    <textarea class="input input-lines" id="part-params" name="params" rows="4" aria-describedby="part-params-hint">resistance: 10 kΩ
tolerance: 1 %</textarea>
  </div>
  <fieldset class="field-group">
    <legend>Dimensions</legend>
    <div class="field"><label for="part-dimensions-length_mm">Length in mm</label><input class="input input-number" id="part-dimensions-length_mm" name="dimensions-length_mm" type="text" value="2.0" autocomplete="off"></div>
  </fieldset>
  <div class="actions"><button class="button button-primary" type="submit">Save part</button> <a class="button" href="/parts">Cancel</a></div>
</form>
"##,
    )
}

fn offer_form() -> Document {
    Document::new(
        "/parts/0193f1c0-0000-7000-8000-000000000001/offers/0193f1c1-0000-7000-8000-000000000001",
        "Edit offer",
        r#"
<div class="page-header"><div class="page-title"><h1>Edit offer</h1></div></div>
<form class="form" id="offer-form" method="post" action="/parts/{part}/offers/{offer}" novalidate>
  {hidden}
  <div class="field">
    <label for="offer-supplier">Supplier (required)</label>
    <input class="input" id="offer-supplier" name="supplier" type="text" value="Example Parts" required autocomplete="off" list="offer-supplier-options">
    <datalist id="offer-supplier-options"><option value="Example Parts"></option></datalist>
  </div>
  <div class="actions"><button class="button button-primary" type="submit">Save offer</button></div>
</form>
<div class="actions"><a class="button" href="/parts/{part}/offers/{offer}/remove">Remove offer</a></div>
"#,
    )
}

/// The part form after a revision conflict: nothing is wrong with the location.
fn revision_conflict() -> Document {
    Document::new(
        "/parts/0193f1c0-0000-7000-8000-000000000001",
        "Error: Edit part",
        r##"
<div class="alert alert-danger" id="alert" role="alert" tabindex="-1" autofocus>
  <p class="alert-title">Error: this record was changed while the form was open, and nothing was saved. Compare the fields below. Saving again replaces the stored values.</p>
  <ul><li><a href="#part-location">Location</a></li></ul>
</div>
<div class="page-header"><div class="page-title"><h1>Edit part</h1></div></div>
<form class="form" id="part-form" method="post" action="/parts/{part}" novalidate>
  {hidden}<input type="hidden" name="expected_revision" value="4">
  <div class="field">
    <label for="part-location">Location</label>
    <div class="field-hint" id="part-location-stored">Now stored: <span dir="auto">Drawer B1</span></div>
    <input class="input" id="part-location" name="location" type="text" value="Drawer A3" autocomplete="off" aria-describedby="part-location-stored">
  </div>
  <div class="actions"><button class="button button-primary" type="submit">Save part</button></div>
</form>
"##,
    )
}

const IMPORT_PANELS: &str = r##"
<div class="split">
  <div class="stack">
    <section class="panel" aria-labelledby="import-a-buhin-file-title">
      <div class="panel-header"><h2 id="import-a-buhin-file-title">Import a .buhin file</h2></div>
      <form class="form" id="import-form" method="post" action="/sharing/import" enctype="multipart/form-data" novalidate>
        {csrf}
        <fieldset class="choices"{group}>
          <legend>Parts that already exist</legend>{group_error}
          <div class="choice"><input id="import-on_conflict-skip" name="on_conflict" type="radio" value="skip" checked> <label for="import-on_conflict-skip">Keep my version</label></div>
          <div class="choice"><input id="import-on_conflict-replace" name="on_conflict" type="radio" value="replace"> <label for="import-on_conflict-replace">Replace the description, parameters and notes with those in the file. This cannot be undone.</label></div>
        </fieldset>
        <div class="choice">{box_error}<input id="import-stock" name="stock" type="checkbox" value="apply"{box}> <label for="import-stock">Add the stock in the file (new parts only)</label></div>
        <div class="field"><label for="import-file">File (required)</label><p class="field-hint" id="import-file-hint">At most 256 MiB.</p><input class="input" id="import-file" name="file" type="file" accept=".buhin" required aria-describedby="import-file-hint"></div>
        <div class="actions"><button class="button button-primary" type="submit">Import file</button><button class="button" type="submit" formaction="/sharing/check">Check file</button></div>
      </form>
    </section>
  </div>
  <div class="stack">
    <section class="panel" aria-labelledby="export-a-buhin-file-title">
      <div class="panel-header"><h2 id="export-a-buhin-file-title">Export a .buhin file</h2></div>
      <form class="form" id="export-form" method="get" action="/sharing/export">
        <fieldset class="choices">
          <legend>Parts to export</legend>
          <div class="choice"><input id="export-parts-all" name="parts" type="radio" value="all" checked> <label for="export-parts-all">All parts</label></div>
          <div class="choice"><input id="export-parts-project" name="parts" type="radio" value="project"> <label for="export-parts-project">The parts of a project</label></div>
        </fieldset>
        <div class="field"><label for="export-project">Project</label><select class="input" id="export-project" name="project"><option value="">None</option><option value="lamp" dir="auto">Desk lamp (lamp, archived)</option></select></div>
        <div class="choice"><input id="export-include_stock" name="include_stock" type="checkbox" value="true"> <label for="export-include_stock">Include stock and location</label></div>
        <div class="actions"><button class="button" type="submit">Download .buhin file</button></div>
      </form>
    </section>
  </div>
</div>
"##;

fn sharing() -> Document {
    let panels = ["{group}", "{group_error}", "{box}", "{box_error}"]
        .iter()
        .fold(IMPORT_PANELS.to_owned(), |html, name| {
            html.replace(name, "")
        });
    Document::new(
        "/sharing",
        "Import and export",
        &(r#"<div class="page-header"><div class="page-title"><h1>Import and export</h1></div></div>"#
            .to_owned()
            + &panels),
    )
}

/// An invalid radio group and an invalid checkbox, as in section 3.8.
fn sharing_with_errors() -> Document {
    let panels = IMPORT_PANELS
        .replace("{group}", r#" aria-describedby="import-on_conflict-error""#)
        .replace("{group_error}", r#"<p class="field-error" id="import-on_conflict-error">Error: this value is not one of the options. Choose one of them.</p>"#)
        .replace("{box}", r#" aria-invalid="true" aria-describedby="import-stock-error""#)
        .replace("{box_error}", r#"<p class="field-error" id="import-stock-error">Error: this value is not valid. Tick the box or leave it empty.</p>"#);
    Document::new(
        "/sharing/import",
        "Error: Import and export",
        &(r##"
<div class="alert alert-danger" id="alert" role="alert" tabindex="-1" autofocus>
  <p class="alert-title">Error: nothing was imported. Choose the file again.</p>
  <ul><li><a href="#import-on_conflict-skip">Parts that already exist: choose one of the options.</a></li><li><a href="#import-stock">Stock: tick the box or leave it empty.</a></li></ul>
</div>
<div class="page-header"><div class="page-title"><h1>Import and export</h1></div></div>"##
            .to_owned()
            + &panels),
    )
}

fn confirmation() -> Document {
    let mut document = Document::new(
        "/parts/0193f1c0-0000-7000-8000-000000000001/archive",
        "Archive “10k 0805 1% resistor”?",
        r#"
<nav class="breadcrumbs" aria-label="Breadcrumbs"><ol><li><a href="/parts">Parts</a></li><li><a href="/parts/{part}"><span dir="auto">10k 0805 1% resistor</span></a></li><li aria-current="page">Archive part</li></ol></nav>
<div class="page-header"><div class="page-title"><h1>Archive “<span dir="auto">10k 0805 1% resistor</span>”?</h1></div></div>
<p class="sentence">It disappears from searches and cannot be changed until you restore it. Its stock and history are kept.</p>
<div class="actions">
  <form method="post" action="/parts/{part}/archive">{hidden}<button class="button button-danger" type="submit">Archive part</button></form>
  <a class="button" href="/parts/{part}">Cancel</a>
</div>
"#,
    );
    document.context.confirmation = true;
    document
}

/// The login page, which also answers a request for another page.
fn login(url: &'static str) -> Document {
    let mut document = Document::new(
        url,
        "Log in",
        r#"
<div class="page-header"><div class="page-title"><h1>Log in</h1></div></div>
<form class="form" id="login-form" method="post" action="/login" novalidate>
  {csrf}
  <div class="field"><label for="login-token">Access token (required)</label><p class="field-hint" id="login-token-hint"><code>buhin serve</code> printed it when it started.</p><input class="input" id="login-token" name="token" type="password" value="" required autocomplete="current-password" aria-describedby="login-token-hint"></div>
  <div class="actions"><button class="button button-primary" type="submit">Log in</button></div>
</form>
"#,
    );
    document.context.login = true;
    document
}

fn error_page() -> Document {
    Document::new(
        "/nowhere",
        "Error: Page not found",
        r#"
<div class="alert alert-danger" id="alert" role="alert" tabindex="-1" autofocus><p class="alert-title">Error: there is no page at this address.</p></div>
<div class="page-header"><div class="page-title"><h1>Page not found</h1></div></div>
<div class="actions"><a class="button" href="/">Open dashboard</a></div>
"#,
    )
}

fn new_line() -> Document {
    Document::new(
        "/projects/lamp/bom/new?query=resistor",
        "Add BOM line",
        r#"
<div class="page-header"><div class="page-title"><h1>Add BOM line</h1></div></div>
<form class="filter-form" id="filter-form" method="get" action="/projects/lamp/bom/new">
  <div class="field"><label for="filter-query">Search</label><input class="input" id="filter-query" name="query" type="search" value="resistor"></div>
  <div class="actions"><button class="button" id="filter-submit" type="submit">Search</button></div>
</form>
<p class="sentence">Already in this BOM: “<a href="/projects/lamp/bom/{part}"><span dir="auto">10k 0805 1% resistor</span></a>”. Open its line to change it.</p>
<form class="form" id="line-form" method="post" action="/projects/lamp/bom" novalidate>
  {hidden}
  <div class="field"><label for="line-part_id">Part (required)</label><select class="input" id="line-part_id" name="part_id" required><option value="">Choose a part</option><option value="{part2}" dir="auto">1k resistor (0805)</option><option value="{offer2}" dir="auto">1k resistor (0805)</option></select></div>
  <div class="actions"><button class="button button-primary" type="submit">Save line</button></div>
</form>
"#,
    )
}

/// The same form as the answer to its POST.
fn new_line_after_error() -> Document {
    let mut document = new_line();
    document.context = Page::new("/projects/lamp/bom", "");
    document
}

const LINE_FORM: &str = r#"
<div class="page-header"><div class="page-title"><h1>Edit BOM line</h1></div></div>
<form class="form" id="line-form" method="post" action="/projects/lamp/bom/{part}" novalidate>
  {hidden}
  <dl class="description-list"><div><dt>Part</dt><dd><a href="/parts/{part}"><span dir="auto">10k 0805 1% resistor</span></a></dd></div><div><dt>On hand</dt><dd>250 pcs</dd></div></dl>
  <div class="field"><label for="line-quantity">Quantity for one build (required)</label>{error}<input class="input input-number" id="line-quantity" name="quantity" type="text" inputmode="numeric" value="4" required autocomplete="off"{invalid}></div>
  <div class="field">
    <label for="line-offer_id">Offer</label>
    <p class="field-hint" id="line-offer_id-hint">The pinned offer is retired, so costs use the cheapest one. Saving keeps the pin unless you choose something else.</p>
    <select class="input" id="line-offer_id" name="offer_id" aria-describedby="line-offer_id-hint"><option value="">Cheapest</option><option value="{offer}" dir="auto">Example Parts, C17414</option><option value="{offer2}" dir="auto" selected>Example Shop, example.com/item/7 (retired)</option></select>
  </div>
  <div class="actions"><button class="button button-primary" type="submit">Save line</button></div>
</form>
<div class="actions"><a class="button" href="/projects/lamp/bom/{part}/remove">Remove line</a></div>
"#;

const LINE_URL: &str = "/projects/lamp/bom/0193f1c0-0000-7000-8000-000000000001";

fn edit_line() -> Document {
    let main = LINE_FORM.replace("{error}", "").replace("{invalid}", "");
    Document::new(LINE_URL, "Edit BOM line", &main)
}

fn edit_line_with_error() -> Document {
    let main = LINE_FORM
        .replace("{error}", r#"<p class="field-error" id="line-quantity-error">Error: enter a quantity of 1 or more.</p>"#)
        .replace("{invalid}", r#" aria-invalid="true" aria-describedby="line-quantity-error""#);
    let alert = r##"<div class="alert alert-danger" id="alert" role="alert" tabindex="-1" autofocus><p class="alert-title">Error: the line was not saved.</p><ul><li><a href="#line-quantity">Quantity: enter 1 or more.</a></li></ul></div>"##;
    Document::new(
        LINE_URL,
        "Error: Edit BOM line",
        &(alert.to_owned() + &main),
    )
}

fn stock_of_part() -> Document {
    Document::new(
        "/stock?part=0193f1c0-0000-7000-8000-000000000001",
        "Stock movements",
        r#"
<div class="page-header"><div class="page-title"><h1>Stock movements</h1><p id="list-count" role="status">0 movements</p></div></div>
<div class="stack" id="list">
  <form class="filter-form" id="filter-form" method="get" action="/stock" hx-get="/stock" {hx}>
    <input type="hidden" name="part" value="{part}">
    <dl class="description-list"><div><dt>Part</dt><dd><a href="/parts/{part}"><span dir="auto">10k 0805 1% resistor</span></a></dd></div></dl>
    <div class="field"><label for="filter-project">Project</label><select class="input" id="filter-project" name="project"><option value="">Any project</option></select></div>
    <div class="actions"><button class="button" id="filter-submit" type="submit">Apply</button><a href="/stock">Clear filters</a><span class="list-loading" id="list-loading" aria-hidden="true">Loading…</span></div>
  </form>
  <div class="empty-state"><p>No movement matches.</p><p><a href="/stock">Clear the filters.</a></p></div>
</div>
"#,
    )
}

fn projects() -> Document {
    Document::new(
        "/projects",
        "Projects",
        r#"
<div class="page-header"><div class="page-title"><h1>Projects</h1><p id="list-count" role="status">1 project</p></div></div>
<div class="stack" id="list"><div class="table-scroll" role="region" aria-labelledby="projects-caption" tabindex="0"><table class="table">
  <caption class="visually-hidden" id="projects-caption">Projects</caption>
  <thead><tr><th scope="col">Name</th><th scope="col">Currency</th></tr></thead>
  <tbody><tr><th scope="row"><a href="/projects/lamp"><span dir="auto">Desk lamp</span></a></th><td>USD</td></tr></tbody>
</table></div></div>
"#,
    )
}

/// A project form on which the hostile text is only the value of a control.
fn hostile_form() -> Document {
    let mut document = Document::new(
        "/projects/lamp/edit",
        "Edit project",
        r#"
<div class="page-header"><div class="page-title"><h1>Edit project</h1></div></div>
<form class="form" id="project-form" method="post" action="/projects/lamp" novalidate>
  {hidden}
  <div class="field"><label for="project-name">Name (required)</label><input class="input" id="project-name" name="name" type="text" value="{hostile}" required autocomplete="off"></div>
  <div class="actions"><button class="button button-primary" type="submit">Save project</button></div>
</form>
"#,
    );
    document.context.hostile = true;
    document
}

/// A part whose every text is hostile; the name of its file went through `safe_filename`.
fn hostile_part() -> Document {
    let mut document = part_detail();
    for (from, to) in [
        ("10k 0805 1% resistor", "{hostile}"),
        ("Drawer A3", "{hostile}"),
        ("First line of the notes.", "{hostile}"),
        ("7 inch", r#"&lt;b title=\"x\"&gt;&amp;'"#),
        ("reel-label.png", "{hostile_file}"),
    ] {
        assert!(document.html.contains(from), "{from}");
        document.html = document.html.replace(from, &fill(to));
    }
    document.context.hostile = true;
    document
}

#[test]
fn valid_documents_pass() {
    for document in [
        parts_list(),
        project_detail(),
        part_detail(),
        archived_part(),
        part_form_with_error(),
        offer_form(),
        revision_conflict(),
        sharing(),
        sharing_with_errors(),
        confirmation(),
        login("/login"),
        login("/parts"),
        error_page(),
        new_line(),
        new_line_after_error(),
        edit_line(),
        edit_line_with_error(),
        stock_of_part(),
        projects(),
        hostile_form(),
        hostile_part(),
    ] {
        assert_page_ok(&document.page(&document.html));
    }
}

#[test]
fn p1_no_styles_and_no_scripts() {
    let list = parts_list();
    for markup in [
        r#"<p style="color: red">Red</p>"#,
        r#"<p onclick="go()">Go</p>"#,
        r#"<p onmouseover="go()">Go</p>"#,
        r#"<p ONFOCUS="go()">Go</p>"#,
        r#"<p hx-on:click="go()">Go</p>"#,
        r#"<p data-hx-on:click="go()">Go</p>"#,
        "<style></style>",
        r#"<script src="/static/htmx.min.js" defer></script>"#,
    ] {
        breaks_with(&["P1"], &list, markup);
    }
    let script = r#"<script src="/static/htmx.min.js" defer></script>"#;
    for other in [
        "",
        r#"<script src="/static/htmx.min.js" defer>go()</script>"#,
        r#"<script src="/static/htmx.min.js"></script>"#,
        r#"<script src="/static/other.js" defer></script>"#,
    ] {
        breaks(&["P1"], &list, &[(script, other)]);
    }
}

#[test]
fn p2_language_and_title() {
    let list = parts_list();
    breaks(&["P2"], &list, &[(r#"<html lang="en">"#, "<html>")]);
    breaks(&["P2"], &list, &[(r#"lang="en""#, r#"lang="de""#)]);
    let title = "<title>Parts · Buhin</title>";
    for other in [
        "",
        "<title>Parts · Buhin</title><title>Parts · Buhin</title>",
        "<title> · Buhin</title>",
        "<title></title>",
        "<title>Parts - Buhin</title>",
    ] {
        breaks(&["P2"], &list, &[(title, other)]);
    }
}

#[test]
fn p3_main_and_h1() {
    let list = parts_list();
    breaks(&["P3"], &list, &[("</main>", "</main><main></main>")]);
    // With the right id, the second one also breaks P11.
    breaks(
        &["P3", "P11"],
        &list,
        &[("</main>", r#"</main><main id="main"></main>"#)],
    );
    breaks(
        &["P3"],
        &error_page(),
        &[("<main ", "<div "), ("</main>", "</div>")],
    );
    breaks(
        &["P3"],
        &list,
        &[
            (r#"<main id="main""#, "<main"),
            (
                r#"<div class="page-header">"#,
                r#"<div id="main" class="page-header">"#,
            ),
        ],
    );
    breaks(&["P3"], &list, &[("<h1>Parts</h1>", "<p>Parts</p>")]);
    breaks(&["P3"], &list, &[("<h1>Parts</h1>", "<h1> </h1>")]);
    breaks_with(&["P3"], &list, "<h1>Parts</h1>");
    breaks(
        &["P3"],
        &list,
        &[
            ("<h1>Parts</h1>", ""),
            ("</header>", "</header><h1>Parts</h1>"),
        ],
    );
}

#[test]
fn p4_navigation() {
    let list = parts_list();
    breaks(
        &["P4"],
        &list,
        &[
            (r#"<nav class="site-nav" aria-label="Main">"#, "<div>"),
            ("</nav>\n  </header>", "</div></header>"),
        ],
    );
    for label in ["", r#" aria-label=" ""#, r#" aria-label="Main""#] {
        let nav = format!(r#"<nav class="pagination"{label}>"#);
        breaks(
            &["P4"],
            &list,
            &[(r#"<nav class="pagination" aria-label="Pages">"#, &nav)],
        );
    }
    breaks(
        &["P4"],
        &login("/login"),
        &[(
            "</header>",
            r#"<nav class="site-nav" aria-label="Main"><a href="/">Dashboard</a></nav></header>"#,
        )],
    );
}

#[test]
fn p5_skip_link() {
    let list = parts_list();
    let link = r##"<a class="skip-link" href="#main">Skip to content</a>"##;
    breaks(&["P5"], &list, &[(link, "")]);
    for before in [
        r#"<p tabindex="0">First</p>"#,
        r#"<a href="/">First</a>"#,
        r#"<button type="submit">First</button>"#,
        "<details><summary>First</summary></details>",
    ] {
        breaks(&["P5"], &list, &[(link, &format!("{before}{link}"))]);
    }
    // A control there is also without a label and outside a form.
    for before in [
        r#"<input type="text">"#,
        "<select></select>",
        "<textarea></textarea>",
    ] {
        breaks(
            &["P5", "P7", "P21"],
            &list,
            &[(link, &format!("{before}{link}"))],
        );
    }
    let elsewhere = link.replace("#main", "#list");
    breaks(&["P5"], &list, &[(link, &elsewhere)]);
    // Neither a hidden input nor `tabindex="-1"` is focusable with the keyboard.
    breaks(
        &[],
        &list,
        &[(
            link,
            &format!(r#"<input type="hidden"><p tabindex="-1">First</p>{link}"#),
        )],
    );
    // A page on which nothing can have the focus.
    let empty = r#"<html lang="en"><title>Empty · Buhin</title>"#;
    let violations = check_page(&Page::new("/", empty));
    assert!(rules(&violations).contains("P5"), "{violations:?}");
}

#[test]
fn p6_headings() {
    let project = project_detail();
    breaks(
        &["P6"],
        &project,
        &[(
            r#"tabindex="-1">"#,
            r#"tabindex="-1"><h2 id="early-title">Early</h2>"#,
        )],
    );
    for level in 3..=6 {
        breaks_with(&["P6"], &project, &format!("<h{level}>Deeper</h{level}>"));
    }
}

#[test]
fn p7_labels() {
    let project = project_detail();
    let label = r#"<label for="take-builds">Builds (required)</label>"#;
    for other in [
        "<span>Builds (required)</span>",
        r#"<label for="take-builds"> </label>"#,
        r#"<label for="take-builds">Builds</label><label for="take-builds">Again</label>"#,
    ] {
        breaks(&["P7"], &project, &[(label, other)]);
    }
    for control in [
        r#"<label for="part-params">Parameters</label>"#,
        r#"<label for="part-name">Name (required)</label>"#,
    ] {
        breaks(&["P7"], &part_form_with_error(), &[(control, "")]);
    }
    breaks(
        &["P7"],
        &part_detail(),
        &[(r#"<label for="stock-project">Project</label>"#, "")],
    );
    let sharing = sharing();
    let legend = "<legend>Parts to export</legend>";
    for other in [
        "",
        "<legend> </legend>",
        "<p>First</p><legend>Parts to export</legend>",
    ] {
        breaks(&["P7"], &sharing, &[(legend, other)]);
    }
    breaks(
        &["P7"],
        &sharing,
        &[(
            r#"<div class="choice"><input id="export-parts-project" name="parts" type="radio" value="project"> <label for="export-parts-project">The parts of a project</label></div>
        </fieldset>"#,
            r#"</fieldset><div class="choice"><input id="export-parts-project" name="parts" type="radio" value="project"> <label for="export-parts-project">The parts of a project</label></div>"#,
        )],
    );
}

#[test]
fn p8_images() {
    let part = part_detail();
    let alt = r#" alt="Preview of reel-label.png""#;
    breaks(&["P8"], &part, &[(alt, "")]);
    breaks(&["P8"], &part, &[(alt, r#" alt="""#)]);
    breaks(&["P8"], &part, &[(alt, r#" alt=" ""#)]);
    breaks(
        &["P8"],
        &part,
        &[(
            r#"/static/logo.svg" alt="""#,
            r#"/static/logo.svg" alt="Buhin""#,
        )],
    );
    // The logo needs no text only where its name stands beside it.
    breaks_with(&["P8"], &part, r#"<img src="/static/logo.svg" alt="">"#);
    breaks_with(
        &["P8"],
        &part,
        r#"<img class="site-logo" src="/static/other.svg" alt="">"#,
    );
}

#[test]
fn p9_buttons_and_links() {
    let list = parts_list();
    let button = r#"<button class="button" id="filter-submit" type="submit">Search</button>"#;
    for other in [
        r#"<button class="button" id="filter-submit" type="submit"> </button>"#,
        r#"<button class="button" id="filter-submit">Search</button>"#,
        r#"<button class="button" id="filter-submit" type="button">Search</button>"#,
    ] {
        breaks(&["P9"], &list, &[(button, other)]);
    }
    breaks_with(
        &["P9"],
        &list,
        r#"<a href="/parts"><span aria-hidden="true"><i>▲</i></span></a>"#,
    );
    // Only what is hidden inside the link counts, not what hides the link.
    breaks_with(
        &[],
        &list,
        r#"<p aria-hidden="true"><a href="/parts">Parts</a></p>"#,
    );
}

#[test]
fn p10_tabindex_and_autofocus() {
    let list = parts_list();
    for tabindex in ["1", "2", "-2"] {
        breaks_with(
            &["P10"],
            &list,
            &format!(r#"<p tabindex="{tabindex}">First</p>"#),
        );
    }
    breaks(
        &["P10"],
        &list,
        &[(r#"type="search""#, r#"type="search" autofocus"#)],
    );
    // The second `autofocus` needs a second alert, which breaks P20.
    breaks_with(
        &["P10", "P20"],
        &part_detail(),
        r#"<div class="alert alert-info" tabindex="-1" autofocus><p>Again</p></div>"#,
    );
}

#[test]
fn p11_ids() {
    let list = parts_list();
    breaks_with(&["P11"], &list, r#"<p id="list-count">Again</p>"#);
    // An id that does not exist, for each attribute that names one.
    breaks_with(&["P11"], &list, r#"<label for="lost">Lost</label>"#);
    breaks_with(&["P11"], &list, r#"<p aria-labelledby="lost">Lost</p>"#);
    breaks_with(
        &["P11"],
        &list,
        r#"<p aria-describedby="list lost">Lost</p>"#,
    );
    breaks_with(&["P11"], &list, r##"<a href="#lost">Lost</a>"##);
    breaks(
        &["P11"],
        &offer_form(),
        &[(r#"<datalist id="offer-supplier-options">"#, "<datalist>")],
    );
    breaks(&["P11"], &list, &[(r#"id="list-count""#, "")]);
    breaks(&["P11"], &list, &[(r#"id="list-loading""#, "")]);
    // P12 fixes the values of these two, so another id breaks it as well.
    for attr in ["hx-target", "hx-select"] {
        let (from, to) = (
            format!(r##"{attr}="#list""##),
            format!(r##"{attr}="#lost""##),
        );
        breaks(&["P11", "P12"], &list, &[(&from, &to)]);
    }

    let part = part_detail();
    let title = r#"<h2 id="files-title">"#;
    for other in [r#"<h2 id="file-title">"#, "<h2>"] {
        breaks(
            &["P11"],
            &part,
            &[(r#" aria-labelledby="files-title""#, ""), (title, other)],
        );
    }
    breaks_with(&["P11"], &part, r#"<h2 id="-title"> </h2>"#);
    let caption = "stock-movements-newest-first-caption";
    breaks(
        &["P11"],
        &part,
        &[
            (
                r#"aria-labelledby="stock-movements-caption""#,
                &format!(r#"aria-labelledby="{caption}""#),
            ),
            (
                r#"id="stock-movements-caption""#,
                &format!(r#"id="{caption}""#),
            ),
        ],
    );
}

#[test]
fn p12_htmx() {
    let list = parts_list();
    for (from, to) in [
        (r#"hx-swap="outerHTML""#, r#"hx-swap="innerHTML""#),
        (r#"hx-get="/parts""#, r#"hx-get="/parts?page=2""#),
        (r#"hx-push-url="true""#, ""),
        (r#"hx-get="/parts""#, ""),
        (r#"hx-get="/parts""#, r#"hx-get="/parts" hx-boost="true""#),
        (
            r#"hx-get="/parts""#,
            r#"hx-get="/parts" data-hx-get="/parts""#,
        ),
    ] {
        breaks(&["P12"], &list, &[(from, to)]);
    }
    breaks_with(&["P12"], &list, r#"<p data-hx-get="/parts">Parts</p>"#);
    breaks_with(
        &["P12"],
        &list,
        r#"<form method="get" action="/parts" hx-get="/parts" {hx}><button type="submit">Search</button></form>"#,
    );
    // Error summaries and htmx exclude each other.
    breaks_with(
        &["P12"],
        &list,
        r#"<div class="alert alert-danger" id="alert"><p>Error: no.</p></div>"#,
    );

    let project = project_detail();
    breaks(
        &["P12"],
        &project,
        &[(
            r#"hx-get="/projects/lamp?sort=part&amp;dir=desc""#,
            r#"hx-get="/projects/lamp?sort=part""#,
        )],
    );
    let link = r#"<a href="/projects/lamp" hx-get="/projects/lamp" {hx}>Reload</a>"#;
    let in_list = r#"<dl class="description-list">"#;
    breaks(
        &["P12"],
        &project,
        &[(in_list, &format!("{link}{in_list}"))],
    );
    let post = r#"<form method="post" action="/projects/lamp/restore" hx-get="/projects/lamp/restore" {hx}>{hidden}<button type="submit">Restore project</button></form>"#;
    breaks(
        &["P12"],
        &project,
        &[(in_list, &format!("{post}{in_list}"))],
    );
    breaks_with(
        &["P12"],
        &project,
        &format!(
            r#"<div role="region" tabindex="0"><table><caption id="more-caption">More</caption><tr><th scope="col">{link}</th></tr></table></div>"#
        ),
    );
}

#[test]
fn p13_classes() {
    breaks_with(
        &["P13"],
        &parts_list(),
        r#"<p class="sentence shiny">Shiny</p>"#,
    );
}

#[test]
fn p14_forbidden_elements_and_attributes() {
    let list = parts_list();
    for element in [
        "iframe", "object", "svg", "font", "center", "noscript", "template",
    ] {
        breaks_with(&["P14"], &list, &format!("<{element}></{element}>"));
    }
    breaks_with(&["P14"], &list, "<embed>");
    for attr in [
        "disabled",
        "aria-disabled",
        "readonly",
        "placeholder",
        "target",
        "form",
        "align",
        "bgcolor",
        "width",
        "height",
    ] {
        breaks_with(&["P14"], &list, &format!(r#"<p {attr}="1">Text</p>"#));
    }
    let input = r#"name="min" type="text""#;
    for other in [
        r#"name="min" type="number""#,
        r#"name="min" type="NUMBER""#,
        r#"name="min" type="text" inputmode="decimal""#,
    ] {
        breaks(&["P14"], &list, &[(input, other)]);
    }
}

#[test]
fn p15_hidden_fields() {
    let form = hostile_form();
    breaks(&["P15"], &form, &[("{csrf}", "")]);
    breaks(
        &["P15"],
        &form,
        &[(
            "{csrf}",
            r#"<div class="field"><label for="project-csrf">Token</label><input class="input" id="project-csrf" name="csrf" type="text" value="example"></div>"#,
        )],
    );
    let key = r#"<input type="hidden" name="idempotency_key" value="example">"#;
    breaks(&["P15"], &form, &[(key, "")]);
    breaks(
        &["P15"],
        &form,
        &[(
            key,
            r#"<div class="field"><label for="project-idempotency_key">Key</label><input class="input" id="project-idempotency_key" name="idempotency_key" type="text" value="example"></div>"#,
        )],
    );
    // The letter case of a type does not matter.
    breaks(
        &[],
        &form,
        &[(
            "{csrf}",
            r#"<input type="HIDDEN" name="csrf" value="example">"#,
        )],
    );
    breaks(
        &["P15"],
        &form,
        &[(
            "</form>",
            r#"<form method="get" action="/parts"></form></form>"#,
        )],
    );
    // Directly in a table the parser reports the inner form with another error.
    breaks(
        &["P15"],
        &form,
        &[(
            "</form>",
            r#"<div role="region" tabindex="0"><table><caption id="more-caption">More</caption><form method="get" action="/parts"></form></table></div></form>"#,
        )],
    );
    // Uploads and the login have no key, whatever the control.
    let with_key = format!("{{csrf}}{key}");
    breaks(&["P15"], &sharing(), &[("{csrf}", &with_key)]);
    breaks(&["P15"], &login("/login"), &[("{csrf}", &with_key)]);
    let checkbox = r#"{csrf}<input id="import-idempotency_key" name="idempotency_key" type="checkbox" value="example"> <label for="import-idempotency_key">Key</label>"#;
    breaks(&["P15"], &sharing(), &[("{csrf}", checkbox)]);
    // Letter case does not change the encoding, and a file without it is not sent.
    let encoding = r#"enctype="multipart/form-data""#;
    let upper = r#"enctype="MULTIPART/form-data""#;
    let part = part_detail();
    let button = r#"<button class="button" type="submit">Add file"#;
    let keyed = format!("{key}{button}");
    breaks(&[], &part, &[(encoding, upper)]);
    breaks(&["P15"], &part, &[(encoding, upper), (button, &keyed)]);
    for other in ["", r#"enctype="text/plain""#] {
        breaks(&["P15"], &part, &[(encoding, other)]);
        breaks(&["P15"], &part, &[(encoding, other), (button, &keyed)]);
    }
    let file = r#"name="file" type="file""#;
    breaks(
        &["P15"],
        &part,
        &[
            (encoding, ""),
            (button, &keyed),
            (file, r#"name="file" type="FILE""#),
        ],
    );
    // Without the encoding the only error is that, not a missing key.
    let html = part.with(&[(encoding, "")]);
    assert_eq!(check_page(&part.page(&html)).len(), 1);
    // The encoding alone makes a form an upload.
    breaks(
        &["P15"],
        &form,
        &[("novalidate", &format!("{upper} novalidate"))],
    );
    // A button cannot make a write without these fields of a GET form.
    breaks_with(
        &["P22"],
        &parts_list(),
        r#"<form method="get" action="/parts"><button type="submit" formmethod="post">Go</button></form>"#,
    );
}

#[test]
fn p16_addresses_of_links() {
    let list = parts_list();
    for href in [
        "//example.com",
        r"/\example.com",
        "/\t/example.com",
        "/ /example.com",
        "/\u{1}/example.com",
        " /parts",
        "\u{1}/parts",
        " https://example.com",
        "\u{1}https://example.com",
        "javascript:go()",
        "ftp://example.com",
        "parts",
        "",
    ] {
        breaks_with(
            &["P16"],
            &list,
            &format!(r#"<a href="{href}" rel="noopener noreferrer">Go</a>"#),
        );
    }
    for rel in ["", r#" rel="noopener""#] {
        breaks_with(
            &["P16"],
            &list,
            &format!(r#"<a href="https://example.com"{rel}>Example</a>"#),
        );
    }
    breaks_with(
        &[],
        &list,
        r#"<a href="http://example.com" rel="noopener noreferrer">Example</a>"#,
    );
    breaks_with(
        &["P16"],
        &list,
        r#"<map name="more"><area href="https://example.com" rel="noopener noreferrer" alt="Example"></map>"#,
    );
    for element in [
        r#"<link href="https://example.com" rel="noopener noreferrer">"#,
        r#"<base href="https://example.com/" rel="noopener noreferrer">"#,
        r#"<base href="/parts">"#,
    ] {
        breaks(
            &["P16"],
            &list,
            &[("</head>", &format!("{element}</head>"))],
        );
    }
    breaks_with(
        &[],
        &list,
        r#"<a href="/parts/{part}#change-stock-title">Change stock</a>"#,
    );
}

#[test]
fn p17_tables() {
    let projects = projects();
    let region = r#"<div class="table-scroll" role="region" aria-labelledby="projects-caption" tabindex="0">"#;
    for other in [
        r#"<div class="table-scroll" aria-labelledby="projects-caption" tabindex="0">"#,
        r#"<div class="table-scroll" role="region" aria-labelledby="projects-caption">"#,
    ] {
        breaks(&["P17"], &projects, &[(region, other)]);
    }
    let caption = r#"<caption class="visually-hidden" id="projects-caption">Projects</caption>"#;
    let labelled = r#" aria-labelledby="projects-caption""#;
    for other in ["", "<caption> </caption>"] {
        breaks(&["P17"], &projects, &[(caption, other), (labelled, "")]);
    }
    let header = r#"<th scope="col">Currency</th>"#;
    for other in ["<th>Currency</th>", r#"<th scope="column">Currency</th>"#] {
        breaks(&["P17"], &projects, &[(header, other)]);
    }
}

#[test]
fn p18_invalid_controls() {
    let form = part_form_with_error();
    // Without its message the control has no error to name. The message alone breaks P24.
    let error = r#"<p class="field-error" id="part-name-error">Error: enter a name.</p>"#;
    let described = r#" aria-describedby="part-name-hint part-name-error""#;
    breaks(&["P18"], &form, &[(error, ""), (described, "")]);
    breaks(
        &["P18"],
        &form,
        &[
            (error, ""),
            (described, r#" aria-describedby="part-name-hint""#),
        ],
    );
    breaks(
        &["P18"],
        &form,
        &[(r#"class="alert alert-danger""#, r#"class="alert""#)],
    );
    breaks(
        &["P18"],
        &form,
        &[(r##"href="#part-name""##, r##"href="#part-params""##)],
    );
    breaks(
        &["P18"],
        &form,
        &[("<title>Error: Add part", "<title>Add part")],
    );
}

#[test]
fn p19_hostile_text() {
    let form = hostile_form();
    let sentence = |text: &str| format!(r#"<p class="sentence">{text}</p>"#);
    breaks_with(&[], &form, &sentence("{hostile}"));
    // Not escaped, which also leaves an element open (P15), escaped twice, and only the
    // brackets escaped twice.
    breaks_with(&["P15", "P19"], &form, &sentence(r#"<b title="x">&'"#));
    breaks_with(
        &["P19"],
        &form,
        &sentence("&amp;lt;b title=&amp;quot;x&amp;quot;&amp;gt;&amp;amp;'"),
    );
    breaks_with(
        &["P19"],
        &form,
        &sentence("&amp;lt;b title=&quot;x&quot;&amp;gt;&amp;'"),
    );
    // The quote in the text ends the attribute, which is also a parse error (P15).
    breaks(
        &["P15", "P19"],
        &form,
        &[(r#"value="{hostile}""#, r#"value="<b title="x">&amp;'""#)],
    );
    let part = hostile_part();
    breaks(
        &["P19"],
        &part,
        &[(
            r#"alt="Preview of {hostile_file}""#,
            r#"alt="Preview of &amp;lt;b title=""#,
        )],
    );
    // A page that should show the text and does not.
    breaks(&["P19"], &form, &[("{hostile}", "Desk lamp")]);
    // `<b>` is never allowed, whatever the test data.
    breaks_with(&["P19"], &parts_list(), "<b>Bold</b>");
}

#[test]
fn p20_one_primary_button_and_one_alert() {
    let list = parts_list();
    breaks_with(
        &["P20"],
        &list,
        r#"<a class="button button-primary" href="/parts/new">Add part</a>"#,
    );
    breaks_with(
        &["P20"],
        &list,
        r#"<a class="button button-danger" href="/parts">Danger</a>"#,
    );
    breaks_with(
        &["P20"],
        &archived_part(),
        r#"<div class="alert alert-info"><p>Again</p></div>"#,
    );
    let confirmation = confirmation();
    breaks(
        &["P20"],
        &confirmation,
        &[(r#"class="button button-danger""#, r#"class="button""#)],
    );
    for class in ["button button-danger", "button button-primary"] {
        breaks(
            &["P20"],
            &confirmation,
            &[(r#"class="button" "#, &format!(r#"class="{class}" "#))],
        );
    }
}

#[test]
fn p21_ids_of_forms_and_controls() {
    let project = project_detail();
    let form = r#"id="take-form""#;
    for other in ["", r#"id="use-form""#, r#"id="take""#] {
        breaks(&["P21"], &project, &[(form, other)]);
    }
    // The ids agree with each other, but the prefix is not one of section 3.7.
    breaks(
        &["P21"],
        &project,
        &[
            (form, r#"id="use-form""#),
            (r#"for="take-builds""#, r#"for="use-builds""#),
            (r#"id="take-builds""#, r#"id="use-builds""#),
            (r#"for="take-partial""#, r#"for="use-partial""#),
            (r#"id="take-partial""#, r#"id="use-partial""#),
        ],
    );
    let field = |id: &str, name: &str| {
        format!(
            r#"<label for="{id}">Builds (required)</label><input class="input input-number" id="{id}" name="{name}""#
        )
    };
    let builds = field("take-builds", "builds");
    breaks(
        &["P21"],
        &project,
        &[(&builds, &field("filter-count", "builds"))],
    );
    breaks(
        &["P21"],
        &project,
        &[(&builds, &field("take-builds", "count"))],
    );
    // A control without a name is not sent, whatever its id.
    let nameless = field("take-", "");
    for other in [&nameless, &nameless.replace(" name=\"\"", "")] {
        breaks(&["P21"], &project, &[(&builds, other)]);
    }
    // The letter case of a type does not matter.
    breaks(
        &[],
        &sharing(),
        &[(r#"type="radio" value="all""#, r#"type="RADIO" value="all""#)],
    );
    breaks(
        &["P21"],
        &sharing(),
        &[(
            r#"<input id="export-parts-all" name="parts" type="radio" value="all" checked> <label for="export-parts-all">"#,
            r#"<input id="export-parts" name="parts" type="radio" value="all" checked> <label for="export-parts">"#,
        )],
    );
    breaks(
        &["P21"],
        &part_detail(),
        &[(
            r#"<div class="actions"><button class="button" type="submit">Add file"#,
            r#"<label for="file-kind">Kind</label><input id="file-kind" name="kind" type="text"><div class="actions"><button class="button" type="submit">Add file"#,
        )],
    );
    breaks_with(
        &["P21"],
        &projects(),
        r#"<label for="filter-status">Status</label><input id="filter-status" name="status" type="text">"#,
    );
}

#[test]
fn p22_addresses_and_parameters() {
    let project = project_detail();
    let take = r#"action="/projects/lamp/take""#;
    for other in [
        r#"action="/projects/lamp/use""#,
        r#"action="/projects/lamp/take?builds=1""#,
        r#"action="/projects/lamp/edit""#,
        "",
    ] {
        breaks(&["P22"], &project, &[(take, other)]);
    }
    let list = parts_list();
    for form in [
        r#"method="get" action="/parts/{part}/stock""#,
        r#"method="dialog" action="/parts""#,
    ] {
        breaks_with(
            &["P22"],
            &list,
            &format!(r#"<form {form}><button type="submit">Go</button></form>"#),
        );
    }
    let sharing = sharing();
    let check = r#"formaction="/sharing/check""#;
    for other in [
        r#"formaction="/sharing/inspect""#,
        r#"formaction="/parts""#,
        r#"formaction="/sharing/check" formmethod="get""#,
        r#"formaction="/sharing/check" formmethod="post""#,
        r#"formaction="/sharing/check" formenctype="multipart/form-data""#,
    ] {
        breaks(&["P22"], &sharing, &[(check, other)]);
    }
    // It would make an upload of a form with a key.
    breaks(
        &["P22"],
        &project,
        &[(
            r#"<button class="button" type="submit">Take"#,
            r#"<button class="button" type="submit" formenctype="multipart/form-data">Take"#,
        )],
    );
    let export = r#"<button class="button" type="submit">Download"#;
    for attr in [
        r#"formmethod="post""#,
        r#"formaction="/stock""#,
        r#"formaction="/sharing/check""#,
        r#"name="go""#,
    ] {
        let other = format!(r#"<button class="button" type="submit" {attr}>Download"#);
        breaks(&["P22"], &sharing, &[(export, &other)]);
    }
    breaks_with(
        &["P22"],
        &sharing,
        r#"<button type="submit" formaction="/sharing/check">Go</button>"#,
    );
    for href in [
        "/parts/{part}/stock",
        "/sharing/import",
        "/parts/17",
        "/parts/0193f1c0-0000-7000-8000-00000000000g",
        "/parts/0193f1c000007000800000000000-0001",
        "/parts/{part}/",
        "/projects/Lamp",
        "/projects/desk--lamp",
        "/nowhere",
        "/static/other.css",
        "/stock?query=10k",
        "/parts?query=10k&amp;sort=name",
        "/suppliers?notice=saved",
        "/static/buhin.css?page=1",
    ] {
        breaks_with(&["P22"], &list, &format!(r#"<a href="{href}">Go</a>"#));
    }
    let project_path = format!("/projects/{}", "a".repeat(65));
    breaks_with(
        &["P22"],
        &list,
        &format!(r#"<a href="{project_path}">Go</a>"#),
    );
}

#[test]
fn p23_optional_cells() {
    breaks(
        &["P23"],
        &projects(),
        &[("<td>USD</td>", r#"<td class="cell-optional">USD</td>"#)],
    );
    breaks(
        &["P23"],
        &part_detail(),
        &[(
            r#"<td class="cell-number">+100"#,
            r#"<td class="cell-number cell-optional">+100"#,
        )],
    );
}

#[test]
fn p24_errors_of_fields() {
    let form = part_form_with_error();
    for id in ["", r#" id="part-params-error""#] {
        breaks_with(
            &["P24"],
            &form,
            &format!(r#"<p class="field-error"{id}>Error: no.</p>"#),
        );
    }
    breaks(&["P24"], &form, &[(r#" aria-invalid="true""#, "")]);
    let sharing = sharing_with_errors();
    let link = r##"<a href="#import-on_conflict-skip">"##;
    for other in [
        r#"<a href="/sharing">"#,
        r##"<a href="#import-on_conflict-replace">"##,
    ] {
        breaks(&["P24"], &sharing, &[(link, other)]);
    }
    let group = r#"class="choices" aria-describedby="import-on_conflict-error""#;
    for other in [
        r#"class="choices""#,
        r#"class="field-group" aria-describedby="import-on_conflict-error""#,
    ] {
        breaks(&["P24"], &sharing, &[(group, other)]);
    }
}

#[test]
fn p25_archived_records() {
    let archived = archived_part();
    for action in ["stock", "restore"] {
        breaks_with(
            &["P25"],
            &archived,
            &format!(
                r#"<form method="post" action="/parts/{{part}}/{action}">{{hidden}}<button type="submit">Go</button></form>"#
            ),
        );
    }
    // Only the record itself can be restored.
    let restore = r#"action="/parts/{part}/restore""#;
    for other in ["/parts/{part2}/restore", "/projects/lamp/restore"] {
        let other = format!(r#"action="{other}""#);
        breaks(&["P25"], &archived, &[(restore, &other)]);
    }
    // The page of the record also answers a write that it refuses.
    for (path, action) in [
        ("/parts/{part}/stock", "/parts/{part}/restore"),
        ("/projects/lamp/bom/{part}", "/projects/lamp/restore"),
    ] {
        let html = archived.with(&[(restore, &format!(r#"action="{action}""#))]);
        assert_page_ok(&Page {
            archived: true,
            ..Page::new(&fill(path), &html)
        });
    }
    // A button cannot make another write of the restore form or of a GET form.
    let button = r#"<button class="button" type="submit">Restore part"#;
    breaks(
        &["P22"],
        &archived,
        &[(
            button,
            r#"<button class="button" type="submit" formaction="/parts/{part}/stock">Restore part"#,
        )],
    );
    breaks_with(
        &["P22"],
        &archived,
        r#"<form method="get" action="/parts"><button type="submit" formmethod="post" formaction="/parts/{part}/stock">Go</button></form>"#,
    );
}

#[test]
fn p26_parts_with_a_line() {
    for document in [new_line(), new_line_after_error()] {
        breaks(
            &["P26"],
            &document,
            &[(r#"<option value="{part2}""#, r#"<option value="{part}""#)],
        );
    }
}

#[test]
fn p27_part_before_the_first_field() {
    let part = r#"<div><dt>Part</dt><dd><a href="/parts/{part}"><span dir="auto">10k 0805 1% resistor</span></a></dd></div>"#;
    let moved = format!(r#"<dl class="description-list">{part}</dl></form>"#);
    // Also when the form is shown again after an error.
    for document in [edit_line(), edit_line_with_error()] {
        for other in ["", "<div><dt>Part</dt><dd></dd></div>"] {
            breaks(&["P27"], &document, &[(part, other)]);
        }
        breaks(&["P27"], &document, &[(part, ""), ("</form>", &moved)]);
    }
    let stock = stock_of_part();
    for document in [edit_line(), stock_of_part()] {
        breaks(
            &["P27"],
            &document,
            &[(r#"<dl class="description-list">"#, "<dl>")],
        );
    }
    breaks(&["P27"], &stock, &[("<dt>Part</dt>", "<dt>Name</dt>")]);
    // Without the filter, or with one that is not an id, there is no list.
    for url in ["/stock", "/stock?part=resistor", "/stock?project=lamp"] {
        let html = stock.with(&[("<dt>Part</dt>", "<dt>Name</dt>")]);
        assert_page_ok(&Page::new(url, &html));
    }
}

#[test]
fn p31_confirmation_pages() {
    let page = confirmation();
    let post = |action: &str| {
        format!(
            r#"<form method="post" action="{action}">{{hidden}}<button type="submit">Go</button></form>"#
        )
    };
    breaks_with(&["P31"], &page, &post("/parts/{part}/archive"));
    // Neither a GET form to its own address nor any form to that of another confirmation.
    for form in [
        r#"method="get" action="/parts/{part}/archive""#,
        r#"method="get" action="/parts/{part2}/archive""#,
        r#"action="/projects/lamp/archive""#,
    ] {
        breaks_with(
            &["P31"],
            &page,
            &format!(r#"<form {form}><button type="submit">Go</button></form>"#),
        );
    }
    breaks(
        &["P31"],
        &page,
        &[(
            r#"action="/parts/{part}/archive""#,
            r#"action="/parts/{part}/restore""#,
        )],
    );
    // A link in place of the form.
    breaks(
        &["P31"],
        &page,
        &[(
            r#"<form method="post" action="/parts/{part}/archive">{hidden}<button class="button button-danger" type="submit">Archive part</button></form>"#,
            r#"<a class="button button-danger" href="/parts">Archive part</a>"#,
        )],
    );
    breaks(&["P31"], &page, &[(">Cancel</a>", ">Back</a>")]);
    breaks(
        &["P31"],
        &page,
        &[(
            r#"<a class="button" href="/parts/{part}">"#,
            r#"<a class="button" href="/parts">"#,
        )],
    );
    for action in [
        "/parts/{part}/archive",
        "/parts/{part}/offers/{offer}/remove",
        "/parts/{part}/attachments/{file}/remove",
        "/projects/lamp/archive",
        "/projects/lamp/bom/{part}/remove",
    ] {
        breaks_with(&["P31"], &part_detail(), &post(action));
    }
    // P22 keeps a button from posting to such an address, or elsewhere from this page.
    breaks(
        &["P22"],
        &page,
        &[(
            r#"<button class="button button-danger" type="submit">"#,
            r#"<button class="button button-danger" type="submit" formaction="/parts/{part}/stock">"#,
        )],
    );
    breaks_with(
        &["P22"],
        &part_detail(),
        r#"<form method="post" action="/parts/{part}/restore">{hidden}<button type="submit" formaction="/parts/{part}/archive">Go</button></form>"#,
    );
    // The flag on a page that is not a confirmation.
    let mut elsewhere = confirmation();
    elsewhere.context.path = "/parts";
    breaks(
        &["P31"],
        &elsewhere,
        &[(r#"action="/parts/{part}/archive""#, r#"action="/parts""#)],
    );
}

/// Section 5.4: where "Cancel" leads from each confirmation page.
#[test]
fn cancel_leads_to_the_page_with_the_link() {
    for (path, target) in [
        ("/parts/{part}/archive", "/parts/{part}"),
        ("/projects/lamp/archive", "/projects/lamp"),
        (
            "/parts/{part}/offers/{offer}/remove",
            "/parts/{part}/offers/{offer}",
        ),
        (
            "/projects/lamp/bom/{part}/remove",
            "/projects/lamp/bom/{part}",
        ),
        ("/parts/{part}/attachments/{file}/remove", "/parts/{part}"),
    ] {
        let document = confirmation();
        let html = document.with(&[
            (
                r#"action="/parts/{part}/archive""#,
                &format!(r#"action="{path}""#),
            ),
            (
                r#"<a class="button" href="/parts/{part}">"#,
                &format!(r#"<a class="button" href="{target}">"#),
            ),
        ]);
        assert_page_ok(&Page {
            confirmation: true,
            ..Page::new(&fill(path), &html)
        });
    }
}

#[test]
fn p32_no_offer_when_a_line_is_added() {
    for document in [new_line(), new_line_after_error()] {
        breaks(
            &["P32"],
            &document,
            &[(
                "</select></div>",
                r#"</select></div><label for="line-offer_id">Offer</label><select id="line-offer_id" name="offer_id"></select>"#,
            )],
        );
    }
}

#[test]
fn p33_distinct_options() {
    let part = part_detail();
    breaks(
        &["P33"],
        &part,
        &[("Desk lamp (lamp-2)", "Desk lamp (lamp)")],
    );
    breaks(
        &["P33"],
        &part,
        &[("Example Shop, example.com/item/7", "Example Parts, C17414")],
    );
}

/// The part of `docs/DESIGN.md` between two texts.
fn section(from: &str, to: &str) -> &'static str {
    let document = include_str!("../../../docs/DESIGN.md");
    let rest = document.split(from).nth(1).unwrap_or_default();
    rest.split(to).next().unwrap_or_default()
}

/// The texts between backticks.
fn codes(text: &str) -> impl Iterator<Item = &str> {
    text.split('`').skip(1).step_by(2)
}

/// An address of the tables with an example in place of each name in braces.
fn example(address: &str) -> String {
    let segments = address.split('/').map(|segment| match segment {
        "{slug}" => "new",
        _ if segment.starts_with('{') => "0193f1c0-0000-7000-8000-000000000001",
        _ => segment,
    });
    segments.collect::<Vec<_>>().join("/")
}

/// Whether the checker accepts markup under one rule.
fn accepts(rule: &str, markup: &str) -> bool {
    !rules(&check_page(&Page::new("/", markup))).contains(rule)
}

#[test]
fn every_class_of_the_document_is_known() {
    let classes: Vec<_> = codes(section("### 8.2", "`components.css` selects")).collect();
    assert!(classes.len() > 50, "{classes:?}");
    for class in classes {
        assert!(
            accepts("P13", &format!(r#"<p class="{class}">"#)),
            "{class}"
        );
    }
}

#[test]
fn every_address_of_the_document_is_known() {
    let link = |address: &str| format!(r#"<a href="{address}">"#);
    let form = |method: &str, address: &str| {
        format!(r#"<form method="{method}" action="{address}"></form>"#)
    };
    let mut addresses = 0;
    let tables = [
        section("| URL | Page |", "The form for a new project"),
        section("### 4.12", "### 4.13"),
    ];
    for row in tables.iter().flat_map(|table| table.lines()) {
        if !row.starts_with("| `") {
            continue;
        }
        for code in codes(row.split('|').nth(1).unwrap()) {
            let (method, address) = code.split_once(' ').unwrap_or(("GET", code));
            let address = example(address);
            assert!(accepts("P22", &form(method, &address)), "{code}");
            assert!(
                method == "POST" || accepts("P22", &link(&address)),
                "{code}"
            );
            addresses += 1;
        }
    }
    assert_eq!(addresses, 22 + 25);
    for file in ["logo.svg", "buhin.css", "htmx.min.js"] {
        assert!(accepts("P22", &link(&format!("/static/{file}"))), "{file}");
    }
}

#[test]
fn every_query_parameter_of_the_document_is_known() {
    let mut parameters = 0;
    let mut addresses = Vec::new();
    for row in section("| URL | Name | Value |", "\n## 5").lines() {
        let cells: Vec<&str> = row.split('|').collect();
        let &[_, urls, names, ..] = cells.as_slice() else {
            continue;
        };
        if urls.contains("redirect target") {
            addresses = vec!["/parts/{id}", "/projects/{slug}"];
        } else if urls.contains('`') {
            addresses = codes(urls).collect();
        }
        for (address, name) in addresses
            .iter()
            .flat_map(|address| codes(names).map(move |name| (address, name)))
        {
            let href = format!("{}?{name}=1", example(address));
            assert!(accepts("P22", &format!(r#"<a href="{href}">"#)), "{href}");
            parameters += 1;
        }
    }
    assert_eq!(parameters, 29);
}

#[test]
fn the_assertion_lists_every_violation() {
    let html = parts_list().with(&[
        (r#"lang="en""#, ""),
        (
            "</main>",
            "<p class=\"shiny\n new\" id=\"shiny\">Shiny</p></main>",
        ),
    ]);
    let panic = catch_unwind(|| assert_page_ok(&Page::new("/parts", &html))).unwrap_err();
    let message = panic.downcast_ref::<String>().unwrap();
    let lines: Vec<&str> = message.lines().collect();
    assert_eq!(lines.len(), 4, "{message}");
    assert!(lines[0].contains("/parts"));
    assert_eq!(lines[1], r#"P2: <html> has no lang="en""#);
    for (line, class) in [(lines[2], "shiny"), (lines[3], "new")] {
        assert!(
            line.starts_with(&format!("P13: the class {class:?}")),
            "{line}"
        );
        assert!(line.contains(r#"id="shiny""#), "{line}");
    }

    // The query tells which page of a loop failed, and a parse error what to look for.
    let nested = parts_list().with(&[("</main>", "<form><form></form></form></main>")]);
    let page = Page::new("/parts?query=10k&page=2", &nested);
    let panic = catch_unwind(|| assert_page_ok(&page)).unwrap_err();
    let message = panic.downcast_ref::<String>().unwrap();
    assert!(message.starts_with("/parts?query=10k&page=2 breaks"));
    assert!(message.contains("a form inside another form"), "{message}");

    let long = format!(r#"<p class="{}">"#, "x".repeat(1000));
    let violations = check_page(&Page::new("/", &long));
    assert!(violations.iter().all(|v| v.markup.chars().count() <= 200));
}

#[test]
fn malformed_documents_do_not_panic() {
    let nested = "<div>".repeat(2_000);
    for html in [
        "",
        "plain text",
        "\0<\0p\0 \0=\0>\0",
        "<p class=\"<a href='<b",
        "</html></main><h1><table><form><tr><input><td></form><select><p><option>",
        "<table><form action=x><td><form><button><button><a><a><table><a>",
        "<template><tr><template></table><form><svg><title><template></svg>",
        "<frameset><frame><noscript><math><mi><b><p></b></math>",
        "<select name=project><option><select><svg><option>",
        &nested,
    ] {
        for url in [
            "",
            "/parts",
            LINE_URL,
            "/projects/lamp/bom/new",
            "/stock?part",
        ] {
            check_page(&Page {
                login: true,
                confirmation: true,
                archived: true,
                hostile: true,
                ..Page::new(url, html)
            });
        }
    }
}

#[test]
fn truncated_documents_do_not_panic() {
    let document = edit_line_with_error();
    let main = document.html.find("<main").unwrap();
    for (end, _) in document.html.char_indices().filter(|(end, _)| *end > main) {
        check_page(&document.page(&document.html[..end]));
    }
}

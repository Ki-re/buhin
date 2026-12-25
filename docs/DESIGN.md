# Buhin — design system of the web view

Status: v1. Owned by the project lead. Changes to this file go through a PR.

This document defines everything a page of the web view (SPEC R41 to R43) may be
made of. It is a closed system: a colour, size, component, class, attribute value
or interaction that is not written here is not allowed. If a page needs something
that is missing, change this document first, in its own pull request.

"Must" and "never" are review criteria. Section 8 lists the rules a test checks.

## 1. Principles

| Principle | Consequence |
|---|---|
| Looking something up is the main task. | The dashboard and the parts list start with the search field. Name, stock and location of a part are visible in a list without scrolling sideways at 320 CSS pixels, for a stock of up to six digits. |
| Dense, but readable. | Body text is 14 px in table rows 28 px high. No text is smaller than 13 px. Space separates groups; it is never decoration. |
| Colour never carries meaning alone. | Every badge, alert and error states its meaning in words. |
| One primary action. | A page has at most one `primary` button. A confirmation page has one `danger` button instead. |
| The server is the only state. | Every view has a URL. Sorting, filtering and paging are links or GET forms. No page content or choice is kept in the browser. |
| It works without scripts. | Every action is a link or a form post. htmx only avoids reloading a list. |
| Recorded text is data. | Text from agents and packages is escaped, isolated and never turned into markup. |
| Native before custom. | Native controls and `<details>` are used as the browser provides them. ARIA is added only where section 3 says so. |

Forbidden everywhere: gradients, illustrations, hero sections, decorative icons,
emoji, text over images, uppercase or letter-spaced labels, toasts, tooltips,
hover-only content, sticky or fixed elements, carousels, infinite scrolling,
charts, and animation other than section 2.8.

**Icons:** there are none. Every action has a text label. The only symbols are
`▲` and `▼` in a sorted column header, hidden from assistive technology because
`aria-sort` states the same.

**Images:** only the logo and attachment previews.

## 2. Design tokens

### 2.1 Files

| Source file | Contains |
|---|---|
| `crates/buhin-web/src/ui/tokens.css` | Exactly the CSS block of section 2.2 |
| `crates/buhin-web/src/ui/components.css` | All other rules, which refer to tokens only |

The one script, `htmx.min.js` (section 5.5), is in the same directory. The server
joins the two files at compile time, tokens first, and serves the result as the one
stylesheet `/static/buhin.css`. No other file may contain a colour or a size. Dark
mode follows the system setting; there is no switch.

### 2.2 The complete list

```css
:root {
  color-scheme: light dark;

  /* Backgrounds */
  --color-bg: #F6F6F7;
  --color-surface: #FFFFFF;
  --color-subtle: #ECEDF0;
  --color-pressed: #DEE0E5;
  --color-selected: #FBE8C8;

  /* Text and links */
  --color-text: #15171C;
  --color-text-muted: #4F5460;
  --color-link: #1D57B0;
  --color-link-hover: #143F82;

  /* Lines */
  --color-divider: #D5D7DD;
  --color-control-border: #737884;

  /* Accent: a fill under dark text, never a text colour */
  --color-accent: #F2A63B;
  --color-accent-hover: #E39525;
  --color-accent-active: #D08414;
  --color-accent-text: #15171C;
  --color-accent-border: #8A5609;

  /* Status */
  --color-danger: #A8201A;
  --color-danger-bg: #FCEBE9;
  --color-danger-fill: #B3261E;
  --color-danger-fill-hover: #961C15;
  --color-danger-fill-active: #7D150F;
  --color-danger-fill-text: #FFFFFF;
  --color-warning: #6E4E00;
  --color-warning-bg: #FFF3D1;
  --color-success: #1B6338;
  --color-success-bg: #E5F4EA;
  --color-info: #1D57B0;
  --color-info-bg: #E8F0FC;

  /* Focus, selection */
  --color-focus: #1D57B0;
  --color-selection: #FFD591;

  /* Typography: weight, size / line height, family */
  --font-sans: system-ui, -apple-system, "Segoe UI", Roboto, "Noto Sans", sans-serif;
  --font-mono: ui-monospace, "Cascadia Mono", "SF Mono", Menlo, Consolas, "DejaVu Sans Mono", monospace;
  --text-title: 600 1.375rem/1.75rem var(--font-sans);
  --text-heading: 600 1rem/1.5rem var(--font-sans);
  --text-body: 400 0.875rem/1.25rem var(--font-sans);
  --text-strong: 600 0.875rem/1.25rem var(--font-sans);
  --text-small: 400 0.8125rem/1.25rem var(--font-sans);
  --text-code: 400 0.8125rem/1.25rem var(--font-mono);
  --text-stat: 600 1.5rem/2rem var(--font-sans);

  /* Spacing */
  --space-1: 0.25rem;
  --space-2: 0.5rem;
  --space-3: 0.75rem;
  --space-4: 1rem;
  --space-5: 1.5rem;
  --space-6: 2rem;

  /* Sizes */
  --size-control: 2rem;
  --size-control-small: 1.5rem;
  --size-target-min: 1.5rem;
  --size-check: 1.125rem;
  --size-page: 80rem;
  --size-prose: 44rem;
  --size-aside: 22rem;
  --size-field-short: 10rem;
  --size-textarea: 6rem;
  --size-term: 12rem;
  --size-stat: 10rem;
  --size-cell: 24rem;
  --size-cell-min: 6rem;
  --size-preview: 10rem;
  --size-logo: 1.75rem;
  --size-hidden: 1px;

  /* Borders, radii */
  --border-width: 1px;
  --border-width-strong: 3px;
  --radius-control: 0.25rem;
  --radius-panel: 0.375rem;

  /* Focus ring */
  --focus-width: 2px;
  --focus-offset: 2px;

  /* Layers */
  --layer-skip-link: 1;

  /* Motion */
  --duration-state: 120ms;
  --duration-loading-delay: 300ms;
  --easing-state: ease-out;
}

@media (prefers-color-scheme: dark) {
  :root {
    --color-bg: #15171C;
    --color-surface: #1E2128;
    --color-subtle: #2A2E37;
    --color-pressed: #373C47;
    --color-selected: #46371F;
    --color-text: #F4EFE6;
    --color-text-muted: #B9BBC2;
    --color-link: #9CC2FA;
    --color-link-hover: #C6DCFD;
    --color-divider: #3A3F4B;
    --color-control-border: #8A909D;
    --color-accent: #F2A63B;
    --color-accent-hover: #F6B95F;
    --color-accent-active: #D9902A;
    --color-accent-text: #15171C;
    --color-accent-border: #F2A63B;
    --color-danger: #FFB0A8;
    --color-danger-bg: #44201D;
    --color-danger-fill: #F28B82;
    --color-danger-fill-hover: #F6A8A1;
    --color-danger-fill-active: #DD766D;
    --color-danger-fill-text: #15171C;
    --color-warning: #F5D37A;
    --color-warning-bg: #3D3214;
    --color-success: #93D9AC;
    --color-success-bg: #1B3826;
    --color-info: #9CC2FA;
    --color-info-bg: #1D3050;
    --color-focus: #9CC2FA;
    --color-selection: #6B4A14;
  }
}

@media (width < 48rem) {
  :root {
    --text-body: 400 1rem/1.5rem var(--font-sans);
    --text-strong: 600 1rem/1.5rem var(--font-sans);
    --text-small: 400 0.875rem/1.25rem var(--font-sans);
    --text-code: 400 1rem/1.5rem var(--font-mono);
    --size-control: 2.75rem;
    --size-control-small: 2.75rem;
    --size-check: 1.5rem;
    --size-target-min: 2.75rem;
  }
}

@media (prefers-reduced-motion: reduce) {
  :root {
    --duration-state: 0ms;
  }
}
```

### 2.3 Use of colour

| Token | Use |
|---|---|
| `--color-bg` | The page behind everything |
| `--color-surface` | Header, panels, controls |
| `--color-subtle` | Table header row, hover of rows and secondary buttons, code blocks, neutral badges |
| `--color-pressed` | Active state of a secondary button |
| `--color-selected` | Current navigation entry |
| `--color-divider` | Decorative lines: panel borders, table rows. Never the only sign that something is a control |
| `--color-control-border` | Border of inputs and secondary buttons |
| `--color-accent*` | The primary button. `--color-accent-border` also marks the current navigation entry and is the `accent-color` of checkboxes and radios |
| `--color-danger`, `--color-warning`, `--color-success`, `--color-info` | Text and left border of the status, on the background of the same name or on bg, surface or subtle where the table below lists the pair |
| `--color-danger-fill*` | The button of a confirmation page, nothing else |
| `--color-selection` | Background of `::selection`; its text is `--color-text` |

### 2.4 Contrast

Computed with the WCAG 2.2 relative luminance formula and cut, not rounded, to
two decimals. Every pair the components use is listed; a pair that is not listed
is not allowed. Text needs 4.5:1, a boundary or focus ring needs 3:1. The names
omit the prefix `--color-`.

| Text (4.5:1) | On | Light | Dark | AA |
|---|---|---|---|---|
| `text` | `bg` | 16.60:1 | 15.65:1 | yes |
| `text` | `surface` | 17.93:1 | 14.06:1 | yes |
| `text` | `subtle` | 15.31:1 | 11.87:1 | yes |
| `text` | `danger-bg` | 15.53:1 | 12.47:1 | yes |
| `text` | `warning-bg` | 16.21:1 | 11.01:1 | yes |
| `text` | `success-bg` | 15.76:1 | 11.17:1 | yes |
| `text` | `info-bg` | 15.62:1 | 11.52:1 | yes |
| `text` | `pressed` | 13.57:1 | 9.65:1 | yes |
| `text` | `selected` | 14.92:1 | 10.03:1 | yes |
| `text` | `selection` | 12.95:1 | 7.01:1 | yes |
| `text-muted` | `bg` | 7.02:1 | 9.34:1 | yes |
| `text-muted` | `surface` | 7.58:1 | 8.40:1 | yes |
| `text-muted` | `subtle` | 6.47:1 | 7.09:1 | yes |
| `link` | `bg` | 6.39:1 | 9.82:1 | yes |
| `link` | `surface` | 6.90:1 | 8.83:1 | yes |
| `link` | `subtle` | 5.89:1 | 7.45:1 | yes |
| `link` | `danger-bg` | 5.98:1 | 7.82:1 | yes |
| `link` | `warning-bg` | 6.24:1 | 6.91:1 | yes |
| `link` | `success-bg` | 6.06:1 | 7.01:1 | yes |
| `link` | `info-bg` | 6.01:1 | 7.23:1 | yes |
| `link-hover` | `bg` | 9.42:1 | 12.85:1 | yes |
| `link-hover` | `surface` | 10.17:1 | 11.55:1 | yes |
| `link-hover` | `subtle` | 8.69:1 | 9.74:1 | yes |
| `link-hover` | `danger-bg` | 8.82:1 | 10.24:1 | yes |
| `link-hover` | `warning-bg` | 9.20:1 | 9.04:1 | yes |
| `link-hover` | `success-bg` | 8.94:1 | 9.17:1 | yes |
| `link-hover` | `info-bg` | 8.87:1 | 9.46:1 | yes |
| `danger` | `bg` | 6.73:1 | 10.26:1 | yes |
| `danger` | `surface` | 7.27:1 | 9.22:1 | yes |
| `danger` | `subtle` | 6.21:1 | 7.78:1 | yes |
| `accent-text` | `accent` | 8.78:1 | 8.78:1 | yes |
| `accent-text` | `accent-hover` | 7.33:1 | 10.26:1 | yes |
| `accent-text` | `accent-active` | 5.97:1 | 6.80:1 | yes |
| `danger-fill-text` | `danger-fill` | 6.53:1 | 7.50:1 | yes |
| `danger-fill-text` | `danger-fill-hover` | 8.48:1 | 9.42:1 | yes |
| `danger-fill-text` | `danger-fill-active` | 10.57:1 | 5.87:1 | yes |
| `danger` | `danger-bg` | 6.30:1 | 8.18:1 | yes |
| `warning` | `warning-bg` | 6.89:1 | 8.69:1 | yes |
| `success` | `success-bg` | 6.39:1 | 7.78:1 | yes |
| `info` | `info-bg` | 6.01:1 | 7.23:1 | yes |

| Boundaries, status lines and focus ring (3:1) | On | Light | Dark | AA |
|---|---|---|---|---|
| `warning` | `bg` | 7.06:1 | 12.36:1 | yes |
| `success` | `bg` | 6.73:1 | 10.89:1 | yes |
| `info` | `bg` | 6.39:1 | 9.82:1 | yes |
| `control-border` | `bg` | 4.09:1 | 5.59:1 | yes |
| `control-border` | `surface` | 4.42:1 | 5.03:1 | yes |
| `control-border` | `subtle` | 3.77:1 | 4.24:1 | yes |
| `accent-border` | `bg` | 5.69:1 | 8.78:1 | yes |
| `accent-border` | `surface` | 6.14:1 | 7.89:1 | yes |
| `accent-border` | `subtle` | 5.25:1 | 6.66:1 | yes |
| `accent-border` | `selected` | 5.11:1 | 5.63:1 | yes |
| `focus` | `bg` | 6.39:1 | 9.82:1 | yes |
| `focus` | `surface` | 6.90:1 | 8.83:1 | yes |
| `focus` | `subtle` | 5.89:1 | 7.45:1 | yes |
| `focus` | `pressed` | 5.22:1 | 6.05:1 | yes |
| `focus` | `selected` | 5.74:1 | 6.30:1 | yes |
| `focus` | `danger-bg` | 5.98:1 | 7.82:1 | yes |
| `focus` | `warning-bg` | 6.24:1 | 6.91:1 | yes |
| `focus` | `success-bg` | 6.06:1 | 7.01:1 | yes |
| `focus` | `info-bg` | 6.01:1 | 7.23:1 | yes |
| `danger-fill` | `bg` | 6.05:1 | 7.50:1 | yes |

`--color-divider` is decorative and has no requirement. `--color-accent` is only
1.88:1 on `--color-bg` in the light theme, which is why the primary button
always has the border `--color-accent-border` and why the accent is never a text,
link or focus colour.

### 2.5 Typography

| Token | Size / line, weight | Use |
|---|---|---|
| `--text-title` | 22 / 28 px, 600 | `<h1>` |
| `--text-heading` | 16 / 24 px, 600 | `<h2>` and the name in the header |
| `--text-body` | 14 / 20 px, 400 | Everything not listed here, controls included |
| `--text-strong` | 14 / 20 px, 600 | Labels, legends, table headers, current navigation entry, first line of an alert |
| `--text-small` | 13 / 20 px, 400 | Hints, errors, badges, footer, breadcrumbs, item count |
| `--text-code` | 13 / 20 px, 400, mono | Part numbers, SKUs, ids, slugs, parameter keys, quantities, money, file hashes |
| `--text-stat` | 24 / 32 px, 600 | The number of a stat |

Pixel sizes are those at the browser's default font size; the tokens are in `rem`,
so they follow the user's setting. Below 48rem the token file enlarges body, small
and code text. Body and code text are then both 16 px, and so is the text of every
control, which stops phones from zooming into a focused field. Italic text and any
other weight are not used.

### 2.6 Spacing

| Token | Use |
|---|---|
| `--space-1` | Table cell block padding; label to hint, hint to control; between the list items of an alert |
| `--space-2` | Table cell inline padding; between buttons; badge inline padding |
| `--space-3` | Button inline padding; input inline padding; alert padding |
| `--space-4` | Panel padding; between form fields; above and below the footer text; page side margin below 48rem |
| `--space-5` | Between the blocks of a page and of a stack; above the main content; page side margin from 48rem |
| `--space-6` | Below the main content |

### 2.7 Breakpoints

A media query cannot read a custom property, so these two conditions are written
out, exactly in this form, wherever they are needed:

| Condition | Effect |
|---|---|
| `@media (width < 48rem)` | Narrow: larger text and targets, optional columns of the parts list hidden, description lists and the fields of a `field-group` in one column, filter fields in rows of two |
| `@media (width < 72rem)` | `split` becomes one column |

Content must be usable without loss at a width of 320 CSS pixels, which is also
what 400 % zoom on a 1280-pixel window gives.

### 2.8 Motion and layers

- The only transitions are `background-color`, `border-color`, `color` on
  buttons, links and table rows, with `--duration-state` and `--easing-state`,
  and the delayed appearance of the loading text (section 3.12). There are no
  keyframe animations. With `prefers-reduced-motion: reduce` the state
  transitions take no time.
- The only `z-index` is `--layer-skip-link`, on the focused skip link.

### 2.9 Focus

One rule for every focusable element, and nothing may override it:

```css
:focus-visible {
  outline: var(--focus-width) solid var(--color-focus);
  outline-offset: var(--focus-offset);
}
```

The offset keeps the ring on the surface around the element, so its contrast does
not depend on the element's own fill. `outline: none` is forbidden. A shadow is
never a focus indicator, because forced-colour modes remove it.

## 3. Components

The blocks below are all there is. Each block has one public function in the file
named in its heading, under `crates/buhin-web/src/ui/`; a section that describes
several blocks (3.3, 3.5, 3.7, 3.8) has one function for each. A function renders
the markup shown and nothing else. "Tokens" lines list the declarations
that matter; everything they leave out keeps the browser default after this reset:
`box-sizing: border-box` and `margin: 0` on all elements; `padding: 0` and
`list-style: none` on the lists of a component; `padding: 0`, `border: 0` and
`min-width: 0` on `fieldset`; `padding: 0` on `legend`; `font: inherit` and
`color: inherit` on controls.

Rules for all of them:

- **States.** Focus is section 2.9 for every component and is not repeated.
  A state that a component's table does not list does not exist for it.
- **Disabled does not exist.** A control that cannot be used is not rendered; a
  sentence says why when that is not obvious ("Archived parts cannot be changed.
  Restore the part first."). The attributes `disabled`, `aria-disabled` and
  `readonly` are never used.
- **Loading** exists only for lists (section 3.12). A form post uses the browser's
  own progress indication, and a double submit is harmless (section 5.2).
- **Long text** wraps with `overflow-wrap: anywhere`, except in table cells, where
  section 3.11 sets the wrapping. Text is never truncated or ended with an
  ellipsis.
- **Ids** in the examples are the ids to use, unless they contain an example
  value. The id of a panel's title is its text in lowercase, with one `-` for every
  run of characters other than ASCII letters and digits, plus `-title`:
  `change-stock-title`. The id of a caption is made in the same way from its text up
  to the first comma, plus `-caption`: `stock-movements-caption`.

### 3.1 Page shell — `shell.rs`

The frame of every page. It takes the title, the current navigation entry and the
content of `<main>`. A page never writes its own frame.

```html
<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="color-scheme" content="light dark">
  <meta name="htmx-config" content='{"includeIndicatorStyles":false,"allowEval":false,"allowScriptTags":false,"selfRequestsOnly":true,"historyCacheSize":0,"refreshOnHistoryMiss":true,"responseHandling":[{"code":"[23]..","swap":true},{"code":"[45]..","swap":true,"error":true,"target":"#main","select":"#main"}]}'>
  <title>Parts · Buhin</title>
  <link rel="icon" href="/static/logo.svg" type="image/svg+xml">
  <link rel="stylesheet" href="/static/buhin.css">
  <script src="/static/htmx.min.js" defer></script>
</head>
<body>
  <a class="skip-link" href="#main">Skip to content</a>
  <header class="site-header">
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
  </header>
  <main id="main" class="page" tabindex="-1">
    <div class="page-header">
      <div class="page-title"><h1>Parts</h1></div>
    </div>
  </main>
  <footer class="site-footer"><p>Buhin 0.2.0</p></footer>
</body>
</html>
```

- The title is `<h1 text> · Buhin`. On a page that shows an error summary it
  starts with `Error: `.
- The order inside `<main>` is fixed: breadcrumbs, alert, page header, content.
  `page` puts the same gap between all of them.
- `aria-current="page"` is on the entry whose section contains the page, so a part
  detail page marks "Parts". Pages outside every section mark none.
- The logo has an empty `alt` because the word "Buhin" beside it names the link.
- **Login page only:** the header contains the logo and name as plain text in
  `<p class="site-name">`, without a link and without the `<nav>`.
- **Narrow:** the navigation wraps onto more lines below the name. There is no
  menu button and no hidden entry.

| Part | Tokens |
|---|---|
| `body` | bg `--color-bg`, text `--color-text`, `--text-body` |
| `skip-link` | Visually hidden (section 3.19) until focused; then at the top left with bg `--color-surface`, `--space-2` padding, `--layer-skip-link` |
| `site-header` | bg `--color-surface`, bottom border `--border-width` `--color-divider`, inline padding as the page margin; name and navigation in one wrapping row, gap `--space-5` |
| `site-name` | `--text-heading`, text `--color-text`, no underline; logo `--size-logo` square, gap `--space-2` |
| `page`, content of `site-footer` | Max width `--size-page`, centred, side margin per section 2.6 |
| `page` | One column of blocks with the gap `--space-5`; top padding `--space-5`, bottom padding `--space-6` |
| `site-footer` | Text `--text-small`, `--color-text-muted`; block padding `--space-4` |

| Navigation entry | Tokens |
|---|---|
| Default | Text `--color-text`, no underline, block padding `--space-2`, inline padding `--space-3`; the bottom padding is larger by `--border-width-strong` and there is no border, because forced-colour modes draw a transparent one |
| Hover | bg `--color-subtle` |
| Selected (`aria-current`) | bg `--color-selected`, `--text-strong`, bottom padding `--space-2`, bottom border `--border-width-strong` `--color-accent-border` |

### 3.2 Page header — `page_header.rs`

The page title, an optional status line and the actions that concern the whole
page. Exactly one per page; it holds the only `<h1>`. Not for section titles: a
panel has its own.

```html
<div class="page-header">
  <div class="page-title">
    <h1>Parts</h1>
    <p id="list-count" role="status">128 parts</p>
  </div>
  <div class="actions">
    <a class="button button-primary" href="/parts/new">Add part</a>
  </div>
</div>
```

- The `<h1>` of a record page is the record's name as recorded text (section 3.18),
  followed in the same `page-title` by badges such as "Archived".
- `id="list-count" role="status"` is present on list pages only and announces the
  new count after a list was replaced. A page that shows no list because a filter
  is invalid has no status line.
- At most three actions. The primary one comes first.
- **Tokens:** `<h1>` `--text-title`; status line `--text-small`,
  `--color-text-muted`; title and actions in one wrapping row, gap `--space-3`.

### 3.3 Stack and split — `layout.rs`

`stack` puts blocks below each other with `--space-5` between them. `split` puts
a main column and an aside of `--size-aside` beside each other with the same gap.
They are the only layout tools of a page; a page never sets a width or a margin.

```html
<div class="split">
  <div class="stack"><p>Main column</p></div>
  <div class="stack"><p>Side column</p></div>
</div>
```

- `split` has exactly two children, both `stack`. Below 72rem it is one column in
  source order, so the source order must make sense when read alone.
- `split` is not nested, and not used around a table with more than five columns.
- The column of `page`, `stack` and `panel` and the main column of `split` are
  `minmax(0, 1fr)`: they may be narrower than their content. Otherwise a wide table
  or code block would widen the page instead of scrolling in its region.

### 3.4 Panel — `panel.rs`

A titled section of a page. Not for a single sentence, not for each item of a
list, and never inside another panel.

```html
<section class="panel" aria-labelledby="offers-title">
  <div class="panel-header">
    <h2 id="offers-title">Offers</h2>
    <div class="actions"><a class="button button-small" href="/parts/0193f1c0-0000-7000-8000-000000000001/offers/new">Add offer</a></div>
  </div>
  <p>Unit prices are calculated from the pack price.</p>
</section>
```

- The heading is always `<h2>`. There are no headings below `<h2>` anywhere, so
  levels cannot be skipped.
- A panel has no variants and no states.
- **Tokens:** bg `--color-surface`, border `--border-width` `--color-divider`,
  `--radius-panel`, padding `--space-4`, heading `--text-heading`, gap `--space-3`.

### 3.5 Button and link-button — `button.rs`

A `<button>` changes something or submits a form. An `<a class="button">` goes to
a page and looks the same. Never use a link to change data and never use a button
to navigate. For navigation inside text or a table, use a link.

```html
<div class="actions">
  <button class="button button-primary" type="submit">Save part</button>
  <a class="button" href="/parts">Cancel</a>
</div>
```

| Variant | Class | Use |
|---|---|---|
| Secondary (default) | `button` | Every action that is not primary |
| Primary | `button button-primary` | The one main action of the page |
| Danger | `button button-danger` | The button of a confirmation page (section 3.22) only |

Size `button-small` is for panel headers and lists and combines with the
secondary variant only.

| State | Secondary | Primary | Danger |
|---|---|---|---|
| Default | bg `--color-surface`, text `--color-text`, border `--color-control-border` | bg `--color-accent`, text `--color-accent-text`, border `--color-accent-border` | bg and border `--color-danger-fill`, text `--color-danger-fill-text` |
| Hover | bg `--color-subtle` | bg `--color-accent-hover` | bg and border `--color-danger-fill-hover` |
| Active | bg `--color-pressed` | bg `--color-accent-active` | bg and border `--color-danger-fill-active` |

- **Tokens:** min height `--size-control` (`button-small`: `--size-control-small`),
  inline padding `--space-3` (`button-small`: `--space-2`), `--radius-control`,
  border `--border-width`, `--text-body`, no underline.
- `type="submit"` is always written. There is no other type.
- **Keyboard:** native. Enter activates both; Space activates a `<button>` only.
- `actions` is the wrapping row that holds buttons, gap `--space-2`.

### 3.6 Link — `link.rs`

Goes to another page, a file or an external listing.

```html
<p><a href="/projects/lamp">Desk lamp</a></p>
<p><a href="https://example.com/item/C17414" rel="noopener noreferrer">C17414 on example.com</a></p>
```

- Links are always underlined, except in the navigation, as link-buttons and as the
  name of the site in the header (`site-name`).
- An external link exists only when the stored URL passes `validate::url` when it
  is rendered; otherwise the URL is plain recorded text. Its text ends with
  "on" and the host name of the URL. It has `rel="noopener noreferrer"` and opens
  in the same tab. The attribute `target` is never used.
- Link text says where the link goes. "here", "more" and "link" are not allowed.
- The `download` attribute is used on links to exported and attached files.

| State | Tokens |
|---|---|
| Default | text `--color-link` |
| Hover, active | text `--color-link-hover` |

Visited links look like other links.

### 3.7 Form and field — `form.rs`

`form` is the only way to change data. A control is placed in it with `field`; the
only exceptions are the checkbox (`choice`) and the radio group (`choices`) of
section 3.8. A value without a control is described below. The order inside a field is fixed: label, hint, stored value (after a
revision conflict), error, control.

```html
<form class="form" id="part-form" method="post" action="/parts" novalidate>
  <input type="hidden" name="csrf" value="example">
  <input type="hidden" name="idempotency_key" value="example">
  <div class="field">
    <label for="part-name">Name (required)</label>
    <p class="field-hint" id="part-name-hint">What you would search for, for example “10k 0805 1% resistor”.</p>
    <p class="field-error" id="part-name-error">Error: enter a name.</p>
    <input class="input" id="part-name" name="name" type="text" value="" required autocomplete="off" aria-invalid="true" aria-describedby="part-name-hint part-name-error">
  </div>
  <fieldset class="field-group">
    <legend>Dimensions</legend>
    <div class="field">
      <label for="part-dimensions-length_mm">Length in mm</label>
      <input class="input input-number" id="part-dimensions-length_mm" name="dimensions-length_mm" type="text" value="2.0" autocomplete="off">
    </div>
  </fieldset>
  <div class="actions">
    <button class="button button-primary" type="submit">Save part</button>
    <a class="button" href="/parts">Cancel</a>
  </div>
</form>
```

- The label is always visible and is always a `<label for>`. A placeholder is
  never used.
- A required field ends its label with "(required)" and its control has
  `required`. Optional fields are not marked.
- Forms that change data have `novalidate`: the server is the only validator, so
  every error looks the same and appears in the same place.
- Names and ids follow "Names, ids and error paths" below.
- `aria-describedby` lists the ids of the hint, the stored value and the error that
  exist, in this order. `aria-invalid="true"` is present only together with an
  error.
- `field-group` is for controls that belong together under one name. Its fields
  sit in a wrapping row. It is not nested.
- **Width.** A field is as wide as its container, at most `--size-prose`, and its
  control fills it (section 3.8). In a wrapping row (`field-group`, `filter-form`) a
  field starts at twice `--size-field-short` and may shrink: `flex: 0 1
  calc(2 * var(--size-field-short))` with `min-width: 0`. So a long option of a
  select never makes a field wider than its row, and the page never scrolls
  sideways because of it. Narrow: the fields of a `field-group` take a row each.
- Forms are never nested.
- **Tokens:** max width `--size-prose`, `--space-4` between fields, `--space-1`
  inside a field; label and legend `--text-strong`; hint `--text-small`
  `--color-text-muted`; error `--text-small` `--color-danger`.

**A value that cannot be edited** is not a field. It is a description list
(section 3.16), the first block of the form before its first field, and the value
appears nowhere else in the form as text. The request carries it in the form's
address or in a hidden input. There are two such forms: the filter of the stock
movements (section 4.5) and the form that edits a BOM line (section 4.7).

```html
<form class="filter-form" id="filter-form" method="get" action="/stock">
  <input type="hidden" name="part" value="0193f1c0-0000-7000-8000-000000000001">
  <dl class="description-list">
    <div><dt>Part</dt><dd><a href="/parts/0193f1c0-0000-7000-8000-000000000001"><span dir="auto">10k 0805 1% resistor</span></a></dd></div>
  </dl>
  <div class="actions">
    <button class="button" id="filter-submit" type="submit">Apply</button>
  </div>
</form>
```

In a filter form the list takes a whole row. The example leaves out the htmx
attributes and the field.

**Names, ids and error paths.** The prefix is an argument that `form` and
`filter_form` require. Every form with a visible control has one of these, and no
page contains the same prefix twice:

| Prefix | Form |
|---|---|
| `filter` | Every filter form, also the search on the dashboard and on the BOM line page |
| `part`, `offer`, `project`, `line` | Part, offer, project and BOM line form |
| `stock`, `file` | "Change stock" and "Add file" on the part page |
| `take` | "Take parts from stock" on the project page |
| `import`, `export` | The two forms of the import and export page |
| `login` | Login |

- **Name.** The path of the value in the operation's input, without a leading
  `patch.` or `lines[0].`, with `-` in place of each further dot: `notes`,
  `dimensions-notes`, `dimensions-mounting_holes`. The names that differ:

  | Name | Form | Operation input |
  |---|---|---|
  | `change` | `stock` | The operation and its `reason`. Values: section 4.3 |
  | `file` | `file`, `import` | `path`, which the server sets to the uploaded file |
  | `parts` | `export` | Which parts to select. Values `all` and `project` |
  | `token` | `login` | None |
  | Names of a filter form | `filter` | Section 4.13 |

- **Value.** A checkbox sends `true`; only `stock` on the import form sends `apply`.
  A checkbox that is not ticked sends nothing, which means false.
- **Id.** The form has the id prefix plus `-form`. A control has the id prefix, `-`,
  name; a radio adds `-` and its value: `part-dimensions-notes`,
  `import-on_conflict-skip`. Its hint, stored value, error and `<datalist>` add
  `-hint`, `-stored`, `-error` and `-options`. For a radio group these follow the
  name, not a value. Hidden inputs have no id.
- **From an error to its control.** Take `details.field`, remove a leading `patch.`
  or `lines[0].`, and look for the control that supplied the value at this path, by
  the rules above. If there is none, remove the last segment (`.key` or `[2]`) and
  look again. If nothing is left, the error is shown in the summary without a link.

  | `details.field` | Control | Text |
  |---|---|---|
  | `patch.dimensions.length_mm` | `part-dimensions-length_mm` | The message |
  | `params.resistance` | `part-params` | Starts with the line whose key is `resistance` |
  | `prices[2].pack_price` | `offer-prices` | Starts with the line of the third entry |
  | `extra.reel` | `part-extra` | The message, with the key |

  In a line list the server remembers the line of each entry while it splits the
  text, so blank lines are counted.

**After a revision conflict** each field whose stored value differs from the
submitted one, by the comparison of section 4.4, shows the stored value between its
hint and its error. The control keeps the submitted value and has no `aria-invalid`,
because nothing is wrong with it. The error summary links to each of these controls.

```html
<div class="field">
  <label for="part-location">Location</label>
  <div class="field-hint" id="part-location-stored">Now stored: <span dir="auto">Drawer B1</span></div>
  <input class="input" id="part-location" name="location" type="text" value="Drawer A3" autocomplete="off" aria-describedby="part-location-stored">
</div>
```

The value is recorded text: a `<span>`, or the block of section 3.18 when the
control is a textarea. A stored value that is empty reads "Now stored: nothing".

**Form with one button.** A write that needs no field is a form that holds the
hidden fields and one button, and nothing else. It has no class, no prefix and no
id. Its place is an `actions` row, beside other buttons. The button is secondary for
"Restore part" and "Restore project" and `button-danger` on a confirmation page
(section 3.22). There are no others.

```html
<div class="actions">
  <form method="post" action="/parts/0193f1c0-0000-7000-8000-000000000001/restore">
    <input type="hidden" name="csrf" value="example">
    <input type="hidden" name="idempotency_key" value="example">
    <button class="button" type="submit">Restore part</button>
  </form>
</div>
```

### 3.8 Controls — `controls.rs`

All controls share these states. The browser draws checkboxes, radios, the arrow
of a select and the file button.

| State | Text input, number input, textarea, select, file |
|---|---|
| Default | bg `--color-surface`, text `--color-text`, border `--border-width` `--color-control-border`, `--radius-control`, min height `--size-control`, inline padding `--space-3` |
| Hover | border `--color-text` |
| Invalid (`aria-invalid="true"`) | border `--color-danger`, plus the error text |

**Width.** `input` has `width: 100%`, so every one of these controls is as wide as
its field, whatever its content or longest option. `input-number` has the width
`--size-field-short` and `max-width: 100%`.

**Text input.** One line of text. `class="input"`, `type="text"`; `type="search"`
for the search field, `type="url"` for a listing URL and `type="password"` with
`autocomplete="current-password"` for the login token. No other type is allowed.
All other text inputs of a data form have `autocomplete="off"`. An input that
names a supplier offers the known ones through a `<datalist>`; any other name is
still accepted, because an offer creates its supplier.

```html
<div class="field">
  <label for="offer-supplier">Supplier (required)</label>
  <input class="input" id="offer-supplier" name="supplier" type="text" value="" required autocomplete="off" list="offer-supplier-options">
  <datalist id="offer-supplier-options"><option value="Example Parts"></option></datalist>
</div>
```

**Number input.** A quantity, amount or measure. `class="input input-number"`,
`type="text"`, with `inputmode="numeric"` for whole numbers only. A field that takes
decimals has no `inputmode`: with `decimal` a phone may show only the separator of
its region, and where that is a comma nobody could type the point that section 6.2
requires. `type="number"` is forbidden: it changes the
value when the wheel scrolls over it, and it hides invalid text from the server,
which then cannot show it again. **Tokens:** `--text-code`, the
width above. Values with electronics notation (`4k7`) are text inputs.

**Textarea.** Text of several lines: description, notes, extra data.
`class="input"`, `rows="4"`, min height `--size-textarea`, vertical resize only.
The class `input-lines` adds `--text-code` and is for the *line list*, the only
way to edit a list of values without a script. One entry per line:

| List | Line format | Example |
|---|---|---|
| Parameters | `key: value`, split at the first colon | `resistance: 4k7` |
| Tags | The tag | `smd` |
| Price breaks | `minimum quantity: pack price` | `100: 0.21` |
| Mounting holes | `x, y, diameter` in mm | `3.5, 3.5, 3.2` |

Blank lines are ignored and entries are trimmed. An error names the line
("Error: line 3: “4k7k” is not a resistance. Write 4.7k or 4k7."). An entry that
itself contains a line break cannot be edited in this way: it is listed below the
field as recorded text, after the sentence "Not shown above, because it has a line
break. Saving keeps it:", and the save keeps it. The other errors of a parameter are:
"“4,7k” has a comma. Use a point for decimals, for example 4.7k or 4k7.", "“nope!” cannot
be a key. Start with a lowercase letter and use at most 64 lowercase letters, digits and
underscores." and "“tolerance” is already in an earlier line. Remove one of the two."
Extra data is one JSON object in a
textarea with `input-lines`.

```html
<div class="field">
  <label for="part-params">Parameters</label>
  <p class="field-hint" id="part-params-hint">One per line, for example “resistance: 4k7”.</p>
  <textarea class="input input-lines" id="part-params" name="params" rows="4" aria-describedby="part-params-hint">resistance: 10 kΩ
tolerance: 1 %</textarea>
</div>
```

**Select.** One choice out of a known list. `class="input"`. In a form that changes
data, a fixed list of two to four options is a radio group instead; a list that
comes from the store (projects, offers, suppliers) is a select at any length. In a
filter form every choice is a select at any length, to save space.

The first option has an empty value. In a filter it names what the list shows
without this filter: "Any category", or "Active" for the status of projects.
Elsewhere it reads "Choose a" and the name of the field ("Choose a category") when
the field is required, and otherwise "None", or the words that section 4 gives. The one select without an empty option is
"Stock unit", which starts at `pcs`. Multiple selection is not used.

```html
<div class="field">
  <label for="part-category">Category (required)</label>
  <select class="input" id="part-category" name="category" required>
    <option value="">Choose a category</option>
    <option value="resistor" selected>resistor</option>
  </select>
</div>
```

**Options from the store.** These are all the selects that the store fills. The
options are in the order of the operation, after the first option:

| Select | Option text | Value | Records | Limit |
|---|---|---|---|---|
| Project in "Change stock" (section 4.3) | Name and, in brackets, the slug: `Desk lamp (lamp)` | The slug | Active projects | 500 |
| Project in the filter of the stock movements and in the export (sections 4.5 and 4.9) | The same; an archived project: `Desk lamp (lamp, archived)` | The slug | All projects | 500 |
| Offer in "Change stock" and in the BOM line form (sections 4.3 and 4.7) | The offer text below | The id of the offer | The part's offers that are not retired, also those without a price. In the BOM line form also the retired offer that the line is pinned to, as the last option | None: `part_get` returns all offers |
| Part in the form that adds a BOM line (section 4.7) | Name and, in brackets, what the part has of manufacturer, MPN, package, stock and location: `10k 0805 1% resistor (Yageo, RC0805FR-0710KL, 0805, 250 pcs, Drawer A3)` | The id of the part | The matches of the search that are not archived, without the parts that have a line | 50 |
| Supplier in the filter of the parts list (section 4.2) | Name | The name | All suppliers | 500 |

- **Offer text.** The supplier, a comma and the SKU: `Example Parts, C17414`. An
  offer without a SKU, or with one that stands for none, such as `n/a`, has the listing URL without its scheme instead, and one with
  neither has the supplier alone. No two offers of a part read the same, because
  this is what identifies an offer (SPEC R13). A retired offer ends with
  "(retired)".
- **Limit** is the `limit` that the page requests. When `total` is larger, the hint
  of the field ends with a sentence that says so: "Only the first 500 of 612 projects
  are listed." or "Only the first 500 of 612 suppliers are listed. For another one,
  use “Show parts” on the page “Suppliers”." For parts it is "Only the first 50 of 80
  matches are listed. Add a word to the search."
- **The value that the form already has**, from the address, the stored record or the
  last submit, is always an option, also beyond the limit: the page loads that
  record on its own. A supplier needs no loading, because its name is the value. When
  the record does not exist or cannot be chosen here (an archived project in "Change
  stock", a retired offer other than the pinned one), the select shows its first
  option and has the error "Error: this choice is no longer available. Choose again."
  Section 5.3 gives the status. A part that was archived while the form was open stays
  the chosen option of the form that comes back.
- An option holds text only, so `dir="auto"` is on the `<option>` itself.

```html
<div class="field">
  <label for="line-offer_id">Offer</label>
  <p class="field-hint" id="line-offer_id-hint">The pinned offer is retired, so costs use the cheapest one. Saving keeps the pin unless you choose something else.</p>
  <select class="input" id="line-offer_id" name="offer_id" aria-describedby="line-offer_id-hint">
    <option value="">Cheapest</option>
    <option value="0193f1c1-0000-7000-8000-000000000001" dir="auto">Example Parts, C17414</option>
    <option value="0193f1c1-0000-7000-8000-000000000002" dir="auto" selected>Example Shop, example.com/item/7 (retired)</option>
  </select>
</div>
```

**Checkbox.** One independent yes or no. The label follows the box and states
what a tick means. Not for a choice between two named things: use radios.

**Radio group.** One choice out of a fixed list of two to four, all visible. Always
in a `<fieldset>` with a `<legend>`, and always with one radio checked. A hint
about one option is part of its label.

The order is legend, error, options in `choices`, and error, box, label in a
`choice` with a checkbox. The error of a radio group is named by the
`aria-describedby` of the `<fieldset>`, and its radios have no `aria-invalid`,
which radios do not support. Such an error occurs only when a request sends a value
that the form does not offer; the page then shows the default state again. The
example shows both errors:

```html
<fieldset class="choices" aria-describedby="import-on_conflict-error">
  <legend>Parts that already exist</legend>
  <p class="field-error" id="import-on_conflict-error">Error: this value is not one of the options. Choose one of them.</p>
  <div class="choice">
    <input id="import-on_conflict-skip" name="on_conflict" type="radio" value="skip" checked>
    <label for="import-on_conflict-skip">Keep my version</label>
  </div>
  <div class="choice">
    <input id="import-on_conflict-replace" name="on_conflict" type="radio" value="replace">
    <label for="import-on_conflict-replace">Replace the description, parameters and notes with those in the file. This cannot be undone.</label>
  </div>
</fieldset>
<div class="choice">
  <p class="field-error" id="take-partial-error">Error: this value is not valid. Tick the box or leave it empty.</p>
  <input id="take-partial" name="partial" type="checkbox" value="true" aria-invalid="true" aria-describedby="take-partial-error">
  <label for="take-partial">Take what is available when stock is short</label>
</div>
```

**Tokens** of checkbox and radio: box `--size-check` square, `accent-color`
`--color-accent-border`; `choice` is a wrapping row with min height `--size-target-min`
and gap `--space-2`, in which an error takes a line of its own and the label the
rest of the line of the box; `choices` has `--space-1` between its items; the label
is clickable.

**File upload.** One file. `class="input"`, `type="file"`; the form has
`enctype="multipart/form-data"`. The hint states the size limit. `accept` is
`.buhin` for packages and absent for attachments. The file is the last field of its
form: when an upload is stopped at the size limit, the fields before it have arrived
and the form can show them again. Browsers cannot keep a chosen file, so when a form
with a file returns with an error, the error summary's text ends with "Choose the file again."

```html
<div class="field">
  <label for="file-file">File (required)</label>
  <p class="field-hint" id="file-file-hint">Any type, at most 256 MiB.</p>
  <input class="input" id="file-file" name="file" type="file" required aria-describedby="file-file-hint">
</div>
```

**Keyboard** of all controls: native. Arrow keys move inside a radio group and a
select; Space toggles a checkbox.

### 3.9 Disclosure — `disclosure.rs`

Hides rarely used fields of a form. Not for content the user came to read, never
nested, and used only in the two places of section 4 that name it.

```html
<details class="disclosure">
  <summary>More filters (none active)</summary>
  <div class="field">
    <label for="filter-min">From</label>
    <input class="input" id="filter-min" name="min" type="text" value="">
  </div>
</details>
```

It has the `open` attribute when one of its fields has a value or an error. The
summary of the filter counts the fields inside it that have a value: "More filters
(none active)", "More filters (2 active)". The other summary is always "Purchase
details".
**Tokens:** summary text `--color-link` (hover `--color-link-hover`), min height
`--size-target-min`. **Keyboard:** native; Enter and Space toggle it.

### 3.10 Filter form — `filter_form.rs`

Changes what a list shows. It is always a GET form, carries no hidden CSRF field
and its values are in the URL. Not for changing data.

```html
<form class="filter-form" id="filter-form" method="get" action="/parts" hx-get="/parts" hx-target="#list" hx-select="#list" hx-select-oob="#list-count:innerHTML" hx-swap="outerHTML" hx-push-url="true" hx-indicator="#list-loading">
  <div class="field">
    <label for="filter-query">Search</label>
    <input class="input" id="filter-query" name="query" type="search" value="10k 0805">
  </div>
  <div class="field">
    <label for="filter-category">Category</label>
    <select class="input" id="filter-category" name="category"><option value="">Any category</option><option value="resistor">resistor</option></select>
  </div>
  <div class="actions">
    <button class="button" id="filter-submit" type="submit">Search</button>
    <a href="/parts">Clear filters</a>
    <span class="list-loading" id="list-loading" aria-hidden="true">Loading…</span>
  </div>
</form>
```

- The list changes when the form is submitted, never while typing or when a
  select changes.
- The submit button is secondary and reads "Search" when the form has a search
  field, "Apply" otherwise.
- "Clear filters" is present only when a filter is active, that is, has a value that
  is not empty.
- Submitting starts at the first page. A current sort is kept in hidden inputs
  `sort` and `dir`.
- On a page with an error summary the form has no `hx-*` attribute (section 5.5,
  rule 5).
- An empty value means the filter is not set, and the list shows what the first
  option of the select says. Names and values are those of section 4.13.
- **Tokens:** a wrapping row aligned to the bottom, gap `--space-3`; field widths as
  in section 3.7. A disclosure takes a whole row, with its fields below each other
  and `--space-4` between them. Narrow: the search field takes the whole row, the
  other fields share rows of two, each half the row less half the gap.

### 3.11 Data table — `table.rs`

Rows of the same kind with at least two properties to compare. Not for the
properties of one thing (description list) and never for layout. A table without
rows is not rendered; the empty state takes its place.

```html
<div class="table-scroll" role="region" aria-labelledby="bom-lines-caption" tabindex="0">
  <table class="table">
    <caption class="visually-hidden" id="bom-lines-caption">BOM lines</caption>
    <thead>
      <tr>
        <th scope="col" aria-sort="ascending"><a id="sort-part" href="/projects/lamp?sort=part&amp;dir=desc" hx-get="/projects/lamp?sort=part&amp;dir=desc" hx-target="#list" hx-select="#list" hx-select-oob="#list-count:innerHTML" hx-swap="outerHTML" hx-push-url="true" hx-indicator="#list-loading">Part <span aria-hidden="true">▲</span></a></th>
        <th scope="col">References</th>
        <th scope="col" class="cell-number">Short</th>
        <th scope="col"><span class="visually-hidden">Actions</span></th>
      </tr>
    </thead>
    <tbody>
      <tr>
        <th scope="row"><a href="/parts/0193f1c0-0000-7000-8000-000000000001"><span dir="auto">10k 0805 1% resistor</span></a></th>
        <td><span dir="auto">R1, R2</span></td>
        <td class="cell-number">4 pcs</td>
        <td class="cell-actions"><a href="/projects/lamp/bom/0193f1c0-0000-7000-8000-000000000001">Edit<span class="visually-hidden"> 10k 0805 1% resistor</span></a></td>
      </tr>
    </tbody>
  </table>
</div>
```

| Column kind | Class | Rule |
|---|---|---|
| Row header | none (`<th scope="row">`) | Start-aligned, min width `--size-cell-min`, max width `--size-cell`, `overflow-wrap: anywhere` |
| Text | none | Start-aligned, max width `--size-cell`, `overflow-wrap: break-word`: it wraps between words, and inside a word only when the word is wider than the maximum |
| Location, in the parts list | `cell-location` | As text, but `overflow-wrap: anywhere`. Its header does not break, so the column is never narrower than the word "Location" |
| Number, money, quantity | `cell-number` | End-aligned like its header, `--text-code`, never wraps |
| Optional | `cell-optional` | Hidden below 48rem. Allowed only in the parts list, because the part page shows the same values at every width and also when the part is archived. Every other table keeps all its columns, and its region scrolls |
| Actions | `cell-actions` | Last column, end-aligned, never wraps, header "Actions" visually hidden |

- `anywhere` lets a column shrink to one character, so a cell uses it only where the
  table above names what keeps the column wide enough. Column headers wrap between
  words only.
- The first cell of a row is `<th scope="row">`. It holds a link only where this
  table says so. The row itself is not clickable.

  | Table | Row header | Link in it |
  |---|---|---|
  | Parts list; BOM; stock movements on the dashboard; allocated parts | Name of the part | The part page |
  | Projects | Name of the project | The project page |
  | Stock movements on `/stock` and on the part page | When | None: a movement has no page. The cell "Part" links to the part |
  | Offers; alternative offers | Supplier | The listing (section 3.6) when the URL is valid: `Example Parts on example.com` |
  | Suppliers | Name of the supplier | None: a supplier has no page |
  | Outcomes of an import (section 5.3) | Name of the part | The part page when the part is in the store |
  | Parts in a checked file (section 5.3) | Name of the part | None: the page shows what the file holds, not what the store has |

  In the column "Project" the project's slug links to its page.
- A row has at most two actions, both links. A row never holds a form or a button:
  removing starts on the page behind "Edit". Each action repeats the
  row's name as visually hidden text.
- An empty cell shows nothing: no dash, no "n/a".
- **Order.** Rows appear in the order the operation returns them. The one exception
  is the table of offers: retired offers follow the others, and each group keeps the
  order of the operation.
- **Caption.** It is the title of the panel, or of the page for a table outside a
  panel, unless section 4 or 5 names another. A table in the order of time states
  that order after a comma ("Stock movements, newest first").
- **Sortable headers** are links, and are allowed only in a table that shows the
  complete result on one page. A sorted page of a longer list would mislead, and
  no list operation takes a sort order. Without a sort the rows keep the order of
  the operation and no column is marked. The first activation sorts ascending, the
  next one descending. The current column has `aria-sort` and the arrow; the other
  columns have neither. Rows without a value come last in both directions.
  Text is compared by the code points of `normalize::name_key`, numbers by value.
  Rows that compare equal keep the order of the operation in both directions.
  Amounts are never sorted, because currencies are never compared. A sort link has
  the id `sort-` plus the column name, so focus returns to it. Its address keeps
  the current filter values. On a page with an error summary it has no `hx-*`
  attribute (section 5.5, rule 5).
- The `region` with `tabindex="0"` is always present, so a keyboard can scroll the
  table when it is wider than the screen. The page itself never scrolls sideways.
- **Row selection does not exist.** No action works on several rows.

| State | Tokens |
|---|---|
| Header row | bg `--color-subtle`, `--text-strong`; sort links use the text colour and are underlined |
| Row | bg `--color-surface`, bottom border `--border-width` `--color-divider`, cell padding `--space-1` `--space-2`; row header at normal weight |
| Row hover | bg `--color-subtle` |

### 3.12 List region and loading — `list.rs`

The part of a list page that htmx may replace: the filter form with its loading
text, the table or empty state, and the pagination. One per page, always with the
id `list`.

```html
<div class="stack" id="list">
  <p>Filter form, table and pagination</p>
</div>
```

- The loading text is the last item in the action row of the filter form, as
  section 3.10 shows. A list without a filter form has none. Without a request it is `visibility: hidden` and keeps its
  space, so nothing moves. While htmx has set the class `htmx-request` on it, the
  text becomes visible after `--duration-loading-delay`.
- It is hidden from assistive technology; the status line `#list-count` announces
  the result.
- **Tokens:** `--text-small`, `--color-text-muted`.

### 3.13 Pagination — `pagination.rs`

Moves through a list longer than one page of 50 rows. It is not rendered when
everything fits on one page.

```html
<nav class="pagination" aria-label="Pages">
  <p>51 to 100 of 128</p>
  <ul>
    <li><a class="button" href="/parts?query=10k&amp;page=1" rel="prev">Previous page</a></li>
    <li><a class="button" href="/parts?query=10k&amp;page=3" rel="next">Next page</a></li>
  </ul>
</nav>
```

- The first page has no "Previous page" and the last page no "Next page".
- The links are ordinary page loads without htmx: a new page starts at its top.
- `page` starts at 1. A page after the last one shows the empty state with a link
  to the first page: "This page is after the last one. Show the first page". A `page` that is not a positive number is treated as 1.
- **Tokens:** a wrapping row, gap `--space-3`; text `--text-small`,
  `--color-text-muted`.

### 3.14 Badge — `badge.rs`

A short fixed word about the state or kind of a thing. Not interactive, not for
free text, and not for numbers alone. Tags are recorded text separated by commas,
not badges.

```html
<p><span class="badge badge-danger">Out of stock</span> <span class="badge">resistor</span></p>
```

| Text | Variant | When |
|---|---|---|
| Out of stock | `badge-danger` | `on_hand` is 0: in the column "Stock" of the parts list and in the stock panel of the part page, in place of the quantity |
| Short | `badge-warning` | A BOM line has a shortage; the number is in its own column |
| No price | `badge-warning` | A BOM line is unpriced |
| Archived, Retired | neutral | Part or project; offer |
| Category id | neutral | The column "Category" of the parts list and the specifications of a part |

This list is complete. What is normal has no badge: a stock above 0 is its
quantity, and the status "Active" of a project is plain text. The kind of a file is
plain text too. There is no "low stock" state, because the store has no
threshold. **Tokens:** text and bg are the pair of the variant (neutral:
`--color-text` on `--color-subtle`), `--text-small`, inline padding `--space-2`,
`--radius-control`, never wraps. A neutral badge has the border `--border-width`
`--color-divider`, so it stays visible on a hovered row.

### 3.15 Stats — `stats.rs`

A few counts on the dashboard. Not for money, not on other pages, and never with
a trend, a colour or a chart.

```html
<dl class="stats">
  <div class="stat"><dt>Parts</dt><dd><a href="/parts">128</a></dd></div>
  <div class="stat"><dt>Out of stock</dt><dd><a href="/parts?in_stock=false">9</a></dd></div>
</dl>
```

Each number links to the list it counts. **Tokens:** stat min width `--size-stat`,
in a wrapping row with gap `--space-4`; term `--text-small` `--color-text-muted`;
number `--text-stat`.

### 3.16 Description list — `description_list.rs`

The properties of one thing: specifications, dimensions, project data. Not for
rows of equal things.

```html
<dl class="description-list">
  <div><dt>Package</dt><dd><span dir="auto">0805</span></dd></div>
  <div><dt><code>resistance</code></dt><dd>10 kΩ</dd></div>
</dl>
```

A property without a value is left out. **Tokens:** term column `--size-term`,
`--color-text-muted`; value `--color-text`; rows separated by `--space-1` and a
`--color-divider` line. Narrow: the value stands below its term.

### 3.17 Code — `code.rs`

`<code>` for part numbers, SKUs, ids, slugs, parameter keys, hashes and commands.
Extra data is `<pre class="code-block" tabindex="0" role="region"
aria-label="Extra data"><code>…</code></pre>` with two-space indented JSON, bg
`--color-subtle`, padding `--space-3`, and its own horizontal scrolling. Both use
`--text-code`. Not for emphasis.

```html
<p><code>RC0805FR-0710KL</code></p>
<pre class="code-block" tabindex="0" role="region" aria-label="Extra data"><code>{
  "reel": "7 inch"
}</code></pre>
```

### 3.18 Recorded text — `recorded_text.rs`

Every free text that came from an operation passes through this component: names,
descriptions, notes, locations, tags, references, file names, actors.

```html
<p><span dir="auto">Yageo</span></p>
<div class="recorded-text" dir="auto">First line of the notes.
Second line.</div>
```

- One-line values use `<span dir="auto">`; descriptions and notes use the block,
  which keeps line breaks with `white-space: pre-wrap`. `dir="auto"` isolates the
  text, so right-to-left characters cannot rearrange the words around it.
- The text is escaped. URLs, Markdown and HTML in it stay visible characters.
- A value that goes into an attribute (`alt`, `value`) is escaped and needs no
  element.
- **Tokens:** the block has max width `--size-prose`.

### 3.19 Visually hidden text — `hidden_text.rs`

`<span class="visually-hidden">` holds text that only a screen reader needs, in
the places this document names. It is `position: absolute` with width and height
`--size-hidden`, `overflow: hidden`, `clip-path: inset(50%)` and `white-space:
nowrap`. The closest positioned ancestor is the cell or the table region, so that
it cannot widen the page.

### 3.20 Alert — `alert.rs`

The result of the last request, or a condition of the whole page. At most one per
page, as the first block of `<main>` after the breadcrumbs. Not for hints and not
for errors of one field alone: the error summary points to those.

```html
<div class="alert alert-danger" id="alert" role="alert" tabindex="-1" autofocus>
  <p class="alert-title">Error: the part was not saved.</p>
  <ul>
    <li><a href="#part-name">Name: enter a name.</a></li>
  </ul>
</div>
```

| Variant | Class | `role` | `tabindex="-1" autofocus` | Title starts with |
|---|---|---|---|---|
| Error summary | `alert-danger` | `alert` | yes | `Error: ` |
| Warning after a write | `alert-warning` | `status` | yes | `Warning: ` |
| Success after a write | `alert-success` | `status` | yes | nothing |
| Page condition, such as "This part is archived." | `alert-info` | none | no | nothing |

- `autofocus` moves focus to the alert when the page loads and when htmx swaps it
  in, without a script. No other element on any page has `autofocus`.
- The list of an error summary has one link per invalid field, in form order, to
  the control's id. For a radio group it is the id of the first radio. After a
  revision conflict it has one link per field that shows a stored value.
- Warnings that a **read** returns are not alerts. Each is a sentence (section 3.25)
  that starts with "Warning: ", in the panel whose content it concerns. So a page
  can show them together with the one alert of a write.
- Precedence when several apply: error, warning, success, info.
- An alert has no close button and does not disappear by itself. It is outside
  `#list`, so a success alert stays when the list below it is filtered or sorted.
  This is intended: it still describes the last write.
- **Tokens:** bg of the status, text `--color-text`, title `--text-strong` in the
  status colour, left border `--border-width-strong` in the status colour, padding
  `--space-3`, `--radius-control`; `--space-1` between the items of its list, so
  that the links in them are at least 24 pixels apart.

### 3.21 Empty state — `empty_state.rs`

Takes the place of a list without rows. One sentence says what is missing, a
second one what to do. No picture and no heading.

```html
<div class="empty-state">
  <p>No part matches “10k 0805”.</p>
  <p><a href="/parts">Clear the filters</a> or <a href="/parts/new">add a part</a>.</p>
</div>
```

**Tokens:** text `--color-text-muted`, padding `--space-4`.

### 3.22 Confirmation — `confirmation.rs`

The content of a confirmation page, below its page header: what will happen, the
button that does it and the way back. Only for the actions of section 5.4, which
also gives the pattern of the page. Not for forms with fields.

```html
<p class="sentence">It disappears from searches and cannot be changed until you restore it. Its stock and history are kept.</p>
<div class="actions">
  <form method="post" action="/parts/0193f1c0-0000-7000-8000-000000000001/archive">
    <input type="hidden" name="csrf" value="example">
    <input type="hidden" name="idempotency_key" value="example">
    <button class="button button-danger" type="submit">Archive part</button>
  </form>
  <a class="button" href="/parts/0193f1c0-0000-7000-8000-000000000001">Cancel</a>
</div>
```

- It is made of a sentence (section 3.25) and a form with one button (section 3.7),
  and adds no class or token of its own.
- The sentence states what happens and whether it can be undone.
- The link that leads to the page and the button on it have the same text. The link
  is a secondary link-button.
- "Cancel" is a link, because it only navigates.

### 3.23 Attachment list — `attachment_list.rs`

The files of a part.

```html
<ul class="attachment-list">
  <li>
    <img class="attachment-preview" src="/parts/0193f1c0-0000-7000-8000-000000000001/attachments/0193f1c3-0000-7000-8000-000000000001" alt="Preview of reel-label.png" loading="lazy">
    <div>
      <p><a href="/parts/0193f1c0-0000-7000-8000-000000000001/attachments/0193f1c3-0000-7000-8000-000000000001" download><span dir="auto">reel-label.png</span></a></p>
      <p class="attachment-meta">Image, 18.2 kB, added <time datetime="2026-12-24T10:00:00.000Z">2026-12-24</time></p>
      <a class="button button-small" href="/parts/0193f1c0-0000-7000-8000-000000000001/attachments/0193f1c3-0000-7000-8000-000000000001/remove">Remove file<span class="visually-hidden"> reel-label.png</span></a>
    </div>
  </li>
</ul>
```

- **Preview rule.** An `<img>` is rendered only when the attachment's kind is
  `image` and its media type is `image/png`, `image/jpeg`, `image/gif` or
  `image/webp`. SVG, PDF and 3D files are never shown, only offered for download.
- The `alt` is "Preview of" plus the file name. Notes of the attachment follow the
  details as recorded text.
- "Remove file" leads to a confirmation page (section 5.4).
- An archived part shows the list without "Remove file".
- **Tokens:** items separated by a `--color-divider` line and `--space-3`; preview
  at most `--size-preview` wide and high with its proportions kept; details
  `--text-small`, `--color-text-muted`.

### 3.24 Breadcrumbs — `breadcrumbs.rs`

The path from a navigation entry to a page below it. Not on the pages the
navigation links to.

```html
<nav class="breadcrumbs" aria-label="Breadcrumbs">
  <ol>
    <li><a href="/parts">Parts</a></li>
    <li><a href="/parts/0193f1c0-0000-7000-8000-000000000001"><span dir="auto">10k 0805 1% resistor</span></a></li>
    <li aria-current="page">Edit part</li>
  </ol>
</nav>
```

The last item is the current page and not a link. Its text is the page header,
except on a confirmation page, where it is the text of the button. The separator is
a `/` drawn with `::before` from the second item on, with empty alternative text
(`content: "/" / ""`). **Tokens:** `--text-small`, separator and current item
`--color-text-muted`, gap `--space-2`.

### 3.25 Sentence — `sentence.rs`

One or two sentences that the interface itself says: an instruction, a reason why
something cannot be done, a value in words such as "250 pcs in Drawer A3", or a
warning that a read returned (section 3.20). Not for hints of a field, results of a
write or stored text on its own.

```html
<p class="sentence">250 pcs in <span dir="auto">Drawer A3</span></p>
```

It takes text, recorded text, badges and links, in any order. It is the only way a
page outputs a sentence of its own. It never contains a control. **Tokens:** text
`--color-text`, max width `--size-prose`.

### 3.26 Left out on purpose

Tabs (a part's sections are panels on one page, which the browser can search),
toasts, tooltips, menus, icon buttons, dialogs (a confirmation is a page), switches,
date pickers, progress bars, avatars, carousels, charts, a theme switch and row selection.

## 4. Page patterns

A page is `shell` with the components listed here, in this order. Section names
in brackets are panels unless a component is named. Every page responds to one
URL with one complete HTML document.

| URL | Page | Navigation entry |
|---|---|---|
| `/` | Dashboard | Dashboard |
| `/parts` | Parts list | Parts |
| `/parts/new`, `/parts/{id}/edit` | Part form | Parts |
| `/parts/{id}` | Part detail | Parts |
| `/parts/{id}/offers/new`, `/parts/{id}/offers/{offer_id}` | Offer form | Parts |
| `/parts/{id}/archive`, `/parts/{id}/offers/{offer_id}/remove`, `/parts/{id}/attachments/{attachment_id}/remove` | Confirmation (section 5.4) | Parts |
| `/stock` | Stock movements | Stock |
| `/projects` | Projects list | Projects |
| `/new-project`, `/projects/{slug}/edit` | Project form | Projects |
| `/projects/{slug}` | Project detail with BOM | Projects |
| `/projects/{slug}/bom/new`, `/projects/{slug}/bom/{part_id}` | BOM line form | Projects |
| `/projects/{slug}/archive`, `/projects/{slug}/bom/{part_id}/remove` | Confirmation (section 5.4) | Projects |
| `/suppliers` | Suppliers | Suppliers |
| `/sharing` | Import and export | Import and export |
| `/login` | Login (only with a token, ARCHITECTURE section 7) | none |

The form for a new project is not under `/projects/`, because a project named "New"
has the slug `new`. Part, offer and attachment ids are UUIDs and collide with
nothing. Section 4.12 lists the addresses of writes and downloads, section 4.13 the
query parameters.

**Archived records.** A page of an archived part or project contains no write except
the restore. In the offers and BOM tables "View" takes the place of "Edit". It leads
to the same address, which then shows the info alert and all values of the form as a
description list, without a form or a button. The part form, the project form, the
"new" pages and the confirmation pages of an archived record answer like a refused
write (section 5.3, `conflict`, `archived`).

**Page headers of the forms.** They name the kind of record; the breadcrumbs name
the record itself:

| Page | Breadcrumbs and page header |
|---|---|
| `/parts/new` | Parts / Add part |
| `/parts/{id}/edit` | Parts / 10k 0805 1% resistor / Edit part |
| `/parts/{id}/offers/new` | Parts / 10k 0805 1% resistor / Add offer |
| `/parts/{id}/offers/{offer_id}` | Parts / 10k 0805 1% resistor / Edit offer (archived part: Offer) |
| `/new-project` | Projects / Add project |
| `/projects/{slug}/edit` | Projects / Desk lamp / Edit project |
| `/projects/{slug}/bom/new` | Projects / Desk lamp / Add BOM line |
| `/projects/{slug}/bom/{part_id}` | Projects / Desk lamp / Edit BOM line (archived project: BOM line) |

### 4.1 Dashboard

```
[page header]  Dashboard
[filter form]  Search [______________________] (Search)     → GET /parts, without htmx
[stats]        Parts 128   Out of stock 9   Active projects 3
[panel: Recent stock movements]            link: All movements
  [table]  Part | Change | Reason | When | Project | By
[panel: Active projects]                   link: All projects
  [table]  Project | Updated
```

- **Primary:** the search field. There is no primary button.
- **Operations:** `part_search` twice, for its `total` (without a filter, and with
  `in_stock` false), so that each number is that of the list it links to,
  `project_list` (first 10 active projects and `total`), `stock_log`
  (10 newest).
- **Captions:** "Recent stock movements, newest first" and "Active projects".
- **Narrow:** the stats wrap; the tables keep their columns and scroll.
- **Review of agents' work:** the "By" column shows the actor of each movement, so
  initial stock, purchases and uses that agents recorded are visible here. No
  operation lists recently added parts, so the dashboard does not claim to.
- **Empty:** without a part that is not archived, the stats and panels are replaced by
  one empty state:
  "The inventory is empty. Add a part or import a .buhin file." With parts, a
  panel without rows shows its own empty state: "No stock movements yet." or "No
  active projects. Add a project."

### 4.2 Parts list

```
[page header]  Parts                                          (Add part: primary)
               128 parts
[list region]
  [filter form]  Search [____________]  Category [v]  Stock [v]  (Search)  Clear filters
                 [disclosure: More filters]
                   Supplier [v]  Tag [____]
                   Parameter [v]  From [____]  To [____]
                   [ ] Include archived parts
  [table]  Name | Stock | Location | Category° | Package° | Manufacturer and MPN° | Best price°
  [pagination]
```

`°` marks an optional column (`cell-optional`). No other page has one.

- **Primary:** the search field; "Add part" is the primary button.
- **Stock column:** quantity with unit; when it is 0, the badge "Out of stock"
  instead. A badge "Archived" follows the name of an archived part.
- **Best price column:** amount and code, one for each currency, separated by commas.
- **Stock filter:** "Any stock", "In stock", "Out of stock". **Parameter
  filter:** one key of the catalog; "From" and "To" take electronics notation. A
  range without a key is an error on the "Parameter" field, and so is a key without a
  range.
- SKU and MPN need no field, because the free text covers them. A parameter whose value
  is a text has no range, so it is not an option. "Error: choose what the range is of.",
  "Error: enter a value in “From”, in “To” or in both." and "Error: “From” is above “To”.
  Swap the two values." are at "Parameter". A value that cannot be read has at "From" or
  "To" the text that section 3.8 gives for a parameter.
- **Empty:** section 3.21, or "No part matches the filters." when there is no search
  text; without a filter and without a part that is not archived: "The inventory is
  empty. Add a part or import a .buhin file." When there are archived parts, "Show archived
  parts." follows, with a link to `/parts?archived=true`.
- **Narrow:** name, stock and location remain. The location is the only
  `cell-location` (section 3.11).
- **Filter that is not valid:** status 422, the error summary "the list cannot be shown
  with this filter." and the errors at their fields. The page has no list and no count.
- **Operations:** `part_search`, `catalog_describe` (categories, keys),
  `supplier_list` (filter).

### 4.3 Part detail

```
[breadcrumbs]  Parts / 10k 0805 1% resistor
[page header]  10k 0805 1% resistor  [Archived]    (Edit part) (Download .buhin file) (Archive part | Restore part)
[split]
  main                                        aside
  [panel: Stock]        (Change stock)        [panel: Change stock]
    250 pcs in Drawer A3                        What happened [v]  Quantity [__]
    [description list: allocations]             Project [v]  Note [____]
  [panel: Specifications]                       [disclosure: Purchase details]
    [description list]                            Offer [v]  Unit cost [__]  Currency [__]
  [panel: Dimensions]                           (Record change: primary)
    [description list]                        [panel: Files]
  [panel: Notes]                                [attachment list]
    [recorded text]                             Kind [v]  Notes [__]  File [choose]  (Add file)
[panel: Offers]                                   (Add offer)
  [table]  Supplier | From quantity | Pack price | Unit price (calculated) | SKU | Checked | Actions
[panel: Stock movements]                          link: All movements of this part
  [table]  When | Change | Reason | On hand after | Project | By | Note
```

- **Primary:** what is it, how many, where. "Record change" is the primary button.
- **Specifications** holds category, manufacturer, MPN, package, tags,
  description, then the parameters. **Dimensions** includes the mounting holes, with the
  term "Mounting holes (x, y, diameter)", and the notes on dimensions. An allocation has
  the term "Allocated to" and the slug of the project. Without stock the first sentence
  has the badge in place of the quantity: "Out of stock in Drawer A3". Extra data is a code block below the notes,
  with the panel title "Extra data".
- **Change stock** is one form. "What happened" (`change`, first option "Choose what
  happened") selects the operation and the fields it uses besides "Quantity"
  (required) and "Note" (optional), which every option uses:

  | Option | Value | Operation and reason | Project | Offer, Unit cost, Currency |
  |---|---|---|---|---|
  | Bought | `purchase` | `stock_add`, `purchase` | Not used | Optional |
  | Came back from a project | `return` | `stock_add`, `return` | Required | Not used |
  | Used in a project | `use` | `stock_remove`, `use` | Required | Not used |
  | Broken | `broken` | `stock_remove`, `broken` | Not used | Not used |
  | Lost | `lost` | `stock_remove`, `lost` | Not used | Not used |
  | Counted | `count` | `stock_set` with the counted quantity | Not used | Not used |

  A field with a value that the chosen option does not use is an error at that
  field, and no operation is called: "Error: a count has no project. Choose “None”
  or change what happened." For a text field it is "Error: a count has no unit cost.
  Empty this field or change what happened." The page never drops a value silently.
  All four fields start empty, also "Currency". Without a chosen option this is not
  checked; the error is at "What happened".

  "Quantity" is 1 or more, and 0 only for a count. What is missing is an error at its
  field: "Error: choose what happened.", "Error: enter a quantity of 1 or more.", "Error:
  enter the number you counted." and "Error: choose the project." A unit cost and its
  currency belong together: "Error: enter the currency of the unit cost, for example USD."
  or "Error: enter the unit cost, or empty the field “Currency”."

  The hint of "Quantity" is "For a count, enter the number you counted." The hint
  of "Project" is "Needed when the part was used in or came back from a project."
  The reason `adjust` is not offered separately; a count records it.
- **Offers:** one row per price break; the supplier cell is repeated so each row
  stands alone. An offer without a price has one row, in which "From quantity" and both
  prices are empty. The supplier links to the listing (section 3.11) when there is one, and "Edit" leads
  to the offer form. Retired offers come last, with the badge "Retired". The caption
  is "Offers, oldest first, retired offers last". A listing URL that cannot be a link
  follows the supplier as text, after a comma.
- **Files:** the first option of "Kind" is "Other", with an empty value.
- **Stock movements:** the 10 newest, with the caption "Stock movements, newest first".
- **Empty:** a description list, notes or extra panel without content is not
  rendered. "No offers yet. Add an offer to record a supplier and price." "No
  files yet." "No stock movements yet."
- **Archived:** info alert "This part is archived. Restore it to change it." The
  only write on the page is "Restore part" (section 3.7, form with one button), in
  the place of "Archive part", after "Download .buhin file". "Edit part", "Change
  stock" with its panel, "Add offer", "Add file" and "Remove file" are not rendered;
  both downloads remain.
- **"Archive part" and "Remove file"** are links to confirmation pages (section 5.4).
- **"Download .buhin file"** exports this part alone, without its stock and location. The
  file and the package have the name of the part.
- **Narrow:** one column in source order: stock, specifications, dimensions,
  notes, then change stock, files, offers, movements. The link-button "Change
  stock" in the header of the stock panel jumps to the form
  (`#change-stock-title`), so on a phone the form is one tap away.
- **Operations:** `part_get`, `stock_log`, `project_list` (select),
  `stock_add`, `stock_remove`, `stock_set`, `part_archive`, `attachment_add`
  (upload), `attachment_remove`, `attachment_export` (download),
  `package_export` (download).

### 4.4 Part form and offer form

```
[breadcrumbs]  Parts / Add part
[page header]  Add part
[form]
  Name (required)
  Category (required) [v]
  Stock unit [v]              only when adding; hint: It cannot be changed later.
  Quantity in stock [__]      only when adding
  Location
  Manufacturer   MPN   Package
  Parameters                  line list
  [group: Dimensions]  Length  Width  Height  Diameter  Pin pitch  Pin count  Row spacing  Weight
                       Mounting holes (line list)   Notes on dimensions
  Tags                        line list
  Description   Notes
  Extra data                  JSON
  (Save part: primary)  (Cancel)
```

- **Operations:** `catalog_describe`, then `part_create`; or `part_get`, then
  `part_update` with `expected_revision` and only the changed fields. Saving
  leads to the part detail page.
- **Hints.** Name: "What you would search for, for example “10k 0805 1% resistor”."
  Parameters: "One per line, for example “resistance: 4k7”." Mounting holes: "One per
  line: x, y and diameter in mm, for example “3.5, 3.5, 3.2”." Tags: "One per line, for
  example “smd”." Extra data: "One JSON object, for example {"reel": 7}."
- **Missing or damaged.** "Error: enter a name." and "Error: choose a category." at the
  fields. Without a usable `expected_revision` the summary says "the form is not
  complete. Open it again."
- **What a form sends.** When adding, an empty field is left out of the input.
  `offer_set` and `bom_set_lines` replace the record, so their forms always send every
  field and leave out the empty ones. `part_update` and `project_update` patch it: the
  server compares each field with the text that the form shows for the stored record
  and sends only the differences:

  | Change in the form | In the patch |
  |---|---|
  | A field of one value was emptied, also one of the dimensions | `null` for that field |
  | "Name", "Category" or "Slug" was emptied | No operation is called. Error at the field: "Error: enter a name.", "Error: choose a category.", and the same for the slug |
  | A parameter line was removed | `null` for its key |
  | A key at the top level of the extra data was removed | `null` for that key. A changed key is sent with its whole value |
  | All mounting holes were removed | `null` for `mounting_holes`. Otherwise a changed list is sent whole |
  | The tags were changed | The whole list, which may be empty |

  Two texts that stand for the same value are no difference: `2.50` and `2.5`, `4k7` and
  `4.7 kΩ`, or the same extra data with other spaces. A `null` in the extra data removes
  its key. When nothing differs, no operation is called and the answer is that of a
  success. This is also what a second submit of the same changes gets.

- **Line breaks.** A browser submits each line break of a textarea as CR LF, while
  stored text normally has LF. In every form the server therefore turns CR LF, and a CR
  alone, in the submitted text into LF before it compares, validates or sends it. The
  content of an uploaded file is not changed. The comparison with a stored value treats
  CR LF and CR in that value as LF too, so CR LF in place of LF is never a difference.
- **Possible duplicate:** the error summary lists the candidates as links to their
  pages with their stock, instead of fields, and after them a link to the checkbox
  that follows. Below the category field the form then
  shows the checkbox "This is a different component. Save it anyway."
  (`allow_duplicate`). It is never shown before.
- **Offer form:** Supplier (required), SKU, Listing URL, Currency (required), Pack
  quantity, Minimum order, Price breaks (line list), Notes, Last checked
  (`YYYY-MM-DD`). Primary "Save offer", calls `offer_set`. When editing, an `actions`
  row with the link-button "Remove offer" follows the form, also for a retired offer.
  It leads to a confirmation page (section 5.4).
- An empty pack quantity or minimum order is 1. Without a supplier or currency the errors
  are "Error: enter a supplier." and "Error: enter a currency code, for example USD."
- **Hints of the offer form.** Price breaks: "One per line: smallest quantity and price of
  a pack, for example “100: 0.21”." Last checked: "For example 2026-12-24."
- **Offer of an archived part.** The description list has the labels of the form, without the
  fields that are empty. Quantities have the stock unit and prices the currency
  (section 6.2): "100 pcs: 0.21 USD". The listing URL is the link of section 3.11 to the
  listing, "Example Parts on example.com", or plain recorded text when it is not valid. The
  page has the info alert of an archived part (section 4.3).
- **Last checked** becomes `checked_at` at midnight UTC of that day
  (`2026-12-24T00:00:00.000Z`). When the date is still that of the stored timestamp, the
  stored timestamp is sent, so that saving another field does not change the time. The
  field is empty when adding.
- **Offer form, sentence.** A sentence before the form says what SPEC R13 does.
  Adding: "A part has one offer per supplier and SKU, or per supplier and listing
  URL when there is no SKU. If this offer already exists, saving replaces it."
  Editing a retired offer: "This offer is retired. Saving makes it active again."
- **Primary:** the name and category; "Save part" and "Save offer" are the primary
  buttons. **Empty state:** does not apply. **Narrow:** fields take the full width.

### 4.5 Stock movements

```
[page header]  Stock movements
               412 movements
[list region]
  [filter form]  [description list: Part, only when the filter is set]
                 Project [v]   (Apply)  Clear filters
  [table: Stock movements, newest first]
    When | Part | Change | Reason | On hand after | Project | By | Note
  [pagination]
```

- **Primary:** the table. The page has no primary button and changes nothing; its
  first line below the header is "To correct the stock of a part, open the part
  and record a count."
- The part filter comes from a link on the part page and stays as a hidden input
  until "Clear filters". The description list shows the part's name (section 3.7).
  When `part` is not an id, the error is in the summary only, and the form has
  neither the list nor the hidden input, so that the next submit works.
- **Empty:** "No stock movements yet." or "No movement matches. Clear the filters."
- **Narrow:** no change; the table scrolls inside its region.
- **Operations:** `stock_log`; `project_list` (select); `part_get` (name of the
  filtered part).

### 4.6 Projects list and project form

```
[page header]  Projects                                    (Add project: primary)
               3 projects
[list region]
  [filter form]  Status [v]  (Apply)
  [table]  Name | Status | Currency | Updated
  [pagination]
```

- **Primary:** the table; "Add project" is the primary button. On the form, the name.
- **Narrow:** the table keeps its columns; the form's fields take the full width.
- **Status filter:** "Active" (the empty value), "Archived", "All". **Status column:**
  the plain text "Active", or the badge "Archived".
- **Empty:** "No projects yet. Add a project to plan its parts." With a status
  filter: "No project matches. Clear the filters." After the last page: "There are no
  projects on this page. Open the first page."
- **An invalid `status`:** the page has the error summary "Error: the list is not
  shown." and no status line, and the list region holds only the filter form.
- **Project form:** Name (required), Slug (adding, hint: "Used in links and
  commands. Left empty, it is made from the name."; editing, required, hint: "Used
  in links and commands."), Costing currency, Description. Primary "Save project".
  Section 4.4 says how an emptied field is sent. An edit whose `expected_revision` is
  missing or no number saves nothing (422), because without a revision the operation
  would replace what somebody else saved: "the form did not arrive completely. Submit
  it again." The form then has the current revision and "Now stored: …" at each field
  that differs, as after a revision conflict.
- **Operations:** `project_list`, `project_create`, `project_get`,
  `project_update` with `expected_revision`.

### 4.7 Project detail

```
[breadcrumbs]  Projects / Desk lamp
[page header]  Desk lamp  [Archived]      (Add BOM line: primary) (Edit project) (Archive project | Restore project)
               12 lines, 2 short, 1 without a price
[recorded text: description]
[panel: Bill of materials]
  [list region]
    [filter form]  Builds [1]  Currency [__]  (Apply)
    [description list: totals]  Parts cost 14.2 USD   To buy 3.1 USD, 2.4 EUR
    [sentence per warning]
    [table]  Part | Required | On hand | Short | References | Allocated | Offer | Unit price | Line cost | Buy | Buy cost | Actions
    [actions]  (Download CSV) (Download Markdown) (Download JSON)
[panel: Take parts from stock]
  Builds [1]   [ ] Take what is available when stock is short   (Take from stock)
[panel: Allocated parts]
  [table]  Part | Quantity
```

- **Primary:** the BOM and its shortages. The status line is `#list-count`. It always
  counts the lines; "short" and "without a price" are left out when they are 0.
- **Sortable columns:** Part, Required, On hand, Short, Allocated. The BOM is
  complete on one page.
- **Short:** quantity plus the badge "Short"; empty when nothing is missing. An
  unpriced line has the badge "No price" in the "Unit price" cell. Buy and Buy cost
  are empty when nothing has to be bought.
- **Warnings:** each entry of `warnings` from `bom_get`, for example that a pinned
  offer is retired and was ignored, is a sentence "Warning: " followed by the entry
  as recorded text. They are between the totals and the table, inside the list
  region, so they change with it. `?notice=` still shows its alert at the top.
- **Offer column:** the offer text of section 3.8 for the selected offer, as recorded
  text without a link: `Example Parts, C17414`. When `pinned_offer_id` equals
  `offer_id`, " (pinned)" follows. An unpriced line shows the offer it names in the
  same way. The cell is empty when the part has no offer in use. A
  retired offer is never selected; the warning says that its pin was ignored.
- **Caption** of the table: "BOM lines".
- **An invalid `builds` or `currency`,** for example `builds=0`: the page has the error
  summary "Error: the BOM is not shown." and no status line, and the list region holds
  only the filter form, without totals, warnings, table and download links. The other
  panels stay. A download that is refused, also for an unknown `format`, answers with
  this page.
- **Totals:** one amount per currency, separated by commas, never added up.
- The download links carry the current builds and currency, so they are inside the
  list region and change with it.
- **"Archive project"** is a link to a confirmation page (section 5.4).
- **BOM line form** (`/bom/new` and "Edit"): Part (only when adding: a select filled by
  a search field above it), Quantity for one build (required), References, Offer (only
  when editing), Notes. Primary "Save line".
- **Adding a line.** The search for the part is a filter form without htmx on
  `/projects/{slug}/bom/new`. The select holds the first 50 matches without the
  parts that already have a line, because `bom_set_lines` would replace that line
  (SPEC R22). A sentence between the search and the form names the matches that were
  left out: "Already in this BOM: “10k 0805 1% resistor”. Open its line to change
  it." Each name is a link to its line. When no match is left, an empty state takes
  the place of the form: "No other part matches. Search for another part or add a
  part." After an error the select also holds the submitted part, unless that part
  has a line by now; then the sentence names it. There is no field "Offer", because
  the offers depend on the part; a sentence before the form says "To pin an offer,
  save the line and then edit it." Several names are "Already in this BOM: “A”, “B”.
  Open their lines to change them." Without a search the select holds the first 50
  parts. The search of a form that comes back is empty. A line that someone adds between loading the form
  and saving it is still replaced: `bom_set_lines` has no way to refuse it.
- **Editing a line.** The form starts with a description list (section 3.7): Part,
  linked to its page, then the values of the row for one build that are not fields:
  On hand, Short, Allocated, Unit price, Line cost, Buy, Buy cost, without those that
  are empty. Nothing else on the page repeats them. An unpriced line that names an
  offer also has "Supplier" after "Allocated", with the text of the offer column: the
  supplier is known although the price is not. After the form come the panel "Alternative offers", when
  there are any, and an `actions` row with the link-button "Remove line", which
  leads to a confirmation page (section 5.4). References is a textarea like Notes,
  because a text input would drop the line breaks of stored references. When the line
  was removed while the form was open, saving answers "BOM line not found" and does not
  add it again.
- **The pin of a line.** "Offer" shows the pin, `pinned_offer_id`, and never the
  selected `offer_id`: that one is also set when nothing is pinned, and saving it would
  pin today's cheapest offer. Opening and saving a line without changes keeps its pin:

  | The line is | "Offer" shows | Saving sends |
  |---|---|---|
  | Not pinned (`pinned_offer_id` is absent) | "Cheapest" | No `offer_id` |
  | Pinned | The pinned offer | Its id |
  | Pinned to an offer that is retired | That offer with "(retired)" and the hint of the example in section 3.8 | Its id |

- **Alternative offers:** the `alternatives` of the line from `bom_get`. The table
  has the caption "Alternative offers" and the columns Supplier | SKU | Unit price
  (calculated) | Line cost (calculated) | Buy | Buy cost (calculated). An amount that
  is missing, because the offer has no price or its cost is too large, is an empty cell,
  and "Buy" is then the shortage. The table has no
  actions: an offer is pinned with the field "Offer".
- **Empty:** "This project has no parts yet. Add a BOM line." replaces the content
  of the BOM panel; the "Take parts from stock" panel is then not rendered. The BOM of
  an archived project has only the first sentence. The panel "Allocated parts" is
  rendered only when it has rows.
- **Archived:** info alert and "Restore project" as in section 4.3. "Add BOM line",
  "Edit project" and the panel "Take parts from stock" are not rendered; the filter
  form and the downloads remain. The action of a line is "View" instead of "Edit": a page
  "BOM line" with the info alert and one description list, which has the values of the
  row, then the quantity, references, offer and notes.
- **Taking when nothing is left to take** succeeds and changes nothing.
- **Narrow:** the table keeps its columns and scrolls. Part, required, on hand and
  short come first for this reason.
- **Operations:** `project_get`, `bom_get`, `bom_export`, `bom_set_lines`,
  `bom_remove_lines`, `bom_allocate`, `project_update`, and `part_search` (the parts to
  add) and `part_get` (the offers of the part) for the line form.

### 4.8 Suppliers

```
[page header]  Suppliers
               7 suppliers
[list region]
  [table]  Supplier | Actions: Show parts
  [pagination]
```

- **Primary:** the table. "Show parts" links to `/parts?supplier=<name>`. The supplier
  name in the first cell is plain recorded text, because there is no supplier page.
- A supplier is created by its first offer and cannot be edited; the page says so
  in one sentence below the header.
- **Empty:** "No suppliers yet. A supplier appears when you add an offer to a
  part." **Narrow:** no change. **Operations:** `supplier_list`.

### 4.9 Import and export

```
[page header]  Import and export
[split]
  main                                           aside
  [panel: Import a .buhin file]                  [panel: Export a .buhin file]
    Parts that already exist                       Parts to export
      (•) Keep my version                            (•) All parts
      ( ) Replace …                                  ( ) The parts of a project
    [ ] Import parts that may be duplicates        Project [v]
    [ ] Add the stock in the file                  [ ] Include stock and location
        (new parts only)                           (Download .buhin file)
    File (required)
    (Import file: primary)  (Check file)
```

- **Primary:** "Import file". "Check file" posts the same form to another address
  (`formaction`) and shows what the file contains without importing it. The file
  has to be chosen again afterwards, and the hint of the file field says so: "At most
  256 MiB. After “Check file”, choose the file again to import it."
- The export panel states: "The file contains names, notes, extra data and listing
  links as they are stored. Read them before you share it." The warnings of
  `package_export` are not shown, because the answer is the file.
- **Result page** of the two buttons of the import: section 5.3.
- Exporting is a GET form, because it changes nothing. The file and the package have the
  name of the project, or "Buhin parts" for all parts.
- **An export that is not possible** is answered with this page and "Error: nothing was
  exported.", with the values in the export form. What is wrong is an error at its control,
  or, without a control, in the summary:

  | Cause | Error |
  |---|---|
  | `parts=project` without a project | At "Project": "Error: choose the project." |
  | "All parts" together with a project, which is never ignored | At "Project": "Error: “All parts” does not use a project. Choose “None”, or choose “The parts of a project”." |
  | A project without parts, or with archived ones only | At "Project": "Error: this project has no parts to export. Choose another one." |
  | "All parts" of an inventory without parts | In the summary: "There are no parts to export yet." |
  | A limit of the package format | In the summary: the message of the error |

- **Empty state:** without a part that is not archived, "There are no parts to export yet."
  takes the place of the sentence and the form of the export panel. After an export that was
  not possible the form is always there, because the errors link to its controls.
  **Narrow:** import first, then export.
- **Operations:** `package_import`, `package_inspect`, `package_export`,
  `project_list` (select), `project_get` (the name of the project) and `part_search` (for its
  `total`).

### 4.10 Login and error pages

- **Login:** page header "Log in", one form with "Access token (required)", hint
  "`buhin serve` printed it when it started.", primary "Log in". It calls no
  operation. A page that needs the token redirects to `/login` with status 303. A
  request of htmx for a list is answered with status 401 and this page instead, without
  an error: htmx follows a redirect by itself and would look for `#list` on the login
  page, while it puts the `#main` of an error into the page. After a wrong token the same page has the error "Error: this token
  is not valid. Copy it again from the output of `buhin serve`." at the field, and the
  field is empty.
- **Error page:** the shell, an error summary without a list, a page header, and
  one link-button. It has no breadcrumbs. Every error page has the status of section
  5.3.

  | What happened | Page header | Error summary | Link-button |
  |---|---|---|---|
  | No page has this address | Page not found | "Error: there is no page at this address." | "Open dashboard" |
  | The part does not exist | Part not found | "Error: there is no part at this address." | "Show parts" |
  | The offer does not exist, or was removed | Offer not found | "Error: this part has no such offer. It may have been removed." | "Open part" |
  | The attachment does not exist, or was removed | File not found | "Error: this part has no such file. It may have been removed." | "Open part" |
  | The project does not exist, or has another slug by now | Project not found | "Error: there is no project at this address. Its slug may have changed." | "Show projects" |
  | The project has no line for this part | BOM line not found | "Error: this BOM has no such line. It may have been removed." | "Open project" |
  | A request was refused (section 5.3) | Request refused | "Error: Buhin did not accept this request." | None; the sentence of section 5.3 |
  | Any other error of a page | The page could not be loaded | "Error: " and the message of the error, or for `io` the text of section 5.3 | "Open dashboard" |
  | Any other error of a write | Nothing was saved | "Error: " and the message of the error, or for `io` the text of section 5.3 | "Open part" or "Open project" for the record in the address, otherwise "Open dashboard" |

### 4.11 What the pages need from the operations

SPEC section 6 names the operations but leaves these details to their schemas.
The patterns rely on them. If an operation does not provide one, the page does not
compute it: the operation is changed first.

Order is presentation. `bom_get` returns every line in one stable order and has no sort
input, so the project page may put the lines it received into the order that `sort` and
`dir` of section 4.13 name: a stable sort by one of the five columns, on values the
operation returned. A line without a shortage comes last in both directions of "Short".
The page computes no other value: no cost, no sum, no shortage.

| Operation | Needed |
|---|---|
| `part_search` | Filters for supplier (by name), tag, one parameter range, stock state and "include archived"; a stable order when there is no text; `limit`, `offset`, `total` |
| `part_get` | The part's offers oldest first, with the retired ones last |
| `stock_log` | Newest first; the part's name and stock unit and the project's slug in each row, because `Movement` holds only ids; `limit`, `offset`, `total` |
| `project_list` | Filter by status; `total` |
| `supplier_list` | `total` |
| `part_update`, `project_update` | `null` clears every field that the form can empty, except name, category and slug |
| `project_get` | The part's name and stock unit in each allocation |
| `bom_get` | The part's name and stock unit in each line; the same order of lines on every call; `pinned_offer_id`: the line's own pin exactly as stored, also when that offer is retired, and absent when the line is not pinned. It is separate from `offer_id`, the selected offer or the one that an unpriced line names |
| `bom_set_lines` | Accepts as `offer_id` a retired offer when the line is already pinned to it, so that saving the line again keeps the pin |
| `bom_allocate` | With `partial`: the part's name and stock unit in each reported shortage |
| `package_inspect` | The package's name, author, creation time and `warnings`; for each part its name, category, package, manufacturer, MPN and stock unit, the number of its offers and of its attachments, its stock when the file has it, and what the import would do: its action, matching local parts and reason |
| `package_import` | In each outcome, for each part: its name, its id when it is in the store, and the reason; for a conflict also the id and name of each stored part it matched |

### 4.12 Addresses of writes and downloads

These are all addresses besides the pages above and the three files under
`/static/`. "The form again" in section 5.3 means the page that contains the form.
The last column is the target of the redirect after a success, with its notice
code; section 5.3 says when a result page comes instead. An address of a write that
is also a page of the first table answers GET with that page and changes nothing.

| Method and URL | Operation | After success |
|---|---|---|
| `POST /parts` | `part_create` | `/parts/{id}`, `saved` |
| `POST /parts/{id}` | `part_update` | `/parts/{id}`, `saved` |
| `POST /parts/{id}/archive`, `POST /parts/{id}/restore` | `part_archive` | `/parts/{id}`, `archived` or `restored` |
| `POST /parts/{id}/stock` | `stock_add`, `stock_remove`, `stock_set` | `/parts/{id}`, `stock-recorded` or `stock-unchanged` |
| `POST /parts/{id}/attachments` | `attachment_add` | `/parts/{id}`, `saved` |
| `POST /parts/{id}/attachments/{attachment_id}/remove` | `attachment_remove` | `/parts/{id}`, `removed` |
| `POST /parts/{id}/offers`, `POST /parts/{id}/offers/{offer_id}` | `offer_set` | `/parts/{id}`, `saved` |
| `POST /parts/{id}/offers/{offer_id}/remove` | `offer_remove` | `/parts/{id}`, `removed` or `retired` |
| `POST /projects` | `project_create` | `/projects/{slug}`, `saved` |
| `POST /projects/{slug}` | `project_update` | `/projects/{slug}`, `saved` |
| `POST /projects/{slug}/archive`, `POST /projects/{slug}/restore` | `project_update` | `/projects/{slug}`, `archived` or `restored` |
| `POST /projects/{slug}/bom`, `POST /projects/{slug}/bom/{part_id}` | `bom_set_lines` | `/projects/{slug}`, `saved` |
| `POST /projects/{slug}/bom/{part_id}/remove` | `bom_remove_lines` | `/projects/{slug}`, `removed` |
| `POST /projects/{slug}/take` | `bom_allocate` | `/projects/{slug}`, `allocated` |
| `POST /sharing/import` | `package_import` | Always a result page |
| `POST /sharing/check` | `package_inspect` | Always a result page |
| `POST /login` | None | `/`, no notice |
| `GET /parts/{id}/attachments/{attachment_id}` | `attachment_export` | The file |
| `GET /parts/{id}/package` | `package_export` with this part | The `.buhin` file |
| `GET /projects/{slug}/bom/export` | `bom_export` | The file, in the `format` of section 4.13 |
| `GET /sharing/export` | `package_export` | The `.buhin` file |

A project is changed under its old slug and the redirect uses the new one.

### 4.13 Query parameters

Every parameter is optional, and an empty value is the same as none. A name that is
not listed for the page is ignored.

| URL | Name | Value |
|---|---|---|
| `/parts` | `query` | Free text |
| | `category` | A category id |
| | `in_stock` | Empty: any stock. `true`: in stock. `false`: out of stock |
| | `supplier` | The name of a supplier |
| | `tag` | One tag |
| | `param` | A parameter key |
| | `min`, `max` | The range of `param`, in electronics notation |
| | `archived` | `true`: archived parts are included |
| `/stock` | `part` | A part id |
| | `project` | A project slug |
| `/projects` | `status` | Empty or `active`: active. `archived`: archived. `all`: both |
| `/parts`, `/stock`, `/projects`, `/suppliers` | `page` | A number from 1 (section 3.13) |
| `/projects/{slug}` | `sort` | `part`, `required`, `on_hand`, `short` or `allocated` |
| | `dir` | `asc` (also when empty) or `desc` |
| `/projects/{slug}`, `/projects/{slug}/bom/export` | `builds` | A whole number from 1; empty: 1 |
| | `currency` | A currency code; empty: chosen by the costing rule |
| `/projects/{slug}/bom/export` | `format` | `csv`, `markdown` or `json` |
| `/projects/{slug}/bom/new` | `query` | Free text that finds the part to add |
| `/sharing/export` | `parts` | `all` (also when empty) or `project` |
| | `project` | A project slug, needed with `parts=project` |
| | `include_stock` | `true`: stock and location are included |
| Every redirect target of section 4.12 | `notice` | A code of section 5.3 |

## 5. Interaction rules

### 5.1 Forms

1. Labels are visible, required fields are marked, and the server validates
   (section 3.7).
2. When validation fails, the server answers with the same page: the title starts
   with "Error: ", the error summary has focus and links to each invalid control,
   each invalid control has its message, and every entered value is still there
   except files and the login token.
3. All errors that the page can find are shown at once. An operation reports its
   first error only; that one is placed by `details.field` as section 3.7 says.
4. The first submit button of a form in the source is its main one, because Enter
   activates it. It is `button-primary` when the page's primary button is in this
   form, and secondary otherwise, as in "Take parts from stock" and "Add file".

### 5.2 Hidden fields

| Field | On |
|---|---|
| `csrf` | Every POST form |
| `idempotency_key` | Every POST form except file uploads and login. The server creates a new random one each time it renders an empty or freshly loaded form, and repeats the submitted one when it shows the form again after an error |
| `expected_revision` | Part form and project form when editing |

Because of the key, submitting twice has the effect of submitting once. The key belongs
to one operation: when "Change stock" is sent again with an option of another operation
(section 4.3), both changes are recorded.

### 5.3 Feedback after a write

- **Success:** status 303 to the target of section 4.12 with `?notice=<code>`.
  The page shows the success alert for the code. The URL never carries message
  text; an unknown code shows nothing.

  | Code | Text |
  |---|---|
  | `saved` | Saved. |
  | `archived` | Archived. |
  | `restored` | Restored. |
  | `removed` | Removed. |
  | `retired` | The offer is kept as retired, because stock movements or BOM lines refer to it. |
  | `stock-recorded` | Stock change recorded. |
  | `stock-unchanged` | The count matches the stock. Nothing was recorded. |
  | `allocated` | The parts were taken from stock. |

- **Result page:** when the operation returned `warnings`, when `bom_allocate`
  left a shortage, and after every import or check, the POST is answered with
  status 200 and a page of its own: breadcrumbs, an alert, the page header, the
  content of this table, and one link-button. The breadcrumbs are those of the page
  that holds the form, with its last item as a link, and then the result page:
  "Projects / Desk lamp / Not all parts were taken". The import and export page has no
  breadcrumbs, so its result pages have "Import and export / Import finished" and
  "Import and export / Contents of the file". After a confirmation page they are those
  of the part or project: "Parts / 10k 0805 1% resistor / Saved with warnings".
  Reloading it is harmless. The browser asks whether to send the form again, the key
  replays the result, and an import can be repeated (uploads carry no idempotency key
  per section 5.2 and ARCHITECTURE section 7 rule 7, so reloading an import posts the
  file again and reports already-imported parts as skipped under "Keep my version"
  without changing the store). One exception: an edit with warnings
  finds no difference the second time, so the answer is the redirect with "Saved."

  | Write | Page header | Content | Link-button |
  |---|---|---|---|
  | Part added or changed | Part saved | None | "Open part" |
  | Offer added or changed (`offer_set` returns no warnings today, so this page does not exist yet) | Offer saved | None | "Open part" |
  | BOM line added or changed | BOM line saved | None | "Open project" |
  | Parts taken, with a shortage | Not all parts were taken | None | "Open project" |
  | Any other write that returned warnings | Saved with warnings | None | "Open part" or "Open project" |
  | Import | Import finished | The outcomes | "Show parts", to `/parts` |
  | Check | Contents of the file | The contents of the file | "Import and export", to `/sharing` |

  - **Alert.** With warnings or shortages it is the warning alert "Warning: check
    these points." with one list item each. A shortage reads "“10k 0805 1% resistor”:
    4 pcs short". Without any, a check has the success alert "The file is valid."
  - **Alert of an import.** Its title counts the parts of each outcome, also when a
    count is 0: "Import finished: 3 parts created, 0 replaced, 2 skipped, 1 in
    conflict." It is a success alert when there are neither warnings nor conflicts.
    Otherwise it is the warning alert, the title starts with "Warning: import
    finished: ", and the warnings are its list.
  - **Outcomes:** a panel for each outcome that has parts, in this order: Created,
    Replaced, Skipped, Conflicts. Its table has the outcome as its caption and the
    columns Part | Reason. The reason of a conflict links to each stored part that
    the incoming part matched. Created and replaced parts have no reason. “X” and “Y” are the
    names of the stored parts:

    | Reason | Text |
    |---|---|
    | `exists` | "You already have this part." |
    | `similar` | "It looks like “X”, “Y”. If all such parts of the file are different components, import it again with “Import parts that may be duplicates”." |
    | `several_targets` | "It matches different parts of yours: “X”, “Y”. Correct their manufacturer or MPN, then import again." |
    | `shared_target` | "Another part of the file matches the same part of yours: “X”. Edit that part or fix the duplicate in the file, then import again." |
    | `archived` | "“X” is archived. Restore it, then import again." |
    | `stock_unit` | "“X” has another stock unit, which cannot be changed. Keep the existing part, or add a separate part with the other stock unit." |
    | `offer_limit` | "“X” would have too many offers. Remove some, then import again." |
    | `attachment_limit` | "“X” would have too many files. Remove some, then import again." |

  - **Contents of the file:** the sentence "Nothing was imported. The table shows
    what importing with these options would do."; a description list with Name, Author
    and Created of the package; and a table with the caption "Parts in the file", in
    the order of the file, with the columns Part | Action | Reason | Category | Package |
    Manufacturer and MPN | Offers | Files | Stock. Action is Create, Replace, Skip or
    Conflict. Reason is empty for Create, "Replaces “X”." for Replace, "You already have
    “X”." for Skip (or "You already have this part." without a local part), and the
    conflict reason from the table above for Conflict, linking each matching stored part
    “X” to its page. The category is text without a badge. Offers and Files
    are counts. Stock is empty when the file has none. A description list leaves out an empty
    author. Without parts, the empty state "The file contains no parts.
    Choose another file." takes the place of the table.

- **Failure:** nothing was changed, and the page says so.

  A request can also fail before any operation runs:

  | Cause | Status | Shown as |
  |---|---|---|
  | The CSRF token is missing or old, for example because Buhin was restarted while the form was open | 403 | The form again with the entered values and a new token: "Error: this form was open for too long and nothing was saved. Submit it again." |
  | `Host`, `Origin` or `Sec-Fetch-Site` is refused | 403 | Error page "Request refused", with the sentence "Open Buhin at the address that `buhin serve` printed." |
  | An upload is larger than the limit | 413 | The form again: error at the file field, "Error: the file is larger than 256 MiB. Choose a smaller file." |
  | A page is asked for without the cookie of a login | 303, for a request of htmx 401 | The login page (section 4.10) |
  | The access token is wrong | 401 | The login page (section 4.10) |
  | The hidden field `idempotency_key` is missing, blank or not a key; the body is no form, larger than the limits of ARCHITECTURE section 7, or does not arrive in time | 400, 415, 413 or 408 | Error page "Request refused" |
  | No page has this address, or it takes another method | 404 or 405 | Error page "Page not found" |

  An operation's error is shown by its code:

| Error code | Status | Shown as |
|---|---|---|
| `invalid_input` | 422 | The form again: message at the field, error summary |
| `possible_duplicate` | 409 | The form again: candidates and the checkbox of section 4.4 |
| `conflict`, `unique_key` | 409 | The form again: summary with a link to the existing part, project or offer. For an offer, the summary is "this part already has an offer for this listing. Open Example Parts, C17414." For an attachment, an error at "File": "Error: this part already has another file with this name. Rename your file, or remove the other one first." |
| `conflict`, `archived` | 409 | When the part or project in the address is archived: its page with "Error: this part is archived. Restore it to change it." or "Error: this project is archived. Restore it to change it." When it is the project chosen in a field: the form again, with the error of section 3.8 at that field. Otherwise, for example when the BOM has an archived part: the form again, with the message of the error in the summary |
| `conflict`, `return_exceeds_use` | 409 | The form again: error at "Quantity" |
| `conflict`, `file_exists` | 500 | Error page; the web view never exports onto an existing file |
| `revision_conflict` | 409 | The form again with the entered values, the current `expected_revision`, and "Now stored: …" at each field that differs (section 3.7). "Error: this record was changed while the form was open, and nothing was saved. Compare the fields below. Saving again replaces the stored values." |
| `idempotency_conflict` | 409 | The form again with the entered values and the same key, so that submitting it again gives this answer again and saves nothing twice. The summary has one link. `POST /parts`: "Error: this form was already saved with other values. Look for the part in the list.", link "Parts" to `/parts`. `POST /projects`: the same with "project", link "Projects" to `/projects`. Every other form: "Error: this form was already saved with other values. Open the record to see it.", with the name of the part or project whose id or slug is in the form's address as the link to its page. When a project no longer has this slug, because the first submit changed it, the text and link are those of `POST /projects`. One exception: an edit sends only the fields that differ from the stored record, so the second submit of the same form is another request for the operation. When every value of the form is already stored, the answer is the redirect with `saved`, as for the first submit. The key belongs to one operation: when "Change stock" is sent again with an option of another operation, this error does not occur and both changes are recorded |
| `insufficient_stock` | 409 | The form again: error at "Quantity" with the stock on hand; for a BOM, one summary line per short part, with its name and unit |
| `not_found`, for a record chosen in a select | 422 | The form again with the entered values and the error of section 3.8 at that field. `details.kind` tells which select it is, because no form has a select for a kind of record that the path of its address names |
| `not_found`, for any other record | 404 | Error page (section 4.10). The record is one that the address names |
| `package_invalid` | 422 | The form again: error at "File" |
| `busy` | 503 | The form again: "Error: the inventory is busy and nothing was saved. Submit the form again." |
| `io` | 500 | Error page with a text of its own instead of the message, which can have a path of the computer that runs Buhin: "Error: a file could not be read or written. Check the disk of the computer that runs Buhin, then try again." The API answers with the message |
| `store`, `internal`, `unknown_op`, `idempotency_key_required`, `unavailable`, `unauthorized` | 500 | Error page |

When a form is shown again and the value of a select can no longer be chosen, that select has
the error of section 3.8 and no other one, whatever else failed. The failure keeps its status
and its title: 403 for an old form, 409 for a conflict, 503 for a busy store. A failure that is
shown as an error page stays one.

### 5.4 Destructive actions

Each of these actions starts with a link to a confirmation page and runs only when
the button on that page is pressed. GET on the address shows the page and changes
nothing; POST to the same address performs the action (section 4.12).

```
[breadcrumbs]  Parts / 10k 0805 1% resistor / Archive part
[page header]  Archive “10k 0805 1% resistor”?
[confirmation] It disappears from searches and cannot be changed until you restore it. …
               (Archive part: danger)  (Cancel)
```

| Button | Address | Page header | Sentence | "Cancel" leads to |
|---|---|---|---|---|
| Archive part | `/parts/{id}/archive` | Archive “10k 0805 1% resistor”? | "It disappears from searches and cannot be changed until you restore it. Its stock and history are kept." | The part |
| Archive project | `/projects/{slug}/archive` | Archive “Desk lamp”? | "It cannot be changed until you restore it. Its BOM and the parts taken for it are kept." | The project |
| Remove offer | `/parts/{id}/offers/{offer_id}/remove` | Remove the offer “Example Parts, C17414”? | "The offer and its prices are deleted, which cannot be undone. If a stock movement or a BOM line refers to the offer, it is kept as retired instead." | The offer form |
| Remove line | `/projects/{slug}/bom/{part_id}/remove` | Remove “10k 0805 1% resistor” from the BOM? | "The line is deleted with its references and notes, which cannot be undone. Stock already taken stays with the project." | The form of the line |
| Remove file | `/parts/{id}/attachments/{attachment_id}/remove` | Remove “reel-label.png”? | "The file is no longer attached to this part. To undo this you need the original file." | The part |

- "Cancel" leads to the page that has the link to the confirmation, so the user is
  back where they came from. Each confirmation page is linked from one page only.
- The breadcrumbs are those of the page that "Cancel" leads to, with its last item as
  a link, and then the text of the button.
- When the POST fails and section 5.3 says "the form again", this is the confirmation
  page with the error summary.
- **Operations:** `part_get` or `project_get` for the page, and `bom_get` for a line.

All other writes run at once. Stock changes are not confirmed, because the
ledger records them and an opposite change or a count corrects them. Restoring
needs no confirmation (section 3.7, form with one button). An import that replaces
needs the explicit radio of section 3.8.

### 5.5 htmx

htmx 2.0.11 is the only script. It is one file in the repository, part of the
binary, and served from Buhin's own origin as `/static/htmx.min.js`.

1. htmx is used for two things only: submitting the filter form inside the list
   region, and sort links. Everything else is an ordinary page load. A POST never
   uses htmx.
2. The only attributes are those of the examples, with exactly these values:
   `hx-get` (equal to the `href` or `action` of the same element),
   `hx-target="#list"`, `hx-select="#list"`,
   `hx-select-oob="#list-count:innerHTML"`, `hx-swap="outerHTML"`,
   `hx-push-url="true"`, `hx-indicator="#list-loading"`.
3. The server ignores that htmx sent the request and always returns the complete
   page, so the response is the same with and without scripts. htmx takes `#list`
   and the content of `#list-count` from it. The one exception is a request without
   the cookie of a login (section 4.10).
4. **Focus:** the element that started the request has an id (`filter-submit`,
   `sort-…`) that exists in the new content, so htmx returns focus to it. If Enter
   was pressed in a field, that field keeps focus in the same way. The status line
   announces the new count.
5. **Errors:** the configuration in section 3.1 makes a response with status 4xx or
   5xx replace `#main`; its error summary takes focus. A page with an error summary
   contains no `hx-*` attribute at all, whatever request led to it. The next submit
   or sort is then an ordinary page load, which removes the summary and brings back
   the status line. A swap of `#list` would leave the old error above a correct
   list.
6. **History:** the URL changes with every swap. The Back button loads the page
   from the server again, because the configuration turns off htmx's copy of pages
   in browser storage. The one thing htmx still stores, for the open tab only, is
   the current URL.
7. When the server cannot be reached, htmx changes nothing: the old list and URL
   stay. Any other link shows the browser's own error page.
8. The configuration also turns off the `<style>` element htmx would insert, which
   the Content-Security-Policy blocks, and everything that needs `eval`.

### 5.6 Keyboard

- Everything works with Tab, Shift+Tab, Enter, Space and the arrow keys.
  There are no custom shortcuts and no key handlers.
- Focus order is source order. The skip link is first.
- Focus is always visible and is never trapped.

### 5.7 Lists

- Filters, sort order and page are the query parameters of section 4.13. Copying the
  URL copies the view.
- An invalid filter value is an `invalid_input` error at its field; the list is
  not shown until it is corrected. An unknown `sort` or `dir` is ignored.

## 6. Content rules

### 6.1 Wording

- The interface is in English, in plain and complete sentences, without
  exclamation marks. Labels, buttons and headings use sentence case. A button or
  label has no full stop; a sentence has one.
- The same thing always has the same name: part, offer, supplier, project, BOM
  line, stock, location, file (for an attachment), actor ("By").
- A button is a verb and its object: "Save part", "Add offer", "Remove file".
  Never "OK", "Submit", "Yes" or "Delete". The exceptions are "Cancel", "Search",
  "Apply" and "Log in".
- An error says what is wrong and what to do: "Error: enter a quantity of 1 or
  more." It does not apologise and does not show an error code. When the
  operation's error has a hint written for agents, the page uses its own text; the
  fallback is the message of the error.
- An empty state says what is missing and what to do.
- Numbers of things use the right form: "1 part", "2 parts", "0 parts".

| Stored value | Shown as |
|---|---|
| Reason `purchase`, `return`, `import`, `use`, `broken`, `lost`, `adjust` | Bought, Returned, Imported, Used, Broken, Lost, Adjusted |
| Kind `model3d`, `source`, `datasheet`, `image`, `footprint`, `symbol`, `other` | 3D model, Model source, Datasheet, Image, Footprint, Symbol, Other |
| Category, stock unit, parameter key | As stored, because the same word is used in commands |

### 6.2 Formats

| Value | Format | Example |
|---|---|---|
| Quantity | Digits without grouping, a no-break space, the stock unit. The same text can be typed back into a form | `1250 pcs` |
| Stock change | With `+` or the minus sign `−` (U+2212) | `+100 pcs`, `−5 pcs` |
| Parameter | The canonical text of the store | `4.7 kΩ` |
| Dimension | Number, no-break space, unit | `1.25 mm` |
| Money | The stored decimal, a no-break space, the currency code. Never rounded, padded, converted or shown with a symbol | `0.0021 USD` |
| Several currencies | One amount each, never a sum | `3.1 USD, 2.4 EUR` |
| Date | ISO, inside `<time datetime>` with the stored timestamp | `2026-12-24` |
| Date and time | ISO to the minute, in UTC and marked so, inside `<time datetime>` | `2026-12-24 10:00 UTC` |
| File size | One decimal, powers of 1000: B, kB, MB. Limits are written as the specification does | `18.2 kB`, "at most 256 MiB" |

Lists use the date; stock movements use date and time. The functions `date` and
`date_time` in `ui/time.rs` render the two `<time>` formats, because a page cannot
write the element itself (section 8.1, S8). Relative times ("2 hours ago") are not
used. A number is entered with a decimal point; a comma is an error
that says so. Prices the store calculated have "(calculated)" in their label.

### 6.3 Recorded text

- Text from the store is shown through `recorded_text` (section 3.18): always
  escaped, never rendered as HTML or Markdown, never made into a link.
- The only stored value that becomes a link to another site is an offer's listing
  URL, and only as section 3.6 says.
- Recorded text never appears as if Buhin had said it: it stands under a label
  ("Notes", "By"), in a table column, or in quotation marks inside a sentence.
- Text the interface builds from a stored name puts the name in “ ”.

## 7. Accessibility checklist

The web view meets WCAG 2.2 level AA. Criteria about audio, video, time limits,
motion input, dragging and flashing do not apply, because nothing here uses them.

| Criterion | Requirement here |
|---|---|
| 1.1.1 Non-text content | Previews have an `alt`; the logo has an empty one beside its name |
| 1.3.1 Info and relationships | Labels, legends, table headers with `scope`, captions, lists and one heading per panel are real elements |
| 1.3.2 Meaningful sequence | Source order is reading order, also when `split` becomes one column |
| 1.3.5 Identify input purpose | The login token has `autocomplete="current-password"`; no other field asks for data about the user |
| 1.4.1 Use of colour | Badges, errors, sort order and the current entry are also words, weight or a border |
| 1.4.3, 1.4.11 Contrast | Only the pairs of section 2.4 are used |
| 1.4.4, 1.4.10 Resize and reflow | Works at 200 % text size and at 320 CSS pixels; only tables and code blocks scroll sideways, inside their region. Only the parts list hides columns, and the part page shows their values |
| 1.4.12 Text spacing | No fixed heights around text: controls, rows and badges have minimum heights |
| 1.4.13 Content on hover or focus | There is none |
| 2.1.1, 2.1.2 Keyboard | Everything works with the keyboard; no trap |
| 2.4.1 Bypass blocks | Skip link to `<main>` |
| 2.4.2 Page titled | The title is the page header (section 3.1) |
| 2.4.3 Focus order | Source order; alerts take focus after a request; no positive `tabindex` |
| 2.4.4 Link purpose | Link text makes sense alone; row actions repeat the row's name in hidden text |
| 2.4.5 Multiple ways | Every part and project is reachable through its list and through search or the dashboard |
| 2.4.6 Headings and labels | They name their content |
| 2.4.7, 2.4.11 Focus visible, not obscured | Section 2.9; nothing is sticky or fixed |
| 2.5.3 Label in name | The visible label starts the accessible name |
| 2.5.8 Target size | Buttons and controls are at least 24 by 24 CSS pixels, and 44 high below 48rem. Links in table rows have rows of at least 28 pixels around them, so targets do not crowd. Links in the list of an alert are smaller than 24 pixels and meet the spacing exception: the gap of section 3.20 puts their centres at least 24 pixels apart |
| 3.1.1 Language of page | `lang="en"`; stored text has no known language and is not marked |
| 3.2.1, 3.2.2 On focus, on input | Nothing happens until a button or link is activated |
| 3.2.3, 3.2.4 Consistency | One shell, one component per purpose, one name per thing |
| 3.3.1, 3.3.3 Errors | Text at the field and in the summary, with what to do |
| 3.3.2 Labels or instructions | Visible labels; formats in the hint |
| 3.3.4 Error prevention | Confirmation pages of section 5.4; the ledger can be corrected |
| 3.3.7 Redundant entry | Entered values are kept after an error, except files |
| 3.3.8 Accessible authentication | The token can be pasted and filled in by a password manager |
| 4.1.2 Name, role, value | Native elements; ARIA only as in section 3 |
| 4.1.3 Status messages | `#list-count` and the alerts have the roles of section 3 |

## 8. Enforcement

### 8.1 Checked by a test

The test reads the source files under `crates/buhin-web/src/` and renders every page
of section 4 against a temporary home in these situations, where they apply: empty,
with data, with an archived record, with a form error, with an invalid filter
(`/parts?min=bad&param=resistance` and `/projects/{slug}?builds=0`), after a
revision conflict, with a retired pinned offer, with a project named "New", as each
confirmation page of section 5.4, as each result page of section 5.3, and with
hostile text (every free text field holds `<b title="x">&'`).

**Source files**

- S1. `ui/tokens.css` equals the CSS block of section 2.2, ignoring whitespace.
- S2. `ui/components.css` contains no colour: no `#` hex value, no colour function
  (`rgb`, `rgba`, `hsl`, `hsla`, `hwb`, `lab`, `lch`, `oklab`, `oklch`, `color`,
  `color-mix`, `light-dark`), no named or system colour. A function counts only with
  its bracket and a name only as a whole word of a value, so that the property
  `color` and `white-space` pass. The deprecated system colours, such as `Window` and
  `ButtonShadow`, count too. Allowed are
  `transparent`, `currentcolor` and `inherit`.
- S3. `ui/components.css` contains no number with a unit except in the two media
  conditions of section 2.7. Allowed literals are `0`, any percentage, `fr`
  values, and unitless numbers as values of `flex`, `flex-grow`, `flex-shrink`,
  `order`, `grid-column` and `grid-row`, and as the count in `repeat()`.
  `calc()`, `min()`, `max()`, `minmax()` and `clamp()` are allowed with allowed
  values inside, plus unitless factors.
- S4. `font`, `font-size`, `font-family`, `font-weight`, `line-height`, `z-index`,
  `transition-duration` and `transition-delay` have a value that is
  one `var()`, or `inherit`, `none` or `0`. The shorthand `transition` uses a
  `var()` for every time and easing.
- S5. `ui/components.css` declares no custom property, and every `var(--x)` in it
  names a property of section 2.2 and has no fallback. Every property of section
  2.2 is used in one of the two files.
- S6. Neither file contains `@import`, `@font-face`, `@keyframes`, `url(`,
  `!important`, `box-shadow`, `outline: none`, `outline: 0`, `position: fixed` or
  `position: sticky`. The at-rules of `components.css` are the two of section 2.7.
- S7. No `.css` or `.js` file exists outside `ui/`, and `htmx.min.js` is the only
  `.js` file.
- S8. Outside `ui/`, no `.rs` file contains `html!`, `html_lazy!`, `PreEscaped`,
  `already_escaped` (the ways `maud` offers to write markup and to skip escaping), a
  `use` that names the macro or gives the crate another name, or
  a string literal with `<` directly followed by a letter, `/` or `!`. Test code is
  exempt.
  Pages therefore cannot write an element or a `class`; they call component
  functions and pass their results to `stack` or `split`.
- S9. `ui/components.css` contains `minmax(0, 1fr)` in the rules for `.page`,
  `.stack`, `.panel` and `.split`, `overflow-wrap: anywhere` in the rule for
  `.cell-location`, `min-width: var(--size-cell-min)` in a rule for row headers of
  `.table`, a `gap` in the rules for `.page` and for the list of `.alert`, and
  `overflow-wrap: break-word` in a rule for the cells of `.table`. It also contains
  `width: 100%` in the rule for `.input`, `max-width: 100%` in the rule for
  `.input-number`, and `min-width: 0` in a rule for the fields of `.filter-form` and
  of `.field-group`.
- S10. Inside `ui/`, `PreEscaped` and `already_escaped` occur nowhere; the document
  type comes from `maud::DOCTYPE`.
- S11. In the narrow block of `ui/tokens.css`, `--text-body` and `--text-code` have the
  size `1rem`. In `ui/components.css` the text of `.input`, `.input-number` and
  `.input-lines` is one of these two tokens, or inherited from `body`.

**Rendered pages**

- P1. No element has a `style` attribute or an attribute whose name starts with
  `on` or `hx-on`. There is no `<style>`. The only `<script>` is the one of
  section 3.1 and is empty.
- P2. `<html>` has `lang="en"`. There is one `<title>`, not empty, that ends with
  ` · Buhin`.
- P3. There is exactly one `<main>`, with the id `main`, and exactly one `<h1>`,
  inside it and not empty.
- P4. There is a `<nav aria-label="Main">`, on every page except login. Every
  `<nav>` has an `aria-label`, and no two on a page are equal.
- P5. The first focusable element in the source is `<a href="#main">`. Focusable
  means `a[href]`, `button`, `input` other than hidden, `select`, `textarea`,
  `summary`, or any element with `tabindex="0"`.
- P6. In source order, a heading's level is at most one more than that of the
  heading before it; the first heading is the `<h1>`. Only `h1` and `h2` occur.
- P7. Every `input` other than hidden, every `select` and every `textarea` has
  exactly one `<label for>` with its id and with text. Every radio is in a
  `<fieldset>` whose first child is a `<legend>` with text.
- P8. Every `<img>` has an `alt` attribute. It is empty only for the logo.
- P9. Every `button` and every `a` has text content that is not blank, not counting
  descendants with `aria-hidden="true"`. Every `button` has `type="submit"`.
- P10. `tabindex` is `0` or `-1`. `autofocus` occurs at most once and only on the
  alert.
- P11. Ids are unique. Every id named by `for`, `aria-labelledby`,
  `aria-describedby`, `list`, `href="#…"`, `hx-target`, `hx-select`,
  `hx-select-oob` and `hx-indicator` exists on the page. The id of every `<h2>` and
  `<caption>` follows from its text as section 3 says.
- P12. The only `hx-*` attributes and values are those of section 5.5, rule 2, and
  they occur only on a GET form or a link inside `#list`. A page with an
  `alert-danger` has none.
- P13. Every value of `class` is in section 8.2.
- P14. The elements and attributes `disabled`, `aria-disabled`, `readonly`,
  `placeholder`, `target`, `type="number"`, `<iframe>`, `<object>`, `<embed>`,
  `<svg>`, `<font>`, `<center>`, `<noscript>`, `<template>`, `align`, `bgcolor`,
  `width` and `height` do not occur, nor does the attribute `form`, which moves a
  control into another form. The only value of `inputmode` is `numeric`.
- P15. Every POST form contains the hidden field `csrf`. A form with
  `enctype="multipart/form-data"` and the login form have no `idempotency_key`; every
  other POST form has it as a hidden field. A POST form with a file input has this
  `enctype`. No form is inside another form, and the
  document has no HTML parse error, after which a browser can build other forms than
  the source shows.
- P16. An `href` is internal when it starts with `#`, or with `/` that no second `/`
  follows, and contains no backslash, white space or control character, with which a
  browser could leave the site. Every other `href` starts with `http://` or
  `https://` in any letter case, and is on an `<a>` with `rel="noopener noreferrer"`.
  `<base>` does not occur.
- P17. Every `<table>` is inside `[role="region"][tabindex="0"]`, has a
  `<caption>` with text, and every `<th>` has a `scope`.
- P18. Every element with `aria-invalid="true"` has an `aria-describedby` that
  names an element with the class `field-error`; the page then has an
  `alert-danger` with a link to the element's id, and a title that starts with
  `Error: `.
- P19. The text `<b title="x">&'` of the test data appears as text, and no element
  `<b>` exists.
- P20. The page has at most one element with the class `button-primary` and at
  most one with the class `alert`. `button-danger` occurs once on each confirmation
  page, which has no `button-primary`, and nowhere else.
- P21. Every form with a control, meaning an `input` other than hidden, a `select` or
  a `textarea`, has an id that is a prefix of section 3.7 plus `-form`. The id of
  each control is that prefix, `-` and its
  `name`, for a radio followed by `-` and its `value`. A file input is the last
  control of its form.
- P22. Every `action` with its method, and the path of every internal `href` that
  starts with `/`, is in the tables of sections 4 or 4.12 or is one of the three files
  under `/static/`. An `href` needs an address that answers GET. A `method` is `get` or
  `post`. The only `formaction` is `/sharing/check`, inside the form with the action
  `/sharing/import`; `formmethod` and `formenctype` do not occur.
  Every query parameter in an `href`, and every `name` in a GET form, is listed for
  its URL in section 4.13.
- P23. `cell-optional` occurs only on `/parts`.
- P24. Every element with the class `field-error` is named by the
  `aria-describedby` of a control with `aria-invalid="true"` or of a `<fieldset
  class="choices">`; for the latter the alert links to its first radio.
- P25. A page of an archived record has no POST form except the one to its own
  `/restore`.
- P26. On `/projects/{slug}/bom/new`, also when `POST /projects/{slug}/bom` answers
  with its form after an error, no `<option>` has the id of a part with a line in
  this BOM as its value. When such a part matches the search, the page links to its
  line.
- P27. On `/stock?part={id}` and on the edit page of a BOM line the form contains a
  `<dl class="description-list">` before its first field, with the part's name, which
  the form shows once.
- P28. Every quantity in a table of stock movements or allocated parts ends with the
  part's stock unit, also for a part whose unit is not `pcs`.
- P29. `POST /parts/{id}/stock` with `change` = `count`, a valid quantity and a value in
  `project`, `offer_id`, `unit_cost` and `currency` answers 422 with an error at each
  of these four fields, and the stock log is unchanged.
- P30. When `POST /parts` or `POST /projects` is repeated with the same
  `idempotency_key` and another name, the answer is 409 and its error summary links
  to `/parts` or `/projects`.
- P31. GET of a confirmation page changes nothing in the store. The page has one POST
  form, whose `action` is the page's own address, and a link "Cancel" to the page of
  section 5.4. No other page has a form with this `action`.
- P32. The edit form of a BOM line whose notes have two lines, opened and posted without
  a change and with CR LF as the line break, leaves the notes with LF as they were, and
  `pinned_offer_id` too: absent, set, and set to a retired offer. The form on
  `/projects/{slug}/bom/new` has no control named `offer_id`, also after an error.
- P33. With 501 active projects the select "Project" on the part page has 500 projects
  and its hint says "Only the first 500 of 501 projects are listed." Two projects with
  the same name, and two offers of one supplier, have different option texts.
- P34. The edit form of a part whose notes have two lines, posted with CR LF as the line
  break after emptying "Location", removing one parameter line and removing one key of
  the extra data, clears these three and changes nothing else. This holds for notes
  stored with LF and with CR LF. After a revision conflict that did not touch the notes,
  they have no "Now stored".
- P35. A record that disappears after the form was loaded: `POST /parts/{id}/stock` with
  an offer that was deleted, the same with a project whose slug changed, and the edit
  form of a BOM line with an offer that was deleted each answer 422. The page is the form
  with the other entered values and the error of section 3.8 at that select, and nothing
  is saved. `POST /parts/{id}/stock` for a part that does not exist answers 404 with the
  error page.

The response of every page has the Content-Security-Policy of ARCHITECTURE
section 7.

### 8.2 Classes

`actions`, `alert`, `alert-danger`, `alert-info`, `alert-success`, `alert-title`,
`alert-warning`, `attachment-list`, `attachment-meta`, `attachment-preview`,
`badge`, `badge-danger`, `badge-warning`, `breadcrumbs`,
`button`, `button-danger`, `button-primary`, `button-small`, `cell-actions`,
`cell-location`, `cell-number`, `cell-optional`, `choice`, `choices`, `code-block`,
`description-list`, `disclosure`, `empty-state`, `field`,
`field-error`, `field-group`, `field-hint`, `filter-form`, `form`, `input`,
`input-lines`, `input-number`, `list-loading`, `page`, `page-header`,
`page-title`, `pagination`, `panel`, `panel-header`, `recorded-text`,
`sentence`, `site-footer`, `site-header`, `site-logo`, `site-name`, `site-nav`, `skip-link`,
`split`, `stack`, `stat`, `stats`, `table`, `table-scroll`, `visually-hidden`.

`components.css` selects these classes, elements, attributes, pseudo-classes and
pseudo-elements, and the class `htmx-request` that htmx sets. It never selects an id.

### 8.3 Checked by a reviewer

A reviewer opens each changed page in the light and the dark theme, at 1280 and at
320 CSS pixels, once with scripts turned off, and answers with yes or no:

1. Is every component used for its stated purpose, and not for what it is "not
   for"?
2. Does the page match its pattern in section 4: components, order, columns,
   operations, empty state, narrow screen?
3. Can every action of the page be completed with the keyboard alone, and is the
   focus ring always visible?
4. After a failed and after a successful write, is focus on the alert, and are the
   entered values kept after the failure?
5. Is each foreground and background pair listed in section 2.4?
6. Do labels, buttons, errors and empty states follow section 6.1, and values
   section 6.2?
7. Does the page scroll sideways only inside a table or code block, also with a
   name of 200 characters, with and without spaces, in tables and in selects?
8. Does the browser console show no Content-Security-Policy violation?
9. Does every action still work with scripts turned off?
10. Is there anything on the page that this document does not define?

A "no" to questions 1 to 9 or a "yes" to question 10 is a blocking finding.

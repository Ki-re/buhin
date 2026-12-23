# Buhin — product specification

Status: v1 draft, owned by the project lead. Changes to this file go through a PR.

## 1. Problem

Coding agents that help with electronics projects (schematics, BOMs, 3D enclosures)
have no memory of the components their user owns. Every new session, and every
tool, asks again for the same listings, dimensions and prices. Buhin is the shared
memory: one local inventory that any agent can search, extend and draw stock from.

## 2. Goals

- G1. An agent can find out in one call whether the user already owns a component,
  with its specs, dimensions, price, supplier, stock and 3D model.
- G2. An agent that is handed a product listing can store the component once, and
  no agent has to ask for it again.
- G3. Stock is trustworthy: every addition and subtraction is logged with a reason
  and, where relevant, the project it went to.
- G4. Several agents can work on the same inventory at the same time without
  corrupting it, double-spending stock, or duplicating work on retry.
- G5. Components can be shared between machines as a single `.buhin` file.
- G6. A project's BOM can be exported with costs and suppliers.
- G7. A human can manage all of it from an optional self-hosted web view.
- G8. Later: a server that stores published components so agents can search and
  import other people's parts (a "marketplace").

## 3. Non-goals (v1)

- Not a purchasing system: no orders, invoices, or supplier API integrations.
- No currency conversion. Costs are totalled per currency.
- No reservations: allocating to a project removes the stock from the shelf.
- No multi-location stock: a part has one storage location string.
- No real-time sync of a personal inventory between machines (use `.buhin` files).
- No CAD features: 3D models are stored and handed out, not edited or rendered.

## 4. Interfaces

All interfaces expose the **same operations** (section 6) with the same names,
inputs, outputs and errors.

| Interface | Use |
|---|---|
| CLI `buhin <op> --json '{…}'` | Any agent with a shell; scripts |
| MCP stdio server `buhin mcp` | Agents with MCP support; one tool per operation |
| HTTP `POST /api/v1/ops/<op>` (`buhin serve`) | Web view and local integrations |
| Web view (`buhin serve`) | Humans |
| `.buhin` files | Sharing between machines |

## 5. Requirements

Each requirement is verified by an automated test unless marked (manual).

### Parts
- R1. A part has: name, category, description, manufacturer, MPN, package, tags,
  storage location, stock unit, notes, free-form `extra` JSON, structured
  dimensions, typed parameters, offers, attachments, stock on hand.
- R2. Categories come from a fixed catalog shipped with Buhin. An unknown category
  is rejected with the list of valid ones.
- R3. Parameters are `key → value`. Keys come from a parameter dictionary with
  aliases (`ohms`, `R` → `resistance`). Values of known quantity keys are parsed
  from electronics notation (`4k7`, `100nF`, `500mA`, `3V3`, `1/4W`) into SI
  numbers plus a canonical display text. Unknown keys are accepted, stored as
  given, and reported in `warnings`.
- R4. Dimensions are structured (millimetres, grams): length, width, height,
  diameter, pin pitch, pin count, row spacing, mounting holes, weight, notes.
- R5. Parts can be searched by free text (substring-tolerant), category, tags,
  parameter ranges, stock state, supplier, SKU and listing URL.
- R6. Parts are never hard-deleted in v1; they are archived and can be restored.

### Deduplication
- R7. Hard keys (unique, enforced by the database): `(manufacturer, MPN)` when an
  MPN is present; `(supplier, SKU)` on offers when a SKU is present.
- R8. Soft keys: normalized listing URL of any offer, and normalized name.
  `part_create` fails with `possible_duplicate` and the candidate parts when a soft
  key matches, unless `allow_duplicate: true` is passed.
- R9. Errors for R7/R8 return the existing part id(s) so the agent can use them.

### Offers (suppliers and prices)
- R10. A part has zero or more offers. An offer has: supplier, SKU, listing URL,
  currency, pack quantity, minimum order quantity, price breaks
  (`min_qty → unit price`), notes, last-checked date.
- R11. Suppliers are created implicitly by name the first time they are used.
- R12. Money is exact: stored as integer micro-units (10⁻⁶) of the currency and
  exchanged as decimal strings. No floating point in money arithmetic.

### Stock
- R13. Stock changes only through movements appended to a ledger. Reasons:
  `purchase`, `return`, `import` (increase); `use`, `broken`, `lost` (decrease);
  `adjust` (either). `use` and `return` require a project.
- R14. On-hand quantity never goes below zero. A decrease larger than the stock
  fails with `insufficient_stock` and changes nothing.
- R15. A movement records: part, signed quantity, reason, project, optional offer
  and unit cost, balance after, note, actor, timestamp. The ledger is append-only.
- R16. `return` cannot exceed what the project has net used of that part.
- R17. Every stock operation requires an `idempotency_key`.

### Projects and BOM
- R18. A project has a unique slug, name, description, optional costing currency,
  status (`active` | `archived`).
- R19. A BOM line links a project to a part with a quantity, reference
  designators, an optional pinned offer and notes. One line per part per project.
- R20. The BOM view reports per line: required, allocated, on hand, shortage,
  selected offer, unit price, line cost, buy quantity and buy cost, plus all
  alternative offers; and totals per currency. The costing rule is section 7.
- R21. BOM export formats: JSON, CSV, Markdown. Export can return the content or
  write it to a path.
- R22. `bom_allocate` moves stock to the project for all lines atomically:
  all-or-nothing by default, or `partial` with a shortage report.

### Attachments
- R23. A part has zero or more attachments of kind `model3d`, `source`,
  `datasheet`, `image`, `footprint`, `symbol`, `other`. Any file type is allowed.
- R24. Operations exchange attachments as **local file paths** (add from a path,
  export to a path). File content never travels inline through CLI or MCP.
- R25. Attachment content is stored once per distinct content (SHA-256).

### Sharing
- R26. `package_export` writes a `.buhin` file with selected parts (by ids, by
  project BOM, or all), their parameters, offers and attachments; optionally the
  stock on hand.
- R27. `package_import` is idempotent: importing the same file twice changes
  nothing the second time. Conflicts follow `on_conflict: skip | replace`.
- R28. Import never trusts the file: sizes and hashes are verified, limits are
  enforced, archive entry names are never used as filesystem paths.
- The format is specified in [FORMAT.md](FORMAT.md).

### Concurrency and idempotency
- R29. Any number of processes and threads may use the same store concurrently.
  All invariants (R7, R14, ledger sum = on hand, referential integrity) hold under
  concurrent load, including first-time creation of the store.
- R30. Every mutating operation accepts an `idempotency_key`. Same operation +
  same key + same input returns the original result without repeating the effect.
  Same key with a different input fails with `idempotency_conflict`.
- R31. Updates of parts and projects accept `expected_revision`; a stale revision
  fails with `revision_conflict` and changes nothing.
- R32. `store_check` verifies every invariant and reports violations.

### Agent experience
- R33. The MCP server's instructions and tool descriptions tell agents to search
  Buhin before asking the user about a component, and to save components they are
  given.
- R34. Every error has a stable `code`, a message, and where useful a `hint` that
  says what to do next.
- R35. `catalog_describe` returns the categories and the parameter dictionary so
  agents converge on the same keys.
- R36. (manual, release gate) A fresh agent with only the MCP server adds a part
  from a listing; a second fresh agent builds a project BOM that uses it without
  asking the user for the component.

### Web view (v0.2)
- R37. `buhin serve` serves the web view and HTTP API from the same binary, bound
  to loopback by default. Binding elsewhere requires an auth token.
- R38. Pages: dashboard, parts (search, detail, create/edit), stock movements,
  projects with BOM and export, suppliers, import/export.
- R39. The UI follows `docs/DESIGN.md` (tokens, components, accessibility);
  conformance is checked in CI.

### Server and marketplace (v0.3)
- R40. `buhin-server` stores published `.buhin` packages with accounts and tokens;
  anyone with read access can search parts and download packages; the client has
  `registry_search`, `registry_pull`, `registry_push`. Detailed in a later spec
  revision, after v0.2 ships.

## 6. Operations

Names are final; inputs and outputs are specified by the JSON Schemas the binary
prints (`buhin schema <op>`). W = mutating, W! = mutating and idempotency key
required.

| Operation | | Purpose |
|---|---|---|
| `catalog_describe` | R | Categories and parameter dictionary |
| `part_search` | R | Find parts (text, filters, parameter ranges) |
| `part_get` | R | Full part: specs, offers, attachments, stock, allocations |
| `part_create` | W | Create a part, optionally with offers and initial stock |
| `part_update` | W | Patch a part (merge semantics, optional `expected_revision`) |
| `part_archive` | W | Archive or restore a part |
| `supplier_list` | R | Known suppliers |
| `offer_set` | W | Create or update an offer with its price breaks |
| `offer_remove` | W | Remove an offer |
| `stock_add` | W! | Increase stock (`purchase`, `return`, `adjust`) |
| `stock_remove` | W! | Decrease stock (`use`, `broken`, `lost`, `adjust`) |
| `stock_set` | W! | Set the counted quantity; records the difference as `adjust` |
| `stock_log` | R | Ledger, filterable by part and project |
| `project_create` | W | Create a project |
| `project_list` | R | List projects |
| `project_get` | R | Project with BOM summary and allocations |
| `project_update` | W | Patch a project |
| `bom_set_line` | W | Add or change the line for a part |
| `bom_remove_line` | W | Remove the line for a part |
| `bom_get` | R | Costed BOM with availability |
| `bom_export` | R | BOM as CSV, Markdown or JSON |
| `bom_allocate` | W! | Move stock to the project for the whole BOM |
| `attachment_add` | W | Attach a local file to a part |
| `attachment_export` | R | Copy an attachment to a local path |
| `attachment_remove` | W | Remove an attachment |
| `package_export` | R | Write a `.buhin` file |
| `package_inspect` | R | Read a `.buhin` file without importing |
| `package_import` | W | Import a `.buhin` file |
| `store_info` | R | Paths, schema version, counts |
| `store_check` | R | Verify all invariants |

## 7. BOM costing rule

For project P, `builds` B (default 1) and costing currency C:

1. C = the request's `currency`, else the project's currency, else the currency
   found on the most offers across the BOM's parts (ties: alphabetical). If the
   BOM's parts have no offers, there is no C.
2. Per line: `required = quantity × B`; `allocated` = net `use` minus `return`
   movements of that part for P; `shortage = max(0, required − allocated − on_hand)`.
3. Pricing an offer for a quantity `n > 0`:
   `order_qty = max(moq, ceil(n / pack_qty) × pack_qty)`. The price break is the one
   with the greatest `min_qty ≤ order_qty`. If none qualifies, the smallest break
   applies and `order_qty` is raised to its `min_qty`, rounded up to a pack
   multiple. `cost(n) = order_qty × unit_price`.
4. Selected offer: the pinned offer if the line has one. Otherwise, among offers in
   C, the lowest `cost(required)`; ties by lowest unit price, then oldest offer.
   If the part has no offer in C, the same rule within the alphabetically first
   currency it does have. No offers: the line is `unpriced`.
5. Line outputs: `unit_price` (at `required`), `line_cost = required × unit_price`,
   `buy_qty` and `buy_cost = cost(shortage)` (zero when there is no shortage).
6. Totals: `material_cost` and `buy_cost` as maps `currency → amount`, plus
   `unpriced_lines` and `short_lines`. Amounts in different currencies are never
   added or compared.

## 8. Releases

| Version | Scope | Gate |
|---|---|---|
| v0.1 | Local core, CLI, MCP, `.buhin` sharing, BOM export | R1–R36, concurrency suite green on Windows and Linux |
| v0.2 | Web view and HTTP API | R37–R39 |
| v0.3 | Server and marketplace | R40 |

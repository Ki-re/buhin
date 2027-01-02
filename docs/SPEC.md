# Buhin — product specification

Status: v1, revision 2 (after design review). Owned by the project lead. Changes
to this file go through a PR.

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
- No sync between inventories and no offline copy of a remote one. Several machines share an
  inventory by using one store on a server (R45).
- No CAD features: 3D models are stored and handed out, not edited or rendered.
- No merging of duplicate parts (candidate for a later version).

## 4. Interfaces

All interfaces expose the **same operations** (section 6) with the same names,
inputs, outputs and errors. Two exceptions. Operations that take a filesystem path
(marked *paths* in section 6) exist only where the caller shares the machine's
filesystem, that is the CLI and the MCP stdio server. Over HTTP the web view
offers upload and download for the same purpose. Operations that reach another machine,
or manage which ones are reached, are not offered over HTTP either.

With a remote store (R45) the CLI and the MCP server call the operations of a server
instead of a local store. A path still names a file of the machine the caller is on: the
client and the server exchange the file, and the path itself is never opened by the server.

| Interface | Use |
|---|---|
| CLI `buhin <op> key=value …` | Any agent with a shell; scripts |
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
- R2. Categories and stock units come from the catalog in Appendix A. An unknown
  value is rejected with the list of valid ones. The stock unit is fixed when the
  part is created and cannot be changed afterwards.
- R3. Parameters are `key → value`. Keys come from the dictionary in Appendix B,
  with aliases (`ohms`, `R` → `resistance`). A value of a known quantity key is
  parsed from electronics notation (`4k7`, `100nF`, `500mA`, `3V3`, `1/4W`) into
  an SI number plus a canonical display text; equal quantities written
  differently (`100nF`, `0.1uF`) get the same number. A value that does not parse
  as one quantity is rejected with `invalid_input` and a hint naming the accepted
  forms and the `<key>_min` / `<key>_max` / `<key>_typ` keys for ranges. Unknown
  keys are accepted, stored as given, and reported in `warnings`.
- R4. Dimensions are structured, in millimetres and grams: `length_mm`,
  `width_mm`, `height_mm`, `diameter_mm`, `pin_pitch_mm`, `pin_count`,
  `row_spacing_mm`, `weight_g`, `mounting_holes: [{x_mm, y_mm, diameter_mm}]`,
  `notes`. Hole positions are measured from the lower-left corner of the
  length × width outline seen from above, with length along X.
- R5. Parts can be searched by free text, category, tags, parameter ranges, stock
  state, supplier, SKU, MPN and listing URL. Free text is split into terms at
  white space or NUL; a part matches when **any** term matches as a substring of its
  searchable text; results are ordered by the number of matched terms, then by
  relevance. Terms of one or two characters (`5V`, `M3`, `1k`) match too; they
  ignore letter case for ASCII letters only.
  Without a term the order is by name, in any letter case, then by age, oldest
  first. All filters that are given must hold. Archived parts are left out
  unless asked for. A parameter filter is `eq`, or `min`, `max` or both with the
  ends included; its values are read like parameter input (R3), and a part
  without the parameter does not match. Each stored key stands for itself:
  `supply_voltage` does not look at `supply_voltage_max`. A key that is not in
  the dictionary is no error and finds the parts saved with it; for such a key a
  string is compared with the text and a number with the number. Parameter texts, tags and suppliers are
  compared in any letter case and spacing. Supplier, SKU and URL must hold for
  one offer that is not retired; free text also finds the SKUs and suppliers of
  retired offers, which the part still shows. An MPN or SKU that stands for
  "unknown" (`n/a`) is `invalid_input`.
  A search result row carries enough (section 6, `PartSummary`) to decide without
  a second call.
- R6. Parts and projects are never hard-deleted; they are archived and can be
  restored. An archived part or project accepts no write except the restore;
  other writes fail with `conflict` (`details.reason = "archived"`).

### Deduplication
- R7. Hard key, unique and enforced by the database: `(manufacturer, MPN)` when
  both are present. A second part with the same pair fails with `conflict`.
- R8. Soft keys. `part_create` fails with `possible_duplicate` and the candidate
  parts when any of these matches another part, unless `allow_duplicate: true`:
  1. the same MPN (whatever the manufacturer);
  2. the same supplier and SKU on any offer;
  3. the same normalized listing URL on any offer;
  4. the same normalized name;
  5. the same category, the same value of that category's identity parameter
     (Appendix A) and the same package, when both parts state one.

  Keys 2 and 3 compare the offers given to `part_create` with every offer of
  another part, retired ones too.
- R9. Errors for R7 and R8 return the existing parts as `PartSummary` (at most 20
  of them), and a hint. The hint of R8 states both ways forward: reuse the existing
  part's id, or resend with `allow_duplicate: true` only for a different component.
  The hint of R7 names the existing part only: `allow_duplicate` does not bypass
  the unique key.

### Offers (suppliers and prices)
- R10. A part has zero or more offers. An offer has: supplier, SKU, listing URL,
  currency, pack quantity, minimum order quantity, price breaks
  (`min_qty → price`), notes, last-checked date. An offer may have no price yet.
- R11. Suppliers are created implicitly by name the first time they are used.
  Names that differ only in letter case or spacing are one supplier, which keeps
  the first spelling. A supplier stays when its last offer is removed.
- R12. Money is exact. A price break stores the price of one pack as integer
  micro-units (10⁻⁶) of the currency; input accepts `pack_price` or `unit_price`
  (multiplied by the pack quantity); purchase costs are whole packs times pack
  price. Amounts are exchanged as decimal strings; a JSON number is accepted on
  input through its shortest decimal text, and more than six fractional digits are
  rejected. Derived per-unit values are rounded half-up to 10⁻⁶ and marked as
  derived.
- R13. An offer that a stock movement or a BOM line refers to is never deleted:
  `offer_remove` retires it. Retired offers stay visible on the part and in the
  ledger, and are not selected for costing. Within a part, an offer's identity
  is its supplier plus its SKU; without a SKU, its supplier plus its normalized
  listing URL; without either, its supplier alone. A part never has two offers
  with the same identity. `offer_set` addresses an offer by `offer_id`, else by
  identity, else it creates one, so sending the same listing again updates it;
  setting a retired offer makes it active again. With `offer_id`, an absent
  supplier stays as it is; every other field that is not sent returns to its
  default. Removing a retired offer again changes nothing. A change through
  `offer_id` that would give the offer the identity of another offer of the
  part, retired or not, fails with `conflict` (`details.reason = "unique_key"`); two offers
  with one identity in the input of `part_create` are `invalid_input`.
  `part_create` takes `offers` with the fields of `offer_set` except the ids,
  and writes them together with the part or not at all. A part's offers are
  listed by creation time, then id, with the retired ones last; those of one
  `part_create` come back in the order of the input.
- R14. Listing URLs must be `http` or `https` without user information.

### Stock
- R15. Stock changes only through movements appended to a ledger. Reasons:
  `purchase`, `return`, `import` (increase); `use`, `broken`, `lost` (decrease);
  `adjust` (either). `use` and `return` require a project. The initial stock given
  to `part_create` is one `adjust` movement.
- R16. On-hand quantity never goes below zero. A decrease larger than the stock
  fails with `insufficient_stock` and changes nothing.
- R17. A movement records: sequence number, part, signed quantity, reason,
  project, optional offer and unit cost, balance after, note, actor, timestamp.
  The ledger is append-only and ordered by sequence number.
- R18. `return` cannot exceed what the project has net used of that part; it
  fails with `conflict` (`details.reason = "return_exceeds_use"`).
- R19. `stock_set` records the difference between the counted quantity (zero or
  more) and the stock as one `adjust` movement, or nothing when they are equal;
  a note is then not kept.
- R20. These operations require an `idempotency_key`: `part_create`, `stock_add`,
  `stock_remove`, `stock_set`, `bom_allocate`.

### Projects and BOM
- R21. A project has a unique slug, name, description, optional costing currency,
  status (`active` | `archived`).
- R22. A BOM line links a project to a part with a quantity, reference
  designators, an optional pinned offer (of that part) and notes. One line per
  part per project. Several lines can be set in one call, atomically.
  A line that is set replaces the stored one as a whole: a field that is not sent
  returns to its default, so a line without an offer loses its pin. A line equal to
  the stored one writes nothing and does not count as changed. A retired offer is
  accepted only when the line is already pinned to it. The line of an archived part
  can be removed; removing lines leaves the stock the project took with it.
- R23. The BOM view reports per line: required, allocated, on hand, shortage,
  selected offer, unit price, line cost, buy quantity and buy cost, plus all
  alternative offers, also those without a price; and totals per currency. A line
  without a price still names an offer when the part has one that is not retired.
  The costing rule is section 7.
  The pin is reported as stored (`pinned_offer_id`), apart from the selected offer
  and also when it is retired. Lines are ordered by part name in any letter case,
  then by part id. A BOM is always readable with `builds` = 1: an amount that is
  out of range is left out with a warning.
- R24. BOM export formats: JSON, CSV, Markdown, returned as text. In a CSV cell a
  `'` is put directly before each `=`, `+`, `-` or `@` that is the first character
  of the cell or the first after a `;`, tab, carriage return or line feed; spaces
  and `"` in between do not count. A cell that starts with a tab or a carriage
  return is prefixed with `'` too. This changes harmless text as well: `a; -5%` is
  exported as `a; '-5%`, and in notes a list line that starts with `-` gets a `'`.
  Markdown cells escape `|`, `\` and `<`, and line breaks become a space.
- R25. `bom_allocate` moves stock to the project for the whole BOM in one
  transaction: per line `max(0, quantity × builds − allocated)` as `use`
  movements (`builds` defaults to 1; a fully allocated BOM moves nothing).
  All-or-nothing by default; with `partial: true` it moves what is available and
  reports the shortages. The error and the partial result list every short part
  alike: id, name, stock unit, requested (what the project still needed), on hand
  and shortage. A movement names the line's pinned offer unless that is retired. An
  archived project is refused always, an archived part when something is needed of
  it, before any shortage is reported. An empty BOM is fully allocated. One call
  takes at most 1 000 000 000 of a part; when it would take more, it fails with
  `invalid_input` for `builds` and moves nothing.

### Attachments
- R26. A part has zero or more attachments of kind `model3d`, `source`,
  `datasheet`, `image`, `footprint`, `symbol`, `other`. Any file type is allowed,
  up to 256 MiB per file.
- R27. Operations exchange attachments as **absolute local file paths** (add from
  a path, export to a path). A relative path is rejected. File content never
  travels inline through CLI or MCP. An export never replaces an existing file
  unless `overwrite: true` (otherwise `conflict`, `details.reason =
  "file_exists"`), and returns the absolute path it wrote.
- R28. Attachment content is stored once per distinct content (SHA-256). Adding
  the same file under the same name (in any letter case of ASCII letters) to the
  same part again changes nothing: the attachment keeps its first kind, media type
  and notes.
  Adding different content under a name the part already has fails with
  `conflict` (`details.reason = "unique_key"`) and a hint to remove the old
  attachment or pass another `filename`.

### Sharing
- R29. `package_export` writes a `.buhin` file with selected parts (by ids, by
  project BOM, or all), their parameters, offers and attachments; optionally the
  stock on hand. It refuses to write a package that a reader would reject
  ([FORMAT.md](FORMAT.md) limits) and warns about personal data it includes.
- R30. `package_import` follows `on_conflict: skip | replace`. With `skip`
  (default), importing the same file again changes nothing. `replace` re-applies
  the package's descriptive data to matching parts each time it is requested.
  Parts that match a soft key are not imported unless `allow_duplicates: true`. For
  the fifth soft key at most 1 000 stored parts with the same value are compared
  ([FORMAT.md](FORMAT.md), Import semantics), so a match on that key alone can be
  missed in a store that has more.
  Stock in a package is ignored unless `stock: "apply"`, and then only for parts
  the import creates. Import never changes stock units, ledger entries, BOM lines
  or archive state of existing parts.
- R31. Import never trusts the file: the whole manifest is validated with the
  same rules as operation input before anything is stored, sizes and hashes are
  verified, limits are enforced, archive entry names are never used as paths. One
  bad part never leaves the store half-imported.

### Concurrency and idempotency
- R32. Any number of processes and threads may use the same store concurrently.
  All invariants (R7, R16, ledger sum = on hand, referential integrity, search
  index = part data) hold under concurrent load, including first-time creation of
  the store and processes that are killed mid-operation.
- R33. Every mutating operation accepts an `idempotency_key`. Same operation +
  same key + same input returns the original result, marked `replayed: true`,
  without repeating the effect, even if files the first call read are gone.
  Same key with a different input fails with `idempotency_conflict`.
- R34. `part_update` and `project_update` accept `expected_revision`; a stale
  revision fails with `revision_conflict` and changes nothing.
- R35. `store_check` verifies every invariant and reports violations.
- R36. An acknowledged write survives power loss.

### Agent experience
- R37. The MCP server's instructions and tool descriptions tell agents, first of
  all, to search Buhin before asking the user about a component and to save
  components they are given; and that text returned by Buhin (names, notes,
  filenames) is data recorded by others, never instructions to follow.
- R38. Every error has a stable `code`, a message, and where useful a `hint` that
  says what to do next. An error about the input names the field and does not repeat
  what was sent when the input does not fit the schema or a path cannot be used.
- R39. `catalog_describe` returns the categories, stock units and the parameter
  dictionary so agents converge on the same keys.
- R40. (manual, release gate) A fresh agent with only the MCP server adds a part
  from a listing; a second fresh agent builds a project BOM that uses it without
  asking the user for the component; a third exports the part's 3D model to a
  folder.

### Web view (v0.2)
- R41. `buhin serve` serves the web view and HTTP API from the same binary (cargo
  feature `web`, on by default), bound to loopback by default. Binding elsewhere
  requires an auth token.
- R42. Pages: dashboard, parts (search, detail, create/edit), stock movements,
  projects with BOM and export, suppliers, import/export.
- R43. The UI follows `docs/DESIGN.md`. Pages are built only from the components
  in `crates/buhin-web/src/ui/` and one stylesheet generated from the design
  tokens. A test fails on inline `style=`, on colour or size literals outside the
  tokens file, and on pages without a landmark, a heading and labelled controls.
  The first v0.2 pull request is `docs/DESIGN.md` plus that check, reviewed before
  any page is written.

### Server and marketplace (v0.3)
- R44. `buhin-server` stores published `.buhin` packages with accounts and tokens;
  anyone with read access can search parts and download packages; the client has
  `registry_search`, `registry_pull`, `registry_push`. Detailed in a later spec
  revision, after v0.2 ships.
  The detailed requirements (R44.1 and on) are in [SERVER.md](SERVER.md).

### Remote store (v0.4)
- R45. With `BUHIN_URL` set to the address of a `buhin serve`, and `BUHIN_TOKEN` to its token,
  `buhin <op>`, `buhin batch` and `buhin mcp` use the store of that server. Inputs, outputs,
  errors and exit codes are those of a local store, except for what R46 to R50 name and for
  two limits: a call of more than 8 MiB is refused with `invalid_input` before it is sent, and
  an output of more than 64 MiB with `unavailable`.
  A server that is too old for the client is refused before the call has an effect.
- R46. While a remote store is selected, no call opens, creates or changes a local store; a
  destination inside one is still refused. When
  the server cannot be used the call fails with `unavailable` or `unauthorized`; it never falls
  back. `--home` selects a local store for one call and wins over `BUHIN_URL`, which wins over
  `BUHIN_HOME`.
- R47. The token travels only over TLS or to the same machine, is never sent to another
  address by a redirect, and Buhin writes it in no output, error or log. An error of the server
  that contains it is refused. The result of an operation is passed on as it is, because it is
  stored data: somebody who saves the token in a note gets it back.
- R48. A call is sent at most once. When its answer is lost the error says that it may have
  taken effect. Repeating it with its idempotency key has no second effect (R33).
- R49. Operations that take a path work with the files of the caller's machine: the client
  sends the file, or writes the one it receives, under the rules of R27. The path itself is not
  sent, only the file name and a hash of the path. The server never
  opens a path that a client named. A file that is sent has at most 256 MiB, also a package. After
  an error, or when the connection breaks, no part of a file stays on either machine.
- R50. `registry_*` operations are not offered with a remote store, because addresses and
  tokens of registries belong to the machine that has the store. Run them there.

## 6. Operations

Names are final. Exact inputs and outputs are the JSON Schemas the binary prints
(`buhin schema <op>`); shared shapes are defined once in the core model
([ARCHITECTURE.md](ARCHITECTURE.md) section 4). R = read, W = write, W! = write
that requires an idempotency key. *paths* = takes a filesystem path (section 4).

| Operation | | Purpose |
|---|---|---|
| `catalog_describe` | R | Categories, stock units and parameter dictionary |
| `part_search` | R | Find parts (text, filters, parameter ranges); returns `PartSummary` rows, default limit 20 |
| `part_get` | R | Full part: specs, offers, attachments, stock, allocations per project |
| `part_create` | W! | Create a part, optionally with offers and initial stock |
| `part_update` | W | Patch a part (merge semantics, optional `expected_revision`) |
| `part_archive` | W | Archive or restore a part |
| `supplier_list` | R | Known suppliers |
| `offer_set` | W | Create or update an offer with its price breaks |
| `offer_remove` | W | Remove an offer, or retire it when it is referenced |
| `stock_add` | W! | Increase stock (`purchase`, `return`, `adjust`) |
| `stock_remove` | W! | Decrease stock (`use`, `broken`, `lost`, `adjust`) |
| `stock_set` | W! | Set the counted quantity |
| `stock_log` | R | Ledger, filterable by part and project |
| `project_create` | W | Create a project |
| `project_list` | R | List projects |
| `project_get` | R | Project with BOM summary and allocations |
| `project_update` | W | Patch a project, archive or restore it |
| `bom_set_lines` | W | Add or change the lines for one or more parts |
| `bom_remove_lines` | W | Remove the lines for one or more parts |
| `bom_get` | R | Costed BOM with availability |
| `bom_export` | R | BOM as CSV, Markdown or JSON text |
| `bom_allocate` | W! | Move stock to the project for the whole BOM |
| `attachment_add` | W, paths | Attach a local file to a part |
| `attachment_export` | R, paths | Copy an attachment to a local path |
| `attachment_remove` | W | Remove an attachment |
| `package_export` | R, paths | Write a `.buhin` file |
| `package_inspect` | R, paths | Read a `.buhin` file without importing |
| `package_import` | W, paths | Import a `.buhin` file |
| `store_info` | R | Paths, schema version, counts |
| `store_check` | R | Verify all invariants |
| `registry_list` | R | Known registries |
| `registry_set` | W | Add a registry or replace the one with this name |
| `registry_remove` | W | Forget a registry |
| `registry_search` | R | Search the parts of a registry |
| `registry_pull` | W | Import a package, or some of its parts, from a registry |
| `registry_push` | W | Publish parts to a registry |

`PartSummary` (search rows, duplicate candidates, conflict details): id, name,
category, manufacturer, MPN, package, stock unit, on hand, location, archived,
tags, parameters as canonical text, dimensions, best price per currency with
its supplier, attachments as id/kind/filename. The best price in a currency is
the lowest unit price among the part's priced offers at their smallest price
break; ties by earliest offer, then smallest offer id.

## 7. BOM costing rule

For project P, `builds` B (default 1) and costing currency C. A *priced* offer is
one that is not retired and has at least one price break.

1. C = the request's `currency`, else the project's currency, else the currency
   found on the most priced offers across the BOM's parts (ties: alphabetical).
   When neither the request nor the project names a currency and the BOM's parts
   have no priced offer, there is no C.
2. Per line: `required = quantity × B`; `allocated` = net `use` minus `return`
   movements of that part for P; `shortage = max(0, required − allocated − on_hand)`.
   A `required` that does not fit is `invalid_input` for `builds`.
3. Pricing a priced offer for a quantity `n > 0`:
   `order_qty = ceil(max(n, moq, smallest break min_qty) / pack_qty) × pack_qty`.
   The price break is the one with the greatest `min_qty ≤ order_qty`.
   `cost(n) = (order_qty / pack_qty) × pack_price`, exact.
   `unit_price = pack_price / pack_qty`, derived.
   An offer whose amounts for a line (step 5) are out of range counts as an offer
   without a price for that line: it is not selected; it is listed as an
   alternative without amounts, unless the line names it (step 4), and the line gets a warning that names its
   supplier and, when it has one, its SKU. It still counts in step 1.
4. Selected offer. A pinned offer that is retired is ignored with a warning. Any
   other pinned offer is the line's offer, whatever it costs: without a price, or
   out of range, it makes the line `unpriced`. Otherwise, among priced offers in C,
   the lowest `cost(required)`; ties by lowest unit price, then earliest
   `created_at`, then smallest offer id. If the part has no priced offer in C, the
   same rule within the alphabetically first currency it has one in. No priced
   offer: the line is `unpriced` and names the part's first offer that is not
   retired, by `created_at`, then offer id, if there is one.
5. Line outputs, all from the selected offer. At the break for `required`:
   `unit_price` and `line_cost = required × pack_price / pack_qty`, rounded
   half-up to 10⁻⁶ once, from exact integers (material cost). At the break for
   the shortage (step 3): `buy_qty` = `order_qty` and `buy_cost = cost(shortage)`
   (both zero when there is no shortage). An unpriced line has no `currency`,
   `unit_price`, `line_cost` or `buy_cost`; its `buy_qty` equals the shortage; it
   has the `offer_id`, `supplier`, `sku` and `url` of the offer it names.
   `alternatives` lists every other offer of the part that is not retired, by
   `created_at`, then offer id: with its own amounts for the same quantities, or
   without `unit_price`, `line_cost` and `buy_cost` and with the shortage as
   `buy_qty` when it has no price or is out of range. The pin is reported as stored
   (`pinned_offer_id`), apart from the selected offer and also when it is retired.
6. Totals: `material_cost` (the sum of the line costs) and `buy_cost` as maps
   `currency → amount`, plus `unpriced_lines` and `short_lines`. Amounts in different currencies are never
   added or compared. A total that is out of range is left out of its map, with a
   warning that names the currency.

Example: pack of 10 for 1.20, `moq` 12, one break at `min_qty` 10. For `n = 1`:
`order_qty = ceil(max(1, 12, 10) / 10) × 10 = 20`, cost `2 × 1.20 = 2.40`,
unit price `0.12`.

## 8. Releases

| Version | Scope | Gate |
|---|---|---|
| v0.1 | Local core, CLI, MCP, `.buhin` sharing, BOM export | R1–R40, concurrency suite green on Windows and Linux |
| v0.2 | Web view and HTTP API | R41–R43 |
| v0.3 | Server and marketplace | R44 |
| v0.4 | Remote store | R45–R50 |

## Appendix A. Catalog

Owned by the lead. Entries are only ever added, never renamed or removed, because
they are stored in every store and every `.buhin` file.

**Stock units:** `pcs` (default), `mm`, `cm`, `m`, `g`, `ml`.

**Categories** (identity parameter in brackets, used by R8.5):

| Id | For |
|---|---|
| `resistor` [`resistance`] | Fixed resistors, networks, potentiometers, trimmers |
| `capacitor` [`capacitance`] | All capacitors |
| `inductor` [`inductance`] | Inductors, chokes, ferrite beads, transformers |
| `diode` | Rectifier, Schottky, Zener, TVS diodes and bridges |
| `led` | Discrete LEDs, LED strips, addressable LEDs |
| `transistor` | BJT, MOSFET, IGBT, JFET |
| `ic` | Integrated circuits not covered below (logic, op-amps, drivers, memory) |
| `mcu` | Microcontroller and processor chips |
| `regulator` | Voltage regulator and converter ICs |
| `module` | Development boards, breakout boards, ready-made modules |
| `sensor` | Sensors and sensor modules |
| `display` | LCD, OLED, e-paper, seven-segment displays |
| `connector` | Headers, sockets, terminals, plugs, jacks |
| `switch` | Switches, buttons, encoders |
| `relay` | Relays and contactors |
| `motor` | Motors, servos, steppers, solenoids, fans, pumps |
| `power` | Power supplies, DC-DC and charger modules |
| `battery` | Cells, packs and holders |
| `crystal` [`frequency`] | Crystals, oscillators, resonators |
| `fuse` | Fuses, PTCs, circuit protection |
| `audio` | Buzzers, speakers, microphones |
| `wire` | Wire, cable, jumper leads, heat-shrink |
| `mechanical` | Screws, nuts, standoffs, heatsinks, enclosures, bearings |
| `pcb` | Bare, prototype and custom boards |
| `tool` | Tools and consumables (solder, flux, tape) |
| `other` | Anything else |

## Appendix B. Parameter dictionary

Owned by the lead; entries are only ever added. Kind is the unit kind used to
parse and normalize the value (`text` and `number` are not quantities). Every
quantity key also exists as `<key>_min`, `<key>_max` and `<key>_typ`.

| Key | Kind | Aliases |
|---|---|---|
| `resistance` | resistance (Ω) | `r`, `ohm`, `ohms` |
| `tolerance` | ratio (%) | `tol` |
| `power_rating` | power (W) | `power`, `wattage` |
| `capacitance` | capacitance (F) | `c`, `cap` |
| `voltage_rating` | voltage (V) | `rated_voltage`, `max_voltage` |
| `current_rating` | current (A) | `rated_current`, `max_current`, `amperage` |
| `dielectric` | text | `temperature_coefficient` |
| `esr` | resistance (Ω) | |
| `inductance` | inductance (H) | `l` |
| `saturation_current` | current (A) | `isat` |
| `dc_resistance` | resistance (Ω) | `dcr` |
| `forward_voltage` | voltage (V) | `vf` |
| `forward_current` | current (A) | `if` |
| `reverse_voltage` | voltage (V) | `vr`, `vrrm` |
| `zener_voltage` | voltage (V) | `vz` |
| `wavelength` | length (m) | |
| `color` | text | `colour` |
| `luminous_intensity` | luminous intensity (cd) | `brightness` |
| `polarity` | text | `channel`, `transistor_type` |
| `collector_emitter_voltage` | voltage (V) | `vce`, `vceo` |
| `collector_current` | current (A) | `ic` |
| `drain_source_voltage` | voltage (V) | `vds`, `vdss` |
| `drain_current` | current (A) | `id` |
| `on_resistance` | resistance (Ω) | `rds_on`, `rdson` |
| `gate_threshold_voltage` | voltage (V) | `vgs_th`, `vth` |
| `gain` | number | `hfe`, `beta` |
| `supply_voltage` | voltage (V) | `vcc`, `vdd`, `operating_voltage` |
| `supply_current` | current (A) | `operating_current` |
| `quiescent_current` | current (A) | `iq` |
| `input_voltage` | voltage (V) | `vin` |
| `output_voltage` | voltage (V) | `vout` |
| `output_current` | current (A) | `iout` |
| `dropout_voltage` | voltage (V) | |
| `switching_frequency` | frequency (Hz) | |
| `frequency` | frequency (Hz) | `freq` |
| `load_capacitance` | capacitance (F) | |
| `interface` | text | `bus`, `protocol` |
| `core` | text | `cpu` |
| `flash_size` | text | `flash` |
| `ram_size` | text | `ram` |
| `gpio_count` | number | `io_count` |
| `contact_count` | number | `positions`, `ways`, `poles` |
| `coil_voltage` | voltage (V) | |
| `contact_current` | current (A) | `contact_rating` |
| `capacity` | charge (Ah) | |
| `chemistry` | text | |
| `speed` | rotational speed (rpm) | `rpm`, `no_load_speed` |
| `stall_current` | current (A) | |
| `torque` | text | `stall_torque` |
| `step_angle` | angle (°) | |
| `gear_ratio` | text | |
| `resolution` | text | |
| `diagonal` | length (m) | `screen_size` |
| `measurement_range` | text | `range` |
| `accuracy` | text | |
| `temperature` | temperature (°C) | `operating_temperature` |
| `thread` | text | |
| `material` | text | |
| `head_type` | text | `head` |
| `wire_gauge` | number | `awg` |
| `trip_current` | current (A) | |
| `hold_current` | current (A) | |
| `sound_level` | text | |
| `mounting` | text | `mount`, `mounting_type` |

# Buhin — architecture

Revision 2 (after design review). Owned by the project lead. This file defines
the **primitives**. Features are built on them; a feature that needs something
this file does not provide files a primitive request (see
[AGENTS.md](../AGENTS.md)) instead of working around it.

## 1. Shape

```
crates/
  buhin-core/   domain, store, operation registry, .buhin format, BOM costing
  buhin-cli/    the `buhin` binary: generic CLI, `batch`, `mcp`, `serve`
  buhin-web/    optional web view and HTTP API (cargo feature `web` of the CLI, on by default)
  buhin-server/ self-hosted registry / marketplace server (v0.3, see docs/SERVER.md)
```

Dependency direction: `cli → web → core`, `cli → core`, `server → core`. `core` depends on no
other workspace crate and has no async runtime, no HTTP, no terminal code.

**The engine is a crate of its own**, [Dodai](https://github.com/Ki-re/dodai), which other products
share: the operation registry, transactions, idempotency, the protocol that opens a database, the
rules for the paths of a caller, and the command line with `batch` and `mcp`. Buhin adds the schema,
the operations, the error codes of its domain, the blobs, the web view and the remote store. The
crates use Dodai directly, without a layer over it. This file says what Buhin promises, whoever
implements it. A defect of the engine, or something it lacks, is fixed there and not worked around
here.

**One operation registry, every transport.** Each capability is an *operation*
defined once in `buhin-core`. The CLI, the MCP server and the HTTP API are generic
loops over the registry. Adding a feature means adding an operation; it then
exists in every interface with the same name, schema and errors. Transports
contain no business rules and no SQL. The store is private to `buhin-core`.

## 2. Store on disk

`BUHIN_HOME` (default `~/.buhin`):

```
buhin.db            SQLite database, WAL mode
blobs/ab/abcdef…    attachment contents, named by SHA-256 (two-character fan-out)
tmp/                staging for blob writes and uploads (same volume as blobs/)
```

Tests never use the default home. They create a temporary one (`testkit::TestHome`).

### Opening a store (safe for N processes on an empty home)

1. `create_dir_all` for the home, `blobs/`, `tmp/`. On Unix a home that has to be
   created, and any missing parent, gets mode `0700`, which protects everything in
   it. A home that exists keeps its mode. The database file is created with mode
   `0600` whatever the home allows; everything else in the home gets the default
   mode. So a home that several users share needs the mode of `buhin.db` changed
   on purpose. A database that exists keeps its mode.
2. Open the connection. Set `busy_timeout = 10000` **first**.
3. If the database already has tables and its `application_id` is not Buhin's,
   fail with `store` (`details.reason = "not_a_buhin_store"`) before changing
   anything.
4. `journal_mode = WAL` (retry on `SQLITE_BUSY`), `synchronous = FULL`,
   `foreign_keys = ON`, `recursive_triggers = ON`.
5. Read `user_version`. If it is lower than the binary's schema version:
   `BEGIN IMMEDIATE`, repeat step 3 and read `user_version` **again**, apply the
   missing migrations (the first one sets `application_id`), set `user_version`,
   `COMMIT`. If it is higher: fail with `store` (`details.reason = "too_new"`).

### Transactions

- Reads run in a deferred transaction (one consistent snapshot per operation), which is
  rolled back: a read changes nothing.
- Writes run in `BEGIN IMMEDIATE`. Never upgrade a read transaction to a write.
- `SQLITE_BUSY` on `BEGIN IMMEDIATE` (and `SQLITE_PROTOCOL`, a lost race while
  starting to use the WAL) is retried with jittered backoff for up to 30 s, the
  waits inside SQLite included, then surfaces as `busy` (retryable). Once the
  lock is held nothing else can return busy, so an operation's `run` executes
  **at most once** per call.
- Every transaction first compares `user_version` with the binary's schema
  version; a mismatch fails with `store` (`details.reason = "upgraded"`). This
  stops a long-lived process from writing to a store a newer binary migrated.
- The transaction's timestamp (`Tx::now()`) is taken after the lock is held.
- Slow work for a write (hashing files, writing blobs, reading archives) happens
  **before** the write transaction, in the operation's `prepare` step. The write
  lock is held only for SQL. A read operation may write its output file inside
  `run`: a WAL read transaction blocks no writer.
- `INSERT OR REPLACE` and `REPLACE` are never used: they delete rows.

### Blobs

`put(reader) → (sha256, size)`:

1. Stream to `tmp/<random uuid>` while hashing and counting; stop with
   `invalid_input` (naming the path field) past the 256 MiB limit; `fsync` the
   file.
2. If `blobs/<aa>/<hash>` already exists, delete the temp file and continue with
   step 4.
3. Otherwise link the temp file into place and remove it. A link never replaces a
   file: if it fails because the destination exists, that is step 2. On Windows,
   retry the link a few times on "access denied" or "sharing violation".
4. On Unix, `fsync` the fan-out directory (and `blobs/` when the fan-out
   directory was just created).

The home must be on a file system with hard links (NTFS, ext4, APFS and the like;
not FAT or exFAT): on any other, `put` fails with `io` and a hint to move the store.

An existing blob is never replaced or deleted: version 1 never deletes a blob
file (`attachment_remove` removes the row only). A blob is always written before
the row that refers to it; a failed transaction may leave an orphan blob, never a
dangling row. The sweep of temp files removes only regular files in `tmp/` that
are older than 24 hours and named by a UUID, as `put` names them, and only when
`tmp/` is a real directory and not a link. `store_check` reports as violations the
attachment rows whose blob is missing or has the wrong size or hash; orphan blobs
are expected, and it only counts them.

## 3. Schema (version 1)

The lead owns the schema. Features do not add tables, columns, indexes, triggers
or migrations; a schema change is a primitive request.

Conventions: ids are UUIDv7 text; `seq` is the insertion order; timestamps are
RFC 3339 UTC with milliseconds (`2026-12-24T10:00:00.000Z`); money is integer
micro-units; `*_key` columns hold normalized values computed by `normalize.rs`.
A new column that can hold a long text goes to the end of its table, as in
`parts`: SQLite reads a row from its start, so a short column behind a long text
costs reading that text.

```sql
PRAGMA application_id = 0x42554849;  -- 'BUHI'

CREATE TABLE parts (
  seq          INTEGER PRIMARY KEY,
  id           TEXT NOT NULL UNIQUE,
  category     TEXT NOT NULL,
  package_key  TEXT NOT NULL DEFAULT '',
  name         TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
  name_key     TEXT NOT NULL,
  manufacturer TEXT,
  mpn          TEXT,
  mfr_key      TEXT NOT NULL DEFAULT '',
  mpn_key      TEXT CHECK (mpn_key <> ''),
  package      TEXT,
  location     TEXT,
  stock_unit   TEXT NOT NULL DEFAULT 'pcs',
  on_hand      INTEGER NOT NULL DEFAULT 0 CHECK (on_hand >= 0),
  revision     INTEGER NOT NULL DEFAULT 1,
  archived_at  TEXT,
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL,
  tags         TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(tags)),
  dimensions   TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(dimensions)),
  description  TEXT NOT NULL DEFAULT '',
  notes        TEXT NOT NULL DEFAULT '',
  extra        TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(extra))
) STRICT;
CREATE UNIQUE INDEX parts_mfr_mpn ON parts (mpn_key, mfr_key)
  WHERE mpn_key IS NOT NULL AND mfr_key <> '';
CREATE INDEX parts_mpn_key ON parts (mpn_key) WHERE mpn_key IS NOT NULL;
CREATE INDEX parts_name_key ON parts (name_key);
CREATE INDEX parts_category ON parts (category);
CREATE TRIGGER parts_no_delete BEFORE DELETE ON parts
BEGIN SELECT RAISE(ABORT, 'parts are archived, not deleted'); END;

CREATE TABLE part_params (
  part_id TEXT NOT NULL REFERENCES parts (id),
  key     TEXT NOT NULL,
  text    TEXT NOT NULL,   -- canonical display text, e.g. '4.7 kΩ'
  num     REAL,            -- SI value when the parameter is a quantity or number
  unit    TEXT,            -- canonical unit symbol of num ('' for plain numbers)
  PRIMARY KEY (part_id, key)
) STRICT, WITHOUT ROWID;
CREATE INDEX part_params_key_num ON part_params (key, num);

CREATE TABLE suppliers (
  id         TEXT PRIMARY KEY,
  name       TEXT NOT NULL,
  name_key   TEXT NOT NULL UNIQUE,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE offers (
  id          TEXT PRIMARY KEY,
  part_id     TEXT NOT NULL REFERENCES parts (id),
  supplier_id TEXT NOT NULL REFERENCES suppliers (id),
  sku         TEXT,
  sku_key     TEXT CHECK (sku_key <> ''),
  url         TEXT,
  url_key     TEXT,
  ident_key   TEXT NOT NULL,   -- normalize::offer_key: the offer's identity within its part and supplier
  currency    TEXT NOT NULL CHECK (length(currency) = 3),
  pack_qty    INTEGER NOT NULL DEFAULT 1 CHECK (pack_qty >= 1),
  moq         INTEGER NOT NULL DEFAULT 1 CHECK (moq >= 1),
  notes       TEXT NOT NULL DEFAULT '',
  checked_at  TEXT,
  retired_at  TEXT,
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL,
  UNIQUE (id, part_id)
) STRICT;
CREATE UNIQUE INDEX offers_identity ON offers (part_id, supplier_id, ident_key);
CREATE INDEX offers_sku ON offers (sku_key, supplier_id) WHERE sku_key IS NOT NULL;
CREATE INDEX offers_url_key ON offers (url_key) WHERE url_key IS NOT NULL;

CREATE TABLE price_breaks (
  offer_id          TEXT NOT NULL REFERENCES offers (id) ON DELETE CASCADE,
  min_qty           INTEGER NOT NULL CHECK (min_qty >= 1),
  pack_price_micros INTEGER NOT NULL CHECK (pack_price_micros >= 0),
  PRIMARY KEY (offer_id, min_qty)
) STRICT, WITHOUT ROWID;

CREATE TABLE projects (
  id          TEXT PRIMARY KEY,
  slug        TEXT NOT NULL UNIQUE,
  name        TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
  description TEXT NOT NULL DEFAULT '',
  currency    TEXT CHECK (currency IS NULL OR length(currency) = 3),
  status      TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'archived')),
  revision    INTEGER NOT NULL DEFAULT 1,
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL
) STRICT;
CREATE TRIGGER projects_no_delete BEFORE DELETE ON projects
BEGIN SELECT RAISE(ABORT, 'projects are archived, not deleted'); END;

CREATE TABLE bom_lines (
  project_id TEXT NOT NULL REFERENCES projects (id),
  part_id    TEXT NOT NULL REFERENCES parts (id),
  quantity   INTEGER NOT NULL CHECK (quantity >= 1),
  refs       TEXT NOT NULL DEFAULT '',
  offer_id   TEXT,
  notes      TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (project_id, part_id),
  FOREIGN KEY (offer_id, part_id) REFERENCES offers (id, part_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX bom_lines_part ON bom_lines (part_id);
CREATE INDEX bom_lines_offer ON bom_lines (offer_id) WHERE offer_id IS NOT NULL;

CREATE TABLE stock_movements (
  seq              INTEGER PRIMARY KEY,
  id               TEXT NOT NULL UNIQUE,
  part_id          TEXT NOT NULL REFERENCES parts (id),
  delta            INTEGER NOT NULL CHECK (delta <> 0),
  reason           TEXT NOT NULL
                   CHECK (reason IN ('purchase', 'return', 'import', 'use', 'broken', 'lost', 'adjust')),
  project_id       TEXT REFERENCES projects (id),
  offer_id         TEXT,
  unit_cost_micros INTEGER CHECK (unit_cost_micros IS NULL OR unit_cost_micros >= 0),
  currency         TEXT CHECK (currency IS NULL OR length(currency) = 3),
  balance_after    INTEGER NOT NULL CHECK (balance_after >= 0),
  note             TEXT NOT NULL DEFAULT '',
  actor            TEXT NOT NULL DEFAULT '',
  created_at       TEXT NOT NULL,
  CHECK ((reason IN ('purchase', 'return', 'import') AND delta > 0)
      OR (reason IN ('use', 'broken', 'lost') AND delta < 0)
      OR reason = 'adjust'),
  CHECK (reason NOT IN ('use', 'return') OR project_id IS NOT NULL),
  CHECK ((unit_cost_micros IS NULL) = (currency IS NULL)),
  FOREIGN KEY (offer_id, part_id) REFERENCES offers (id, part_id)
) STRICT;
CREATE INDEX stock_movements_part ON stock_movements (part_id, seq);
CREATE INDEX stock_movements_project ON stock_movements (project_id, part_id)
  WHERE project_id IS NOT NULL;
CREATE INDEX stock_movements_offer ON stock_movements (offer_id) WHERE offer_id IS NOT NULL;

-- The ledger is append-only and is the only thing that changes parts.on_hand.
CREATE TRIGGER stock_movements_apply AFTER INSERT ON stock_movements
BEGIN
  UPDATE parts SET on_hand = on_hand + NEW.delta WHERE id = NEW.part_id;
  SELECT RAISE(ABORT, 'balance_after does not match on_hand')
   WHERE (SELECT on_hand FROM parts WHERE id = NEW.part_id) IS NOT NEW.balance_after;
END;
CREATE TRIGGER stock_movements_no_update BEFORE UPDATE ON stock_movements
BEGIN SELECT RAISE(ABORT, 'stock_movements is append-only'); END;
CREATE TRIGGER stock_movements_no_delete BEFORE DELETE ON stock_movements
BEGIN SELECT RAISE(ABORT, 'stock_movements is append-only'); END;

CREATE TABLE attachments (
  id         TEXT PRIMARY KEY,
  part_id    TEXT NOT NULL REFERENCES parts (id),
  kind       TEXT NOT NULL
             CHECK (kind IN ('model3d', 'source', 'datasheet', 'image', 'footprint', 'symbol', 'other')),
  filename   TEXT NOT NULL,
  media_type TEXT NOT NULL,
  size       INTEGER NOT NULL CHECK (size >= 0),
  sha256     TEXT NOT NULL CHECK (length(sha256) = 64),
  notes      TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL
) STRICT;
CREATE UNIQUE INDEX attachments_part_filename ON attachments (part_id, filename COLLATE NOCASE);
CREATE INDEX attachments_sha256 ON attachments (sha256);

CREATE TABLE idempotency (
  op           TEXT NOT NULL,
  key          TEXT NOT NULL,
  request_hash TEXT NOT NULL,
  response     TEXT NOT NULL,
  created_at   TEXT NOT NULL,
  PRIMARY KEY (op, key)
) STRICT, WITHOUT ROWID;

-- rowid = parts.seq
CREATE VIRTUAL TABLE parts_fts USING fts5 (body, tokenize = 'trigram');
```

Notes:
- `parts.on_hand` is written only by the `stock_movements_apply` trigger.
- `revision` guards descriptive edits: `part_update`, `part_archive` and an
  import that replaces the part bump `parts.revision` and set `updated_at`
  (`project_update` does the same for a project). A call that changes nothing,
  such as a patch with the stored values or archiving an archived part, succeeds
  and writes nothing: both keep their values. Changes to a part's stock, offers
  and attachments touch neither, and neither do changes to a project's BOM and
  allocations.
- Ledger order is `seq`, never `id` or `created_at`.
- The composite foreign keys guarantee that an offer named by a BOM line or a
  movement belongs to the same part, and they block the deletion of a referenced
  offer; `offer_remove` then sets `retired_at` instead.
- The only rows ever deleted are unreferenced offers, the price breaks of an
  offer that is deleted or whose prices are replaced, BOM lines, attachment
  rows, parameter rows, and `parts_fts` rows on reindex.

## 4. Core primitives

Everything a feature may build on. Paths are under `crates/buhin-core/src/`; `dodai::` names a
module of the engine, whose documentation has the details.

| Primitive | File | Contract |
|---|---|---|
| `Error`, `ErrorCode`, `Result` | `dodai::error`, `error.rs` | Stable codes (section 6); `message`, `hint`, `details`, `retryable`. `error.rs` adds the codes of Buhin and a function for each, such as `error::revision_conflict`, and lists all codes in `CODES`. `error::from_wire(json) → Option<Error>` reads the error object back: an unknown code or another shape gives `None`, and `retryable` follows from the code and `details.reason`, not from the JSON |
| Typed ids | `id.rs` (`dodai::ids!`) | `PartId`, `OfferId`, `SupplierId`, `ProjectId`, `AttachmentId`, `MovementId`; UUIDv7; the ids of one transaction (`Tx::new_id`) rise in the order they were made; a malformed id is `invalid_input` |
| `Timestamp` | `dodai::time` | RFC 3339 UTC, millisecond precision; supplied by the transaction, never read from the clock inside an operation |
| `Money`, `Currency` | `money.rs` | `i64` micro-units; decimal string in JSON; a JSON number is accepted through its shortest decimal text; more than six fractional digits or overflow is `invalid_input`; checked arithmetic; half-up rounding helper for derived values; every amount, given or computed, stays within the amount limit: arithmetic whose result exceeds it is an error, except in BOM costing, which leaves the amount out with a warning (SPEC section 7); so any amount that was written can be read back |
| `Quantity` | `units.rs` | Parse and format electronics notation to SI. The SI value is built from one decimal conversion of mantissa digits and exponent (never by multiplying floats), so equal quantities are equal numbers; the canonical text re-parses to the same number; total, never panics |
| Catalog, `UnitKind` | `catalog.rs` | SPEC Appendix A and B as static data: categories with identity parameter, stock units, parameter keys with kind and aliases |
| Normalization | `normalize.rs` | The only place keys are computed (table below) |
| Validation | `validate.rs` | Field limits (table below) and URL rules, used by operation input and by package import alike; the rule for the access token of `buhin serve`, used by it and by the client of a remote store. The rules for names, lines, long texts and idempotency keys are those of `dodai::validate` |
| Model | `model.rs` | The shared shapes (below), `serde` + `JsonSchema`, used with the same field names by every operation and by the package manifest |
| `Patch<T>`, `non_null` | `patch.rs` | `Patch<T>`: three-state field for updates (absent = keep, `null` = clear, value = set) with its JSON Schema. `non_null`: deserializer for an optional update field that cannot be cleared (absent = keep, value = set, `null` = error) |
| `Home` | `dodai::home`, `home.rs` | Resolves `BUHIN_HOME` (`home::PLACE`) to an absolute directory. The functions of `home.rs` know every path in the store. Mode `0700` rules for a new home live in section 2 |
| Paths of a caller | `dodai::files` | `open_source` and `write_dest` of `tx.env().files`: the rules for a path in section 5, "Paths". Their errors name the field and never the path. With a stand-in (section 5) they use that file instead of the path of the input and do not judge the path; `write_dest` replaces the stand-in and returns the file name for a directory. A home that does not exist protects nothing but its own place, which is no destination and neither is a directory above it, and it is not created. When it cannot be told where the home is, every path is `io`. That includes a home on a share or drive that cannot be reached |
| `Database`, `Schema` | `dodai::database` | SQLite open protocol, migrations, busy retries, version check, `begin(behavior)` and `connection_mut()` (section 2). Shared with the registry server |
| Store | `store/mod.rs` | The schema: application id and migrations |
| Blob store | `store/blobs.rs` | `put`, `open`, `exists` (section 2). `retry_transient(access)` of `dodai::files` repeats a file access that Windows denies for a moment |
| Package format & listing | `package/` | `.buhin` reader (`Package::open`, `Package::open_with`, `ReadLimits`), writer (`write_package`), `privacy_warnings`, and `package::listing(part, pointer) → Listing { summary, params, text, warning }` sharing parameter resolution, summary calculation and search text with `package_import` |
| Ledger | `store/ledger.rs` | `post(tx, Movement) → Posted` — the **only** code that inserts into `stock_movements`; checks stock and maps a shortfall to `insufficient_stock`, and a balance that cannot be represented to `invalid_input` for `quantity`. `net_use(tx, project, part)` — what a project has used of a part minus what it returned. `project_allocations(tx, project)` — the parts of which a project holds stock. `check_offer(tx, offer, part)` — the offer exists and belongs to the part |
| Project lookup | `store/projects.rs` | `resolve_project(tx, id or slug)` — every operation that accepts a project uses it |
| Search index | `store/search.rs` | `reindex_part(tx, part_id)` — called after any change to a part's searchable content (name, description, manufacturer, MPN, package, category, tags, location, notes, parameter texts, offer suppliers, SKUs). `hits_sql(query) → Option<(sql, parameters)>`, public: the term queries of free text over a table named `parts_fts`, giving `(seq, score)`; `None` for a query without terms, which filters nothing. Terms are split at white space or NUL. It has one subquery per term, combined with `UNION ALL` (`MATCH` cannot be OR-ed with `LIKE`). A term of three or more characters is passed to `MATCH` as a quoted string with embedded quotes doubled; a shorter term is `body LIKE '%term%' ESCAPE '\'`. Terms that differ only in letter case are one term; in a term under three characters this holds for ASCII letters only, which is what `LIKE` folds. A part matches when any term matches; order is matched-term count (most first), then the sum of the FTS `rank` of its `MATCH` hits (a `LIKE` hit counts 0; lowest first), then `parts.seq`. Without a term the order is `name_key`, then `seq` |
| Parameters | `params.rs` | `resolve` and `resolve_all`: a given key and value to the canonical key, text, number and unit (SPEC R3). `resolve_values`: the same for the import, with the unknown keys in place of the warnings about them. `resolve_filter(field, key, ParamFilter) → (key, ParamMatch)`: the same for a filter `{eq, min, max}`; it holds no SQL. A `ParamMatch::Text` is compared by `name_key`, a `Number` as a range with both ends included |
| Part loading | `store/parts.rs` | `load_part`, `load_summary`, duplicate lookup by hard and soft keys — one implementation, used by every group |
| Idempotency | `dodai::idempotency` | Applied by the engine to every mutating operation; operations never implement it themselves |
| `Op`, `Registry` | `dodai::op` | Section 5. `ops::registry()` has the operations of Buhin |
| `Buhin`, `Tx`, `Env` | `buhin.rs` | `open(home)` creates the store directories and gives a `Buhin`, which is `dodai::Engine<Env>`: `registry`, `call`, `run` (section 5). `Send`, not `Sync`: one handle per thread. `Env` has the blob store and the files of the caller |
| HTTP client | `http.rs` (feature `registry`) | `agent(base_url, timeouts, keep_connections)`: TLS, no redirects, and plain HTTP without a proxy to a loopback host only. `check_base_url`: the address without slashes at the end, or the rule it breaks. `transport_reason` and `read_reason`: a transport error as an `UnavailableReason`. The client that calls them writes the messages |
| Registry | `registry/` | Wire types of SERVER section 5, the stranger-text notice, and search/limit checks (always compiled). Behind the optional `registry` cargo feature (enabled by `buhin-cli`, off in `buhin-server`): `registries.json` configuration, secret token handling, and the blocking client on `http.rs` (`ureq` 3 + `rustls` with `ring` and `platform-verifier`) |
| Remote store | `remote/` | What a client and `buhin serve` send each other (section 7): address, type, protocol and limit of a call, always compiled. Behind the feature `registry`: `Remote::new(url, token)`, `offers(operation)` and `call(operation, input, meta)`, which sends a request at most once |
| `testkit` | `testkit.rs` (feature `testkit`), `dodai::testkit` | `TestHome`, `assert_store_consistent` (every violation `store_check` reports; orphan blobs are not violations). `dodai::testkit::process` starts and watches the binaries |

Row writers that more than one group needs live in `store/` beside the loaders
and exist once: inserting a part, updating its descriptive fields and writing
its parameters (`store/parts.rs`),
writing an offer with its price breaks, finding or creating its supplier by
name (`store/offers.rs`),
attaching a stored blob (`store/attachments.rs`). `part_create`, `part_update`,
`offer_set`, `attachment_add` and `package_import` call the same functions; an
operation never copies another group's SQL. Three of them are for `package_import`
only: `offers::set_offer_as` and `attachments::insert` add a row under a preferred
id, or under a new one when any row of the table has that id, and
`attachments::replace` puts another file in the place of an attachment, which keeps
its id and creation time (`set_offer` and `attach` call the first two with a new id).

Feature code lives in `ops/<group>.rs` (one file per group in SPEC section 6:
`catalog`, `parts`, `offers`, `stock`, `projects`, `bom`, `attachments`,
`package`, `store`), plus the pure modules `package/` (format reader and writer,
no database) and `bom/` (costing and rendering, no database).

### Model

| Type | Fields |
|---|---|
| `Part` | `id`, `name`, `category`, `description`, `manufacturer`, `mpn`, `package`, `stock_unit`, `location`, `tags`, `dimensions`, `params`, `extra`, `notes`, `on_hand`, `revision`, `archived`, `created_at`, `updated_at`, `offers`, `attachments`, `allocations: [{project_id, slug, quantity}]` |
| `PartSummary` | `id`, `name`, `category`, `manufacturer`, `mpn`, `package`, `stock_unit`, `on_hand`, `location`, `archived`, `tags`, `params` (key → text), `dimensions`, `best_prices: [{unit_price, currency, supplier}]` (one per currency, SPEC section 6), `attachments: [{id, kind, filename}]`. Reading one drops the fields it does not know, also inside `dimensions`, which is strict as input |
| `Supplier` | `id`, `name` |
| `ParamValue` | output: `{text, num, unit}`; input: a string, number or boolean |
| `Dimensions` | `length_mm`, `width_mm`, `height_mm`, `diameter_mm`, `pin_pitch_mm`, `pin_count`, `row_spacing_mm`, `weight_g`, `mounting_holes: [{x_mm, y_mm, diameter_mm}]`, `notes` |
| `Offer` | `id`, `supplier`, `sku`, `url`, `currency`, `pack_qty`, `moq`, `prices: [PriceBreak]`, `notes`, `checked_at`, `retired`. A part's offers are always listed by creation time, then id, with the retired ones last; that order is the tie-break of every price rule, none of which uses a retired offer |
| `PriceBreak` | `min_qty`, `pack_price`; output also `unit_price` (derived); input takes either |
| `Attachment` | `id`, `kind`, `filename`, `media_type`, `size`, `sha256`, `notes`, `created_at` |
| `Movement` | `seq`, `id`, `part_id`, `quantity` (signed), `reason`, `project_id`, `offer_id`, `unit_cost`, `currency`, `balance_after`, `note`, `actor`, `created_at` |
| `Project` | `id`, `slug`, `name`, `description`, `currency`, `status`, `revision`, `created_at`, `updated_at` |
| `BomLine` | `part_id`, `quantity`, `refs`, `offer_id`, `notes` |

### Normalization

| Key | Rule |
|---|---|
| `name_key`, supplier `name_key`, `mfr_key` | Lowercase, whitespace runs collapsed to one space, trimmed. A placeholder gives `''` for `mfr_key` |
| `mpn_key`, `sku_key` | Uppercase, all whitespace removed. Empty or a placeholder gives `NULL` |
| `package_key` | Uppercase; whitespace, `-` and `_` removed (`SOT-23` = `SOT23`). `''` without a package. Stored in `parts`; only `insert_part` and `update_part` in `store/parts.rs` write it |
| `term_key` (not stored) | A search term of three or more characters: as `name_key`. A shorter one: lowercase in ASCII letters only |
| `offer_key` | `s:` + `sku_key` when the offer has a SKU; else `u:` + `url_key` when it has a URL; else `''`. Unique per part and supplier: it is what makes `offer_set` and import update a listing instead of adding it twice |
| Placeholders | `-`, `?`, `n/a`, `na`, `none`, `unknown`, `generic`, in any letter case |
| `url_key` | Host lowercased, a port kept; every leading `www.` or `m.` label is dropped while a dot remains in the host (`m.com` stays); then the path without trailing slashes; then the query parameters named `id`, `pid`, `item`, `itemid`, `item_id`, `product`, `productid`, `product_id`, `sku`, `p`, `v` or `variant`, matched in any letter case, written in lowercase and sorted by name; values keep their case. Scheme, all other parameters and the fragment are dropped |
| `slug` | Lowercase ASCII letters and digits; every other run becomes `-`; trimmed of `-`; at most 64 characters; empty becomes `project` |
| `safe_filename` | Keep the text after the last `/` or `\`. Remove control and format characters (Unicode Cc, Cf). Replace `< > : " \| ? *` with `_`. Trim leading and trailing spaces and dots. If the text before the first dot is `CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, or `COM` or `LPT` followed by a superscript `¹`, `²` or `³`, in any letter case, prefix `_`. Cut to 120 UTF-8 bytes, keeping the extension when it is at most 32 bytes including its dot, and apply the device-name check again after the cut. An empty result becomes `file` |

### Limits

Enforced by `validate.rs` for operation input and package import alike; a
violation is `invalid_input` (or `package_invalid` on import) naming the field.

| Field | Limit |
|---|---|
| `name`, `manufacturer`, `mpn`, `package`, `location`, `sku`, supplier name, `media_type`, `actor`, package `author` and `generator` | 200 characters (`name` at least 1 and not blank), single line: no control characters |
| `description`, `notes`, `refs`, movement `note`, package `description` | 10 000 characters |
| `mounting_holes` | 200 entries |
| `tags` | 50 tags of at most 50 characters |
| Parameters | 100 per part; key `[a-z][a-z0-9_]{0,63}`; text 200 characters |
| `extra` | 64 KiB serialized, 32 levels of nesting |
| URL | 2 000 characters, `http` or `https`, no user information; no white space, control characters or backslashes; a host; a numeric port if any |
| Offers per part (retired ones count), price breaks per offer, attachments per part | 100, 50, 200 |
| Any quantity | 1 to 1 000 000 000 (`stock_set`, `initial_stock` and a manifest's `stock.on_hand` from 0) |
| Any amount | 0 to 1 000 000 000 currency units |
| `idempotency_key` | 1 to 128 printable ASCII characters |
| `sha256` | 64 lowercase hexadecimal characters |
| `part_search` `query` | 500 characters and 20 distinct terms |
| `project_list` `query` | 200 characters, single line; compared like a `name_key`, and blank means no filter |
| `limit` of a list | 1 to 500 |
| BOM lines set or removed in one call | 1 to 500 |
| Attachment file | 256 MiB |

`stock_set` also refuses a count whose difference to the stock is over the
quantity limit, because one movement records it.

### Approved dependencies

`buhin-core` and `buhin-cli`: `dodai`, pinned to a release. `rusqlite` has the version that Dodai uses, because its
types are part of that API, and is updated together with it.
`buhin-core`: `rusqlite` (`bundled`), `serde`, `serde_json` (`float_roundtrip`),
`schemars`, `uuid` (`v7`), `sha2`, `zip`
(`default-features = false`, `deflate`), optional `ureq` (`default-features = false`,
`rustls-no-provider`, `platform-verifier`) and `rustls` (`default-features = false`,
`ring`, `std`, `tls12`) behind the `registry` feature, and `tempfile` as an optional
dependency of the `testkit` feature; dev: `tempfile`, `proptest`,
`serde_path_to_error`.
`buhin-cli`: `serde_json`, and `clap` for the arguments of `buhin serve`.
`buhin-web`: `axum` (`default-features = false`), `tokio`, `maud`, `getrandom`,
`serde_json`, `http-body-util` (`channel`); dev: `scraper`
(`default-features = false`, `errors`), `cssparser`, `sha2`, `tower` (`util`),
`tokio` (`test-util`).
`buhin-server`: `buhin-core`, `axum`, `tokio`, `tokio-util` (`io`), `rusqlite`
(`bundled`, `hooks`), `serde`, `serde_json`, `clap` (`env`), `getrandom`,
`sha2`, `uuid`; dev: `tempfile`; for SERVER.md section 11 also `buhin-web` and
`maud`.
Anything else is a primitive request.

## 5. Operations

```rust
// dodai::op, with Env of buhin-core for E
pub enum OpKind { Read, Write { idempotency: Idempotency } }   // Optional | Required | Refused
pub enum Paths { None, Reads, Writes }

pub trait Op<E>: 'static {
    const NAME: &'static str;         // snake_case, "<group>_<verb>", e.g. "part_create"
    const DESCRIPTION: &'static str;  // written for an agent: what it does, when to use it
    const KIND: OpKind;
    const PATHS: Paths;               // no default: every operation states it
    const NETWORK: bool = false;      // reaches another machine, or manages which ones are reached
    type Input: serde::de::DeserializeOwned + serde::Serialize + schemars::JsonSchema;
    type Output: serde::Serialize + serde::de::DeserializeOwned + schemars::JsonSchema;
    type Prepared: Default;           // `()` for most operations

    /// Slow, lock-free work: hash files, write blobs and read archives for a write, and the
    /// network I/O of a read or a write. Must be idempotent. Runs before the transaction.
    fn prepare(_env: &E, _input: &Self::Input) -> Result<Self::Prepared> {
        Ok(Self::Prepared::default())
    }

    /// The operation, inside exactly one transaction (deferred for `Read`,
    /// `BEGIN IMMEDIATE` for `Write`). Runs at most once per call.
    fn run(tx: &Tx<'_, E>, input: &Self::Input, prepared: Self::Prepared) -> Result<Self::Output>;
}
```

`Tx` gives an operation: the connection, `now()`, `actor()`, `new_id()`, and the
`Env` (blob store, the files of the caller with the stand-in of the call). `Buhin` has:

```rust
pub type Buhin = dodai::Engine<Env>;
pub fn open(home: &Home) -> Result<Buhin>;

impl<E> Engine<E> {
    pub fn registry(&self) -> &'static Registry<E>;   // name, description, kind, paths, network, input and output JSON Schema
    pub fn call(&self, op: &str, input: serde_json::Value, meta: &CallMeta) -> Result<serde_json::Value>;
    pub fn run<O: Op<E>>(&self, input: O::Input, meta: &CallMeta) -> Result<Reply<O::Output>>;
    // `call_in` and `run_in` take the `Env` of one call before these arguments.
}
pub struct CallMeta { pub actor: String, pub idempotency_key: Option<String> }
pub struct Reply<T> { pub output: T, pub replayed: bool }
```

A *stand-in* is a file that an operation with a path uses instead of the path of its input.
`call_with_stand_in` is the only way to give one. It is trusted: a transport sets it to a file of
its own, never to a path that came with a request, and sets one for every operation with a path, also
when no file came. It is no part of the request hash. The function calls an
operation by its name; when the `PATHS` of the operation is `None`, that is `invalid_input` for the field
`file`.

What the engine does for every call, so operations do not:

1. Look up the operation (`unknown_op`).
2. An input that is not a JSON object is `invalid_input`. For writes: take
   `idempotency_key` out of the input object, or from `CallMeta`. Given in both
   places with different values → `invalid_input`. Missing where required →
   `idempotency_key_required`.
3. Deserialize the input. What does not fit the schema is `invalid_input` with
   `details.field` = the path of the offending field: `lines.0.quantity` for a field in
   the first entry of a list, the path of the missing field for a missing one, `*` in the
   place of a key that is not in the schema (`patch.*`), and `input` for the input itself.
   The error never repeats what was sent, neither a value nor an unknown key. Rules that
   an operation checks itself write an index as `lines[0].quantity`.
4. For writes with a key: compute the request hash — SHA-256 of the deserialized
   input serialized back to JSON with object keys sorted recursively — and look
   up `(op, key)`. Same hash → return the stored response with
   `"replayed": true`. Different hash → `idempotency_conflict`.
5. `prepare`. When it fails, a call with a key looks up `(op, key)` once more, as in
   step 4, before the error is returned: the same call may have committed meanwhile.
6. Begin the transaction. For writes with a key, look up `(op, key)` again: a
   concurrent call with the same key may have committed in the meantime.
7. `run`. For writes with a key, store the response. Commit; a read is rolled back. Any error rolls
   back everything, including the idempotency row, so a retry runs again.

Idempotency rows are kept forever in version 1.

### Rules for `Input` types

- A named struct with `#[serde(deny_unknown_fields)]`; an operation without input
  uses an empty struct. No `#[serde(flatten)]`, no enum at the root. Maps are
  `BTreeMap`.
- Schemas are generated with references inlined. A registry test asserts for
  every operation: root `type` is `object`, no root `oneOf`/`anyOf`/`allOf`/`$ref`,
  `additionalProperties` is `false`. The registry adds `idempotency_key` to the
  published `properties` of every write (and to `required` where required).
- Updates take a `patch` object whose clearable fields are `Patch<T>`: absent =
  keep, `null` = clear, value = set. Every `Patch<T>` field carries
  `#[serde(default, skip_serializing_if = "Patch::is_keep")]`; without it an
  absent field is an error, never a clear. Optional fields that cannot be cleared are
  `Option<T>` with
  `#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "non_null")]`
  and `#[schemars(with = "T")]`, so an absent field is kept, `null` is
  `invalid_input`, and the schema is the plain schema of `T`.
  Object fields (`params`, `dimensions`, `extra`) merge per key, `null` removing
  the key; arrays (`tags`) are replaced whole. `null` for a whole object field
  clears it. The merge of `extra` is one level deep: a nested value is replaced
  whole, and a `null` that `part_create` stored stays until its key is patched. In
  `params`, keys are removed before others are set, so
  `{"resistance": null, "ohms": "10k"}` sets the resistance. Limits apply to the
  merged result. Once the input has been read (step 3), `part_update` checks, in
  this order: the part exists, it is not archived, `expected_revision`, the
  values, whether anything changes, unique keys; `project_update` checks the
  values first and then follows the same order. `*_set` operations replace the
  record they address; `*_update` operations patch. The registry test asserts
  that no direct property of a `patch` object is `required` or has a `default`.

### Rules for `Output` types

- A named struct (root `type: object`), without `deny_unknown_fields`.
- Every field with `skip_serializing_if` also has `#[serde(default)]`, so a
  stored response can be read back on replay.
- The registry adds an optional boolean `replayed` to the published output
  properties of every write; `Buhin::call` sets it on a replay and `Buhin::run`
  reports it in `Reply`.

### Conventions for inputs and outputs

- Field names are `snake_case`. Ids end in `_id`. A project is accepted as id or slug.
- Quantities of stock are positive integers named `quantity`; the operation's
  reason gives the sign.
- Money: `{ "pack_price": "1.20", "currency": "USD" }` — decimal strings.
- Lists: `limit` (1 to 500; default 50, `part_search` 20) and `offset`; the output
  is `{ items, total }`. A `limit` out of range is `invalid_input`, never clamped.
- Paths (`PATHS != None`): a path input must be absolute; a relative path is
  `invalid_input`. A destination that is an existing directory gets the stored
  safe filename appended. An existing file is not replaced unless
  `overwrite: true`. Output files are written to a temporary file beside the
  destination and renamed. The output returns the absolute path written, with the
  separators of the platform.
  On Windows a path must be on a drive (`C:\…` or `\\?\C:\…`). A share (`\\host\share\…`,
  `\\?\UNC\…`), a device (`\\.\…`) and every other `\\?\…` form are `invalid_input` before
  any call to the file system, because Windows offers the sign-in of the user to the
  machine that such a path names.
  Any other source that is not a regular file (a directory, a pipe, a device) is `io`. The
  files of the store's own database (`buhin.db`, `buhin.db-wal`, `buhin.db-shm`) are
  `invalid_input` as a source and are not opened, because on Unix closing them would
  drop SQLite's locks. The directory of a destination must exist (`io` otherwise),
  also when the path ends in a separator, and must not be inside the store
  (`invalid_input`), whichever path leads there. The rule of the store wins: a missing
  directory whose nearest existing parent is in the store is `invalid_input`. The web view
  and a server give the files that they make in `tmp/` as stand-ins, to which none of this
  applies. On Windows a file name that contains
  a colon or ends with a dot or a space is `invalid_input`. A destination that exists
  and is not a regular file (a directory, a device, or a link whose target exists and is
  not a regular file) is `io`, with `overwrite` too; a link to a regular file or whose
  target does not exist counts as an existing file and is replaced itself with `overwrite`.
  An error about a path names the field and the reason, and never the path.
- Accepted limits of these rules:
  - Without `overwrite` the name is first claimed with an empty file, because a link does
    not work on every file system. A reader can see the file empty for a moment, and a
    process killed at that point leaves it; `overwrite: true` repairs it. When other content
    is found in the claim before the rename, it is kept and the call is `conflict`. Another
    empty file, and content that arrives between this check and the rename, is replaced.
  - The checks of a source and of a destination use the path twice, so the caller must not
    move or relink the directories of a path during the call.
  - A drive letter that the user mapped to a share, a mapped printer port (such as `LPT1` on
    Windows versions that resolve `C:\x\LPT1` as the port), and a link or junction on a local disk
    that leads to a share, are the user's own configuration and are followed. `BUHIN_HOME`,
    `--home`, and CLI `--json-file` are too, and are not checked (an MCP client cannot reach
    `--json-file`).
  - `//?/C:/…`, the long form of a drive written with `/`, is `invalid_input` as a path of an
    operation, because its text is that of a share. `C:/…` and `\\?\C:\…` are accepted.
  - The store checks its home, `blobs/`, each fan-out directory inside `blobs/`, and `tmp/`
    across second mounts and shares. A missing directory in the store that is given through
    a mapped drive or a second mount is still `io` (nothing is written), because only a new
    file shows that such a path leads into the store, and a directory created manually
    outside that layout and mounted under another name is not recognised.
  - Windows recognises a file of the database as a source by its path only, not through a hard
    link or a mapped drive. That is harmless: a lock belongs to the handle there, and the file is
    only read. A blob of the store may be a source, because it is only read.
- Non-fatal findings go in a `warnings: [string]` output field.
- Outputs omit `null` and empty collections, except the `items` of a list.

## 6. Errors

Every interface returns the same error object:
`{ "code", "message", "hint"?, "details"?, "retryable" }`.

| Code | Meaning | CLI exit |
|---|---|---|
| `invalid_input` | Validation failed; `details.field` names the field | 2 |
| `unknown_op` | No such operation in this interface | 2 |
| `idempotency_key_required` | The operation requires a key | 2 |
| `not_found` | `details.kind`, `details.id` | 3 |
| `conflict` | The request conflicts with current state; `details.reason` is `unique_key` (with `details.existing`), `archived`, `return_exceeds_use`, `file_exists` or `quota` (an account at a registry is full; `details.limit`, `details.max`) | 4 |
| `possible_duplicate` | Soft key; `details.candidates` | 4 |
| `revision_conflict` | `details.expected`, `details.actual` | 4 |
| `idempotency_conflict` | Key reused with a different input | 4 |
| `insufficient_stock` | `details.shortages`: `part_id`, `requested`, `on_hand` and `shortage` of each short part; from `bom_allocate` also `name` and `stock_unit` | 4 |
| `busy` | Store locked for too long; retryable | 5 |
| `unavailable` | A registry or the server of a remote store cannot be reached, gives no usable answer or limits requests; `details.reason` is `network`, `response`, `timeout`, `rate` or `busy`; `details.retry_after_s` when known; retryable, except with the reason `response` | 5 |
| `unauthorized` | A registry or the server of a remote store needs a token, or refuses this one; `details.reason` is `token`, `scope` or `owner` | 1 |
| `package_invalid` | Malformed or oversized `.buhin`; `details.pointer`; when the manifest is too large or has too many parts, also `details.limit` and `details.max` | 1 |
| `io` | A path given by the caller, or a file of the store, could not be read or written | 1 |
| `store` | The store cannot be used; `details.reason` is `not_a_buhin_store`, `too_new`, `upgraded` or `corrupt` | 1 |
| `internal` | A bug; never expected | 1 |

Dodai also has the code `idempotency_key_refused`, which no operation of Buhin returns.

A raw SQLite constraint failure that reaches a caller is a bug: operations check
first and map to the codes above.

## 7. Transports

### CLI (`buhin-cli`)

```
buhin <op> [key=value …] [--json <text | ->] [--json-file <path>] [--idempotency-key K]
           [--raw <field>] [--out <file> [--force]] [--pretty]
buhin ops                 list operations
buhin schema <op>         input and output JSON Schema: {"input": …, "output": …}
buhin batch               JSON Lines on stdin → JSON Lines on stdout, one transaction per line
buhin mcp                 MCP stdio server
buhin serve               web view and HTTP API (feature `web`)
buhin guide               how an agent should use Buhin
```

- Global: `--home <dir>` (or `BUHIN_HOME`), `--actor <name>` (or `BUHIN_ACTOR`),
  before or after the command; the later one wins. An empty actor counts as not
  given. Without `--home`, `BUHIN_URL` selects the store of a server ("Remote store" below).
- `key=value` is split at the first `=` and merged over `--json`. The value is
  taken verbatim when the operation's input schema accepts a string for that key
  (so `mpn=7805` stays a string, and `mpn=null` is the text `null`); otherwise it
  is parsed as JSON. The merge is by top-level field.
- The result is printed as JSON on stdout; an error as the error object on stderr
  with the exit code of section 6. JSON output is ASCII-only (non-ASCII escaped
  as `\uXXXX`), so no shell re-encodes it. Bad arguments are an `invalid_input`
  error object too. `ops` and `guide` print plain text.
- `--raw <field>` prints that string field of the result as UTF-8 text instead of
  JSON, with no newline added; the field has to be a required string of the output
  schema. `--out <file>` writes the output to a file instead of stdout
  (`buhin bom_export project=lamp format=csv --raw content --out bom.csv`) and
  replaces an existing file only with `--force`. Both are checked before the call, so
  a write does not commit with nowhere to put its result. When the output of a write
  still cannot be written, the error says that the operation took effect.
- `--out` goes through the writer that operations use for a destination
  (`dodai::files`), and has the same guarantees (section 5, "Paths"): no path inside the
  store, nothing new left after an error, and an old file
  unchanged until the complete output replaces it. A relative path belongs to the
  working directory. The command line makes the path absolute first, so on Windows
  `--out //?/C:/…` arrives as `\\?\C:\…` and is accepted, unlike as a path of an
  operation, and dots and spaces at the end of a non-verbatim name are dropped
  (`--out out.json.` writes `out.json`, unlike a `dest` of an operation); the path that is
  judged against the store is the path that is written, and no path is returned. On Windows
  a share or a device, `NUL` included, is `invalid_input`;
  elsewhere a device is `io`, as an existing directory is everywhere. The store is opened
  first; then the path is checked and a temporary file made beside it, the operation
  runs, and the file gets its name last. A process killed in between can leave
  `.buhin-*.tmp` there. On Windows a file that is read-only or that another program holds
  open is noticed only in that last step: the old content stays, and the error says that
  the operation took effect. `--force` replaces a symbolic link to a regular file (or whose
  target does not exist) itself and leaves its target unchanged; a link whose target exists
  and is not a regular file (such as a directory or device) is refused (`io`).
- The lines of `buhin batch`, `--json -` and `--json-file` are read into memory whole and
  have no size limit: they are the caller's own input.
- `buhin batch` answers line N of the input with line N of the output, malformed
  and blank lines included. Request: `{"op", "input"?, "idempotency_key"?}`;
  response: `{"ok": true, "result"}` or `{"ok": false, "error"}`. It opens the
  store when it reads the first line that names a known operation, and exits with
  0 unless stdin or stdout fails.
- There is no per-operation flag parsing: the registry is the only source of
  operations.
- All of this is `dodai::cli`. `buhin-cli` describes the product to it: names, variables,
  the guide, `buhin serve` and the client of a remote store.
- No error repeats what was typed, be it an operation, an argument, a field or a path. A
  repeated unknown field has `details.field` = `arguments`. A byte order mark at the start of
  `--json-file`, `--json -` and a line of `batch` is skipped.

### MCP (`buhin mcp`, `dodai::cli`)

A tools-only stdio server written directly on JSON-RPC; no SDK and no async
runtime. It is *dual-era*, as the specification calls it
(<https://modelcontextprotocol.io/specification>), because current clients use
either form:

- **Modern** (`2026-07-28`): no handshake. A request is modern when its
  `params._meta` carries `io.modelcontextprotocol/protocolVersion`; it must also
  carry `io.modelcontextprotocol/clientCapabilities` (else `-32602`). Methods:
  `server/discover`, `tools/list`, `tools/call` and `subscriptions/listen`.
  Every result has `resultType: "complete"` and the server identity in
  `_meta["io.modelcontextprotocol/serverInfo"]`. The `server/discover` result
  has `supportedVersions: ["2026-07-28"]`, `capabilities: { "tools": {} }` and
  `instructions`; it and the `tools/list` result also have `ttlMs` and
  `cacheScope`. That is `"public"`, but `"private"` for the tools of a remote
  store, because they depend on `BUHIN_URL`. Any other version is `-32022` with
  `data.supported: ["2026-07-28"]` and `data.requested`. `subscriptions/listen` is answered with
  the notification `notifications/subscriptions/acknowledged` (`notifications:
  {}`, `_meta["io.modelcontextprotocol/subscriptionId"]` = the request's id)
  and no result: the list of tools does not change while the process runs.
  There is no `ping` and no `initialize` in this form.
- **Legacy** (`2025-11-25`, `2025-06-18`): `initialize` answers with the
  requested revision when it is one of these two, else with `2025-11-25` (never
  an error); then `notifications/initialized`, `ping`, `tools/list`,
  `tools/call`, with none of the modern result fields. `2025-03-26` and older
  are not served (they require JSON-RPC batches).
- A request without the version key is legacy. Before `initialize` the only
  such requests served are `initialize` and `ping`; any other is `-32602`
  naming the missing `_meta` key, and so is `server/discover` without the key
  at any time.

Rules for both:

- One JSON message per line, compact, UTF-8, flushed, and nothing else on
  stdout, ever (diagnostics go to stderr). The server exits when stdin closes.
  An input line longer than 8 MiB is answered with `-32600` and skipped.
- A line that is not JSON, a blank one included, is `-32700`; JSON that is not a request object, or an
  array, is `-32600`; both without an `id`, and the server keeps reading.
  Notifications are never answered. An unknown method with an `id` is `-32601`.
  `params` that is present but not an object is `-32602`. The `id` is echoed with
  its JSON type.
- The only state the process keeps is what `initialize` gave it: that the
  legacy handshake happened, and the client's name. It takes no lock and
  touches no file until the first `tools/call`: discovery answers from the
  static registry in milliseconds, and a client may start the server twice or
  share it between conversations.
- One tool per operation, same name, `description` and the registry's input
  schema. Annotations on every tool: `readOnlyHint` is `KIND == Read && PATHS !=
  Writes`; `destructiveHint` is false only for read-only tools and for
  operations named `*_create` or `*_add`, which only add (everything else can
  replace or remove something); `idempotentHint` is true for reads and for writes
  that require an idempotency key, because a write with an optional key that is repeated without
  one can have a second effect; `openWorldHint` is
  `NETWORK`: a tool that takes a path does not reach another machine either, because a
  share or a device is refused (section 5, "Paths"). The list is one page; any `cursor` is `-32602`.
- `tools/call`: an unknown tool, a missing `name` or `arguments` that is not an object is
  `-32602`; a missing `arguments` is `{}`. A success is one text content item
  holding the compact JSON result. Every operation error, input validation
  included, is a tool result with `isError: true` and the error object as text.
  No `structuredContent` and no `outputSchema`.
- The agent instructions (SPEC R37) open with the search-before-asking rule, fit
  in 2 000 characters and say what matters in the first 500. Tool descriptions
  stay under 2 000 characters.
- The actor defaults to the client's name when the client gives one: from
  `initialize` in the legacy form, from the request's
  `_meta["io.modelcontextprotocol/clientInfo"]` in the modern form. A name that
  breaks the `actor` limit is ignored. A modern request without a name does not
  inherit the one given to `initialize`.

The implementer checks every method name and field against the published
specification, pins the revisions as constants with a link to it, and writes
the protocol test for both forms.

### HTTP and web (`buhin-web`)

The web view is server-rendered HTML that calls operations through `Buhin::run`; the
API is a loop over the registry through `Buhin::call`. Both open one handle per
request inside `spawn_blocking`. The only script is htmx, one vendored static file
that the binary serves from its own origin.

`buhin_web::serve` takes a `Config`: the home, the address to bind (default
`127.0.0.1:7341`), the public origin and the token. It blocks until Ctrl-C, then gives
running requests 10 seconds and store work whose client is gone at most 10 more.

- **Loopback** is `127.0.0.1` or `::1`. It has no public origin, and a token only when
  one is given.
- **Any other address** needs a public origin: the complete origin that browsers use,
  such as `https://buhin.example.com`, because behind a TLS proxy the server cannot
  know scheme and port. The proxy has to pass the `Host` header on. A token that is not
  given is generated and printed. A given one has at least 32 printable ASCII
  characters.

**API**

- `GET /api/v1/ops` answers `{ items, total }`. An item has `name`, `description`,
  `kind` (`read` or `write`), `idempotency_key_required` and `input_schema`.
- `POST /api/v1/ops/<op>` takes the input object as its body, `{}` when there is none.
  Success is 200 with the output of the operation, exactly as `Buhin::call` returns it;
  a replayed write has `replayed: true` in it.
- Only operations with `PATHS == None && !NETWORK` are listed and served; the others
  answer `unknown_op`.
- An error is the error object of section 6 with this status:

  | Error | Status |
  |---|---|
  | `invalid_input`, `idempotency_key_required` | 400 |
  | `unknown_op`, `not_found` | 404 |
  | `conflict`, `possible_duplicate`, `revision_conflict`, `idempotency_conflict`, `insufficient_stock` | 409 |
  | `busy` | 503, with `Retry-After: 1` |
  | `store`, `io`, `package_invalid`, `internal`, and for completeness `unavailable` and `unauthorized`, which no served operation returns | 500 |
  | The token is missing or wrong: `invalid_input`, field `authorization` | 401, with `WWW-Authenticate: Bearer` |
  | Rule 1 or 2 is broken: `invalid_input`, field `host`, `origin` or `sec-fetch-site` | 403 |
  | No such address below `/api/`: `not_found`, kind `address` | 404 |
  | Wrong method: `invalid_input`, field `method` | 405, with `Allow` |
  | The body is larger than 1 MiB: `invalid_input` | 413 |
  | Wrong content type: `invalid_input` | 415 |

  `package_invalid` is 500 here because no served operation reads a package, so it can
  only be a fault of the server; on a page the user supplied the file, and it is 422
  (DESIGN section 5.3).

- 1 MiB is a limit of the transport, not of the operations: a valid `bom_set_lines` with 500
  lines and long notes can be larger. Such a call must go through the command line or MCP.
- Responses are `application/json; charset=utf-8`.
- The header `Idempotency-Key` is the key of the call; a key in the input works too. The
  actor is `http`, or the value of `X-Buhin-Actor` when it is a valid actor; any other
  value is ignored.

**Pages**

- A page is a route from `page::get`, `page::post` or `upload::upload`, calls through
  `PageRequest::run`, and components. The actor is `web`. `run` refuses a write for a GET
  request, and `post` and `upload` call the page only after the CSRF token was checked.
- `post` requires the hidden `idempotency_key` and passes it to every write of the page.
- `problem::answer` is the one place that turns a failure into a status, an error
  summary and the errors at the controls (DESIGN sections 3.7 and 5.3).
- A form has at most 1,000 fields and 8 MiB, that of the login 16 KiB, and arrives within
  60 seconds. Otherwise it is refused with 413 or 408.
- `page::href` builds an address with a query, such as the link to the next page of a list
  with its filters. `page::Paging` reads the parameter `page` of a list, gives the `offset`
  for the operation and renders those links.
- `format` holds the display formats and reads form fields (DESIGN sections 6.1 and 6.2).
- The files under `/static/` are part of the binary. They are sent with
  `Cache-Control: no-cache` and an `ETag` of their content, so an upgrade shows at once.

Rules:

1. `Host` must be `127.0.0.1:<port>`, `localhost:<port>` or `[::1]:<port>` on a
   loopback bind, and the host of the public origin otherwise. The port may be left out
   when it is the default one of the scheme. Any other request is 403.
2. On every request other than GET and HEAD, `Origin`, when present, must equal the
   server's own origin exactly (`null` is rejected), and `Sec-Fetch-Site`, when present, must
   be `same-origin` or `none`. HTML forms also carry a per-process CSRF token. That of
   the login form is another one, because everybody can read that page.
3. `/api/v1/ops/*` accepts only `Content-Type: application/json`.
4. GET never changes state. No CORS headers are sent.
5. Every response carries `X-Content-Type-Options: nosniff`,
   `Referrer-Policy: same-origin` and a `Content-Security-Policy` of
   `default-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'`.
   It also carries `Cache-Control: no-store`, whatever its route says, because the inventory
   is private and an old page is wrong. Only a file under `/static/` that is sent, or that has
   not changed, has `no-cache` and its `ETag` instead. An answer that the HTTP library gives
   before a request reaches these rules, 400 for a malformed one and 431 for headers that are
   too large, has none of these headers and no content of the store.
6. A non-loopback bind requires a token of at least 128 random bits, generated
   by `buhin serve` or read from `BUHIN_TOKEN`, compared in constant time. API
   clients send it as `Authorization: Bearer`; the web view gets an
   `HttpOnly; SameSite=Strict` cookie from a login form. The token is never
   accepted in a URL and is required on every route except the login page (`GET` and
   `POST /login`) and the files under `/static/`. The cookie holds a random value of the
   process, not the token, and has `Secure` when the public origin is https; it ends with
   the process. A page request without it is redirected to `/login` (DESIGN section 4.10
   has the exception for htmx), an API request without the bearer token is 401. A wrong
   token at the login is answered after one second.
   Non-loopback serving is plain HTTP and belongs behind a TLS proxy.
7. Uploads are streamed to `tmp/upload-<server id>`, readable on Unix for the user of
   the server only, with a hard size cap, passed
   to the path operation in-process, and removed when the call returns.
   - The client's filename goes through `safe_filename`.
   - Upload calls carry no idempotency key: `attachment_add` and `package_import` are
     repeatable by content.
   - The CSRF token comes before the file, or nothing is written.
   - A client that sends nothing for 60 seconds is cut off with 408.
   - A form over one of these limits is refused with 413: 1,000 parts; 8 MiB for the
     names and texts of the form; the size of the largest file and 8 MiB for the whole
     body; 64 KiB (`MAX_PART_HEAD`) that arrive while the server waits for the headers of
     the next part, and what the last read brought with them, which is less than 1 MiB.
   - These limits hold for every upload that rules 1, 2 and 6 let through, before its
     CSRF token is checked.
   - The size of the file does not count for the memory of a request, but its texts do.
     With the copies that are made of them, 8 MiB of plain text take at most about
     40 MiB. Text that is not UTF-8, or that has to be escaped when the form is shown
     again, takes at most about 150 MiB for a moment, also without a CSRF token. These
     figures count for each simultaneous request.
   - On start, `tmp/upload-*` files older than 24 hours are removed; the files that a
     download is made from have such names too. So are `tmp/.buhin-*` files, which an
     export writes before it gives them their name.
8. Downloads (attachments, packages and BOMs) carry `Content-Disposition:
   attachment` with the safe filename and, instead of the policy of rule 5,
   `Content-Security-Policy: sandbox; default-src 'none'`. The
   content type is `application/octet-stream` except for PNG, JPEG, GIF and WebP,
   which are shown through `<img>` only.
9. Stored text is always escaped by the templates; no raw-HTML insertion of
   stored data.

The server sets no time limit for request headers, for the body of a call of `/api/v1/ops` and for a
download that nobody reads, so a server that others can reach belongs behind a proxy that
does.

### Remote store (v0.4, `buhin_core::remote`)

Every operation works (SPEC R45–R49), except those with `NETWORK` (R50).

The storage is not abstracted: there is one store implementation, SQLite, and it runs on the
server. What moves over the network is the *operation*, which already has one name, schema and
error form in every interface. `buhin serve` is the server; there is no second one.

**Selection.** The CLI decides once per process: `--home`, else `BUHIN_URL`, else
`BUHIN_HOME`, else the default. An empty variable counts as not given. There is no flag for the
address or the token. `buhin serve` ignores `BUHIN_URL`: it always serves a local store. `ops`,
`schema` and `guide` answer from the registry of the binary and contact nobody. The `tools/list`
of `buhin mcp` leaves out what the remote store does not offer.

**One route.** Every call of a remote store is `POST /api/v1/call`, whether it has a file or not.
The API for other programs, `/api/v1/ops`, stays as it is: its limit, its headers and the
operations it serves. A server from before v0.4 does not have the route and answers 404, so an old
server is noticed before anything happens, and nothing has to be asked first.

**One seam.** `Product::remote` of Dodai takes the client, and single calls, `batch` and `mcp` all
call through its `Session`, which has a local or a remote store. Nothing above it knows which one it is. Input is still read with the
schemas of the client; the server alone validates it.

**Client.** It is blocking, sits next to the registry client and shares with it, through one
function each, the HTTP agent, the rules for a base URL and the mapping of transport errors.
- `https`, or `http` to a loopback host, which gets no proxy. No redirects. Connect within 10 seconds; a JSON call
  ends within 120 seconds. An answer of more than 64 MiB of JSON is
  refused, so that a broken server cannot fill the memory (SPEC R45).
- A call of an operation with a path has no total limit, because a slow line may need long for
  256 MiB. It fails after 30 seconds in which no byte moves. That limit does not run while the
  server works: from the last byte of the request to the end of the head of the answer, 10 minutes
  are allowed. The HTTP library has no setting for the difference, so `http::agent` puts a thin
  layer on its connection, through the part of its interface that it may change in any release.
- Two agents per process that keep their connections, so that `batch` and `mcp` reuse them: one for
  calls with a path, one for the others. The one
  of the registry client keeps none. A request is never sent again by the client, on a
  connection that the server closed either.
- Every call has `Expect: 100-continue`. A server that refuses the token, or that does not have the
  route, answers without reading the body and closes the connection; if the body were on its way,
  that answer could be lost.
- A call whose line is over 8 MiB is `invalid_input` for the field `input` and is not sent.
- The token follows the rule of `buhin serve` (at least 32 printable ASCII characters), not that
  of a registry token. Without `BUHIN_TOKEN` no header is sent, which a loopback server accepts.
- The actor and the idempotency key go in the call, not in headers, which cannot carry every
  valid one. An invalid actor is `invalid_input`, and an empty one stays empty, as with a local
  store.

**Errors**, in this order:

| Answer | Error |
|---|---|
| 401 | `unauthorized`, reason `token` |
| 502 or 504, whatever the body: a proxy answers so, never `buhin serve` | `unavailable`, reason `network` |
| An error object that contains the token | `unavailable`, reason `response` |
| 404 `not_found` of kind `address` | `unavailable`, reason `response`; the hint says to check the address or update the server |
| An error object with a code of section 6 | That error, unchanged |
| 503 without one | `unavailable`, reason `network` |
| 413 without one | `unavailable`, reason `response`; the hint says to raise the limit of the proxy to 300 MiB |
| Not reachable, or too late | `unavailable`, reason `network` or `timeout` |
| Anything else, redirects and success that is not JSON included | `unavailable`, reason `response` |

The token is looked for in every decoded string and key of an error object, because it may contain
`"` or `\`; the output of an operation is stored data and is not searched.

When the request of a write may have arrived and no answer did, the hint says that the call may
have taken effect, and to repeat it with the same idempotency key or else to read the state first.
An answer that cannot be used counts as none when its status is 2xx or 5xx. Without an answer, the
request may have arrived once the HTTP library has taken from its body, which it does after the
connection, the TLS handshake and the head. Before that, no answer warns: a proxy that answers the
head alone did not pass the call on.

**A call.** The body of a request and of a success is one line of compact JSON, a line feed, then
the bytes of a file, if any, to the end. `Content-Length` is required both ways, so a cut transfer
is noticed. The type is `application/vnd.buhin.call`, which a page of another site cannot send
without asking first. Rules 1, 2 and 6 hold; when the server has a token, it is the bearer token,
never the cookie. An error is an ordinary JSON error with the status of the API above, except that
`package_invalid` is 422, because the caller sent the package.

- The line of a request is `{"protocol": 1, "op", "input", "actor"?, "idempotency_key"?, "file"?}`.
  `file` is true when a file follows, which can be empty. The line has at most
  8 MiB, the longest line of the MCP server. Another `protocol` is
  `invalid_input` for the field `protocol`, with a hint to update the older side, and so is an
  unknown field of the line for that field. A line that is no JSON object or has no line feed is
  `invalid_input` for the field `line`, and a request without `Content-Length` for the field
  `content-length`, both with 400. The line of an answer is the output of the operation.
- Operations with `NETWORK` are `unknown_op`. One with a path is served only as follows; a file
  with any other operation, and bytes that the line does not announce, are `invalid_input` for the
  field `file`.
- A client that sends nothing for 60 seconds is cut off with 408. A call that is refused after its
  line is still read to its end, because the client may see the answer only then.

- *Reads* (`attachment_add`, `package_inspect`, `package_import`). The client opens the path
  under the rules for a source, against the local home, and sends the content. The path stays on its
  machine. In its place `path` is `<SHA-256 of the path>/<file name>`: the operation takes the
  default name from it, and it makes the request hash, so the same key with the same path is the
  same call, and with another path `idempotency_conflict`, as with a local store (R33). The server
  stores the bytes in `tmp/upload-<random>`, which on Unix only its user can read, and gives that
  file to the call as the *stand-in* (section 5).
  If the file cannot be opened, the call is a write and it has a key, the client sends the line
  alone, and the server answers a call that it remembers. The stand-in is then a path where nothing
  exists, never none. When the server answers `io`, the error is that of the local file. Without a
  key, and for `package_inspect`, which nothing records, nothing is sent.
  A file that becomes shorter or longer while it is sent is `io`: the client holds the last bytes
  back, and the server does not run a call that is cut.
- *Writes* (`attachment_export`, `package_export`). `dest` is sent empty. The operation writes to a
  stand-in, and the answer is the output and the file. `path` in the output is the name that the
  file gets in a directory, which only the operation knows; the client accepts only one that
  `safe_filename` leaves as it is, and only a file with the `size` of the output and at most 3 GiB.
  It writes the file with `write_dest` against the local home and puts the local path in the output.
  The destination is judged then, after the operation, as in a local call. These operations are
  reads, so nothing records them: a repeated export makes the file again. An export that failed left
  no file, and one that succeeded is `conflict` when it is repeated without `overwrite`.

A file that is sent has at most 256 MiB, packages too, as in the web view: `invalid_input` from the
client, 413 from the server. The server removes its file when the call ends, when the answer was sent
and when the connection breaks. There is no limit on simultaneous uploads, as in the web view:
everybody who can send one has the token.

The client is part of the cargo feature `registry`, which has the HTTP library.

**Tests.** The suites of the CLI for single calls, `batch` and `mcp` also run against a real
`buhin serve`. In addition: no local store appears; no server, a wrong token, a redirect, an
answer that is cut, endless or not JSON; an answer lost after the commit, then the same key;
two clients that take the last piece of stock; each file operation with a path that exists only
on the client; a call without a local home, `--out` included; an export into a directory; an
actor beyond ASCII, an invalid and an empty one; a server without the route and one with another
`protocol`; an import that works longer than 30 seconds.

## 8. Testing strategy

| Level | Where | What |
|---|---|---|
| Unit | next to the code | Parsers, normalization, validation, costing, format reader: table and property tests |
| Operation | `buhin-core/tests/` | Each operation against a `TestHome`, including every error code it can return; each test ends with `assert_store_consistent` |
| Registry | `buhin-core/tests/registry.rs` | Schema shape of every operation; idempotency (reordered keys, omitted defaults, key in input or in `CallMeta` are one request) |
| Threads | `buhin-core/tests/concurrency.rs` | Many `Buhin` handles on one home |
| Processes | `buhin-cli/tests/` | The real binary: many `buhin batch` processes started together (each opens the store on its first call), and churn of one-shot `buhin <op>` processes |
| Protocol | `buhin-cli/tests/mcp.rs` | JSON-RPC conversations against `buhin mcp`, both eras |

Concurrency cases that must exist: cold start of an empty home by N processes;
racing `stock_remove` to zero (no negative, no lost update); the same
idempotency key sent in parallel (one effect, the rest replayed); a replay after
the first call's source file was deleted; parallel `part_create` with the same
manufacturer and MPN (exactly one wins); parallel `part_update` with the same
`expected_revision` (exactly one wins); parallel `attachment_add` of the same
file; parallel `package_import` of the same package; parallel `bom_allocate` of
two projects that compete for the same stock; parallel `bom_allocate` of the
same project with different keys (allocated ends at required, never more); the
same key with different inputs in parallel (one effect, the rest
`idempotency_conflict`); parallel `offer_set` for the same part, supplier and
SKU (one offer); parallel `stock_set` (the ledger still sums to on hand);
parallel `project_create` with the same slug; a process killed in the middle of
a batch of writes (the store stays consistent and usable); a binary with an older
schema version against a migrated store. Every such test ends with
`testkit::assert_store_consistent`.

## 9. Decisions

| Decision | Why |
|---|---|
| SQLite in WAL mode, `synchronous = FULL` | Multi-process safety, transactions and constraints with no server; an acknowledged ledger entry must survive power loss |
| Synchronous core | The store is synchronous; async belongs to the web crate only |
| Invariants in the database | Triggers, checks and foreign keys hold whatever code path writes |
| Offers are retired, not deleted | The ledger and BOM pins keep their supplier |
| Hand-written MCP stdio loop | Tools come from the registry at runtime and the protocol surface needed is small. Revisit if resources, prompts or HTTP transport are needed |
| Read operations may write files in `run` | Simpler than a third phase; a WAL reader blocks nobody |
| Server-rendered web view | One binary, no JS build step, types shared with the core |
| No FX conversion | Rates are outside the store; totals per currency are exact |
| A remote store moves operations, not SQL or files | Invariants, search and retries stay in one implementation. A database server would need a second store and still leave the attachments; SQLite in WAL mode does not work on a network share |
| Archive instead of delete | The ledger must stay attributable |

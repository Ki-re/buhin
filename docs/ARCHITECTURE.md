# Buhin — architecture

Owned by the project lead. This file defines the **primitives**. Features are
built on them; a feature that needs something this file does not provide files a
primitive request (see [AGENTS.md](../AGENTS.md)) instead of working around it.

## 1. Shape

```
crates/
  buhin-core/   domain, store, operation registry, .buhin format, BOM costing
  buhin-cli/    the `buhin` binary: generic CLI, `batch`, `mcp`, `serve`
  buhin-web/    optional web view and HTTP API (cargo feature `web` of the CLI)
  buhin-server/ registry / marketplace server (v0.3, not started)
```

Dependency direction: `cli → web → core`, `cli → core`. `core` depends on no
other workspace crate and has no async runtime, no HTTP, no terminal code.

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
tmp/                staging for blob writes (same volume as blobs/)
```

Tests never use the default home. They create a temporary one (`testkit::TestHome`).

### Opening a store (safe for N processes on an empty home)

1. `create_dir_all` for the home, `blobs/`, `tmp/`.
2. Open the connection. Set `busy_timeout = 10000` **first**.
3. `journal_mode = WAL` (retry on `SQLITE_BUSY`), `synchronous = NORMAL`,
   `foreign_keys = ON`.
4. Read `user_version`. If it is lower than the binary's schema version:
   `BEGIN IMMEDIATE`, read `user_version` **again**, apply the missing migrations,
   set `user_version`, `COMMIT`. If it is higher: fail with `store_too_new`.

### Transactions

- Reads run in a deferred transaction (one consistent snapshot per operation).
- Writes run in `BEGIN IMMEDIATE`. Never upgrade a read transaction to a write.
- `SQLITE_BUSY` at begin or commit is retried with jittered backoff for up to
  30 s, then surfaces as `busy` (retryable).
- Slow work (hashing files, writing blobs, reading archives) happens **before**
  the write transaction, in the operation's `prepare` step. The write lock is
  held only for SQL.

### Blobs

`put(reader) → (sha256, size)`: stream to a file in `tmp/` while hashing, fsync,
then rename to `blobs/<aa>/<hash>`. If the destination already exists, that is
success (same content). A blob is always written before the row that refers to
it; a failed transaction may leave an orphan blob, never a dangling row.
Orphans are reported by `store_check`.

## 3. Schema (version 1)

The lead owns the schema. Features do not add tables, columns, indexes, triggers
or migrations; a schema change is a primitive request.

Conventions: ids are UUIDv7 text; timestamps are RFC 3339 UTC with milliseconds
(`2026-12-24T10:00:00.000Z`); money is integer micro-units; `*_key` columns hold
normalized values computed by `normalize.rs`.

```sql
PRAGMA application_id = 0x42554849;  -- 'BUHI'

CREATE TABLE meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE parts (
  id           TEXT PRIMARY KEY,
  name         TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
  name_key     TEXT NOT NULL,
  category     TEXT NOT NULL,
  description  TEXT NOT NULL DEFAULT '',
  manufacturer TEXT,
  mpn          TEXT,
  mfr_key      TEXT NOT NULL DEFAULT '',
  mpn_key      TEXT,
  package      TEXT,
  location     TEXT,
  stock_unit   TEXT NOT NULL DEFAULT 'pcs',
  on_hand      INTEGER NOT NULL DEFAULT 0 CHECK (on_hand >= 0),
  tags         TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(tags)),
  dimensions   TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(dimensions)),
  extra        TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(extra)),
  notes        TEXT NOT NULL DEFAULT '',
  revision     INTEGER NOT NULL DEFAULT 1,
  archived_at  TEXT,
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL
) STRICT;
CREATE UNIQUE INDEX parts_mfr_mpn ON parts (mfr_key, mpn_key) WHERE mpn_key IS NOT NULL;
CREATE INDEX parts_name_key ON parts (name_key);
CREATE INDEX parts_category ON parts (category);

CREATE TABLE part_params (
  part_id TEXT NOT NULL REFERENCES parts (id) ON DELETE CASCADE,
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
  url        TEXT,
  notes      TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE offers (
  id          TEXT PRIMARY KEY,
  part_id     TEXT NOT NULL REFERENCES parts (id) ON DELETE CASCADE,
  supplier_id TEXT NOT NULL REFERENCES suppliers (id),
  sku         TEXT,
  sku_key     TEXT,
  url         TEXT,
  url_key     TEXT,
  currency    TEXT NOT NULL CHECK (length(currency) = 3),
  pack_qty    INTEGER NOT NULL DEFAULT 1 CHECK (pack_qty >= 1),
  moq         INTEGER NOT NULL DEFAULT 1 CHECK (moq >= 1),
  notes       TEXT NOT NULL DEFAULT '',
  checked_at  TEXT,
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL
) STRICT;
CREATE UNIQUE INDEX offers_supplier_sku ON offers (supplier_id, sku_key) WHERE sku_key IS NOT NULL;
CREATE INDEX offers_part ON offers (part_id);
CREATE INDEX offers_url_key ON offers (url_key) WHERE url_key IS NOT NULL;

CREATE TABLE price_breaks (
  offer_id          TEXT NOT NULL REFERENCES offers (id) ON DELETE CASCADE,
  min_qty           INTEGER NOT NULL CHECK (min_qty >= 1),
  unit_price_micros INTEGER NOT NULL CHECK (unit_price_micros >= 0),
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

CREATE TABLE bom_lines (
  project_id TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
  part_id    TEXT NOT NULL REFERENCES parts (id),
  quantity   INTEGER NOT NULL CHECK (quantity >= 1),
  refs       TEXT NOT NULL DEFAULT '',
  offer_id   TEXT REFERENCES offers (id) ON DELETE SET NULL,
  notes      TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (project_id, part_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX bom_lines_part ON bom_lines (part_id);

CREATE TABLE stock_movements (
  id               TEXT PRIMARY KEY,
  part_id          TEXT NOT NULL REFERENCES parts (id),
  delta            INTEGER NOT NULL CHECK (delta <> 0),
  reason           TEXT NOT NULL
                   CHECK (reason IN ('purchase', 'return', 'import', 'use', 'broken', 'lost', 'adjust')),
  project_id       TEXT REFERENCES projects (id),
  offer_id         TEXT REFERENCES offers (id) ON DELETE SET NULL,
  unit_cost_micros INTEGER CHECK (unit_cost_micros IS NULL OR unit_cost_micros >= 0),
  currency         TEXT CHECK (currency IS NULL OR length(currency) = 3),
  balance_after    INTEGER NOT NULL CHECK (balance_after >= 0),
  note             TEXT NOT NULL DEFAULT '',
  actor            TEXT NOT NULL DEFAULT '',
  created_at       TEXT NOT NULL,
  CHECK ((reason IN ('purchase', 'return', 'import') AND delta > 0)
      OR (reason IN ('use', 'broken', 'lost') AND delta < 0)
      OR reason = 'adjust'),
  CHECK (reason NOT IN ('use', 'return') OR project_id IS NOT NULL)
) STRICT;
CREATE INDEX stock_movements_part ON stock_movements (part_id, id);
CREATE INDEX stock_movements_project ON stock_movements (project_id, part_id)
  WHERE project_id IS NOT NULL;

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
  part_id    TEXT NOT NULL REFERENCES parts (id) ON DELETE CASCADE,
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

CREATE VIRTUAL TABLE parts_fts USING fts5 (part_id UNINDEXED, body, tokenize = 'trigram');
```

Notes:
- `parts.on_hand` is written only by the `stock_movements_apply` trigger, and
  stock changes do not bump `parts.revision` (revision guards descriptive edits).
- The `(mfr_key, mpn_key)` index includes archived parts on purpose: re-creating
  an archived part reports the archived one so it can be restored with its ledger.
- Parts and projects referenced by the ledger cannot be deleted; they are archived.

## 4. Core primitives

Everything a feature may build on. Paths are under `crates/buhin-core/src/`.

| Primitive | File | Contract |
|---|---|---|
| `Error`, `ErrorCode`, `Result` | `error.rs` | Stable codes (section 6); `message`, `hint`, `details`, `retryable` |
| Typed ids | `id.rs` | `PartId`, `OfferId`, `SupplierId`, `ProjectId`, `AttachmentId`, `MovementId`; UUIDv7; parse errors are `invalid_input` |
| `Timestamp` | `time.rs` | RFC 3339 UTC, millisecond precision; supplied by the transaction, never read from the clock inside an operation |
| `Money`, `Currency` | `money.rs` | `i64` micro-units; decimal string in JSON (numbers accepted on input); checked arithmetic |
| `Quantity`, `UnitKind` | `units.rs` | Parse and format electronics notation to SI; total, never panics |
| Catalog | `catalog.rs` | Static categories and parameter dictionary with aliases and unit kinds |
| Normalization | `normalize.rs` | `name_key`, `mpn_key`, `sku_key`, `url_key`, `slug`, `safe_filename` — the only place keys are computed |
| `Home` | `home.rs` | Resolves `BUHIN_HOME`; knows every path in the store |
| Store | `store/mod.rs` | Open protocol, migrations, read/write transactions with retry (section 2) |
| Blob store | `store/blobs.rs` | `put`, `open`, `exists`; atomic, idempotent |
| Ledger | `store/ledger.rs` | `post(tx, Movement) → Posted` — the **only** code that inserts into `stock_movements`; checks stock and maps a shortfall to `insufficient_stock` |
| Search index | `store/search.rs` | `reindex_part(tx, part_id)` — call after any change to a part's searchable content; query builder for `part_search` |
| Idempotency | `store/idempotency.rs` | Applied by the registry to every mutating operation; operations never implement it themselves |
| `Op`, `Tx`, `Env`, `Registry` | `op.rs` | Section 5 |
| `Buhin` | `buhin.rs` | The public facade: `open`, `registry`, `call`, `run` |
| `testkit` | `testkit.rs` (feature `testkit`) | `TestHome`, invariant assertions shared by all crates' tests |

Feature code lives in `ops/<group>.rs` (one file per group in SPEC section 6:
`catalog`, `parts`, `offers`, `stock`, `projects`, `bom`, `attachments`,
`package`, `store`), plus the pure modules `package/` (format reader and writer,
no database) and `bom/` (costing and rendering, no database). Shared row loading
(for example "load a full part") lives in one place and is reused, not copied.

## 5. Operations

```rust
pub enum OpKind {
    Read,
    Write { idempotency: Idempotency },   // Optional | Required
}

pub trait Op: 'static {
    const NAME: &'static str;             // snake_case, "<group>_<verb>", e.g. "part_create"
    const DESCRIPTION: &'static str;      // written for an agent: what it does, when to use it
    const KIND: OpKind;
    type Input: serde::de::DeserializeOwned + serde::Serialize + schemars::JsonSchema;
    type Output: serde::Serialize + serde::de::DeserializeOwned + schemars::JsonSchema;

    /// Slow, lock-free preparation: hash files, write blobs, read archives.
    /// Must be idempotent. Runs before the transaction. Default: nothing.
    fn prepare(_env: &Env, _input: &mut Self::Input) -> Result<()> { Ok(()) }

    /// The operation. Runs inside exactly one transaction (deferred for `Read`,
    /// `BEGIN IMMEDIATE` for `Write`). May be re-run after `SQLITE_BUSY`, so it
    /// must depend only on `input` and the database.
    fn run(tx: &Tx<'_>, input: Self::Input) -> Result<Self::Output>;
}
```

`Tx` gives an operation: the connection, `now()`, `actor()`, `new_id()`, and the
`Env` (home paths, blob store). `Buhin` exposes:

```rust
impl Buhin {
    pub fn open(home: &Home) -> Result<Buhin>;
    pub fn registry() -> &'static Registry;      // name, description, kind, input and output JSON Schema
    pub fn call(&self, op: &str, input: serde_json::Value, meta: &CallMeta) -> Result<serde_json::Value>;
    pub fn run<O: Op>(&self, input: O::Input, meta: &CallMeta) -> Result<O::Output>;
}
pub struct CallMeta { pub actor: String, pub idempotency_key: Option<String> }
```

What the registry does for every call, so operations do not:

1. Look up the operation (`unknown_op`).
2. For writes: take `idempotency_key` from the input object (the published input
   schema of every write operation includes it) or from `CallMeta`. Missing where
   required → `idempotency_key_required`.
3. Deserialize the input (`invalid_input`, naming the field).
4. `prepare`.
5. Begin the transaction; for writes with a key, look up `(op, key)`: same request
   hash → return the stored response; different hash → `idempotency_conflict`.
   The request hash is SHA-256 of the canonical JSON of the deserialized input.
6. `run`; for writes with a key, store the response; commit. Any error rolls
   back everything, including the idempotency row, so a retry runs again.

Schemas are generated with references inlined (flat `type: object`), because some
MCP clients mishandle `$ref`.

### Conventions for inputs and outputs

- Field names are `snake_case`. Ids end in `_id`. A project is accepted as id or slug.
- Quantities of stock are positive integers named `quantity`; the operation's
  reason gives the sign.
- Money: `{ "unit_price": "0.0021", "currency": "USD" }` — decimal strings.
- Lists: `limit` (default 50, max 500) and `offset`; the output is `{ items, total }`.
- Updates take a `patch` object: absent = keep, `null` = clear, value = set.
  Maps (`params`) merge per key; arrays (`tags`) are replaced.
- Non-fatal findings go in a `warnings: [string]` output field.
- Outputs omit `null` and empty collections.

## 6. Errors

Every interface returns the same error object:
`{ "code", "message", "hint"?, "details"?, "retryable" }`.

| Code | Meaning | CLI exit |
|---|---|---|
| `invalid_input` | Validation failed; `details.field` names the field | 2 |
| `unknown_op` | No such operation | 2 |
| `idempotency_key_required` | The operation requires a key | 2 |
| `not_found` | `details.kind`, `details.id` | 3 |
| `conflict` | Hard unique key; `details.existing` | 4 |
| `possible_duplicate` | Soft key; `details.candidates` | 4 |
| `revision_conflict` | `details.expected`, `details.actual` | 4 |
| `idempotency_conflict` | Key reused with a different input | 4 |
| `insufficient_stock` | `details.shortages` | 4 |
| `busy` | Store locked for too long; retryable | 5 |
| `package_invalid` | Malformed or oversized `.buhin` | 1 |
| `io` | A path given by the caller could not be read or written | 1 |
| `store` | The store cannot be opened (too new, not a Buhin store, corrupt) | 1 |
| `internal` | A bug; never expected | 1 |

## 7. Transports

### CLI (`buhin-cli`)

```
buhin <op> [key=value …] [--json <inline | @file | ->] [--idempotency-key K] [--pretty]
buhin ops                 list operations
buhin schema <op>         input and output JSON Schema
buhin batch               JSON Lines on stdin → JSON Lines on stdout, one transaction per line
buhin mcp                 MCP stdio server
buhin serve               web view and HTTP API (feature `web`)
buhin guide               how an agent should use Buhin
```

Global: `--home <dir>` (or `BUHIN_HOME`), `--actor <name>` (or `BUHIN_ACTOR`).
`key=value` pairs are merged into the input object; a value is parsed as JSON
when it is valid JSON, otherwise taken as a string. The result is printed as JSON
on stdout; an error as the error object on stderr with the exit code of section 6.
There is no per-operation flag parsing: the registry is the only source of
operations.

### MCP (`buhin-cli`, module `mcp`)

A tools-only stdio server written directly on JSON-RPC (`initialize`,
`notifications/initialized`, `ping`, `tools/list`, `tools/call`); no SDK and no
async runtime. One tool per operation, same name, the registry's input schema,
annotations from `OpKind` (`readOnlyHint`, `idempotentHint`). Errors are returned
as tool results with `isError: true` and the error object as text. The
`initialize` result carries the agent instructions (SPEC R33). The actor defaults
to the client's `clientInfo.name`.

### HTTP and web (`buhin-web`)

`POST /api/v1/ops/<op>` with the input object as body, `GET /api/v1/ops`. The web
view is server-rendered HTML that calls operations through `Buhin::run`. Attachment
upload stages the file under `tmp/` and calls `attachment_add` with that path.
Loopback bind by default; requests with a foreign `Host` or cross-site `Origin`
are rejected; any other bind address requires a token.

## 8. Testing strategy

| Level | Where | What |
|---|---|---|
| Unit | next to the code | Parsers, normalization, costing, format reader: table and property tests |
| Operation | `buhin-core/tests/` | Each operation against a `TestHome`, including every error code it can return |
| Threads | `buhin-core/tests/concurrency.rs` | Many `Buhin` handles on one home |
| Processes | `buhin-cli/tests/` | Many `buhin batch` processes on one home, using the real binary |
| Protocol | `buhin-cli/tests/mcp.rs` | JSON-RPC conversation against `buhin mcp` |

Concurrency cases that must exist: cold start of an empty home by N processes;
racing `stock_remove` to zero (no negative, no lost update); the same
idempotency key sent in parallel (one effect); parallel `part_create` with the
same MPN (exactly one wins, the rest get `conflict`); parallel `part_update` with
the same `expected_revision` (exactly one wins); parallel `attachment_add` of the
same file; parallel `package_import` of the same package; parallel
`bom_allocate` of two projects that compete for the same stock. Every such test
ends with `testkit::assert_store_consistent` (what `store_check` verifies).

## 9. Decisions

| Decision | Why |
|---|---|
| SQLite in WAL mode | Multi-process safety, transactions and constraints with no server |
| Synchronous core | The store is synchronous; async belongs to the web crate only |
| Hand-written MCP stdio loop | Tools are generated from the registry at runtime; the protocol surface needed is five methods. Revisit if resources, prompts or HTTP transport are needed |
| Server-rendered web view | One binary, no JS build step, types shared with the core |
| No FX conversion | Rates are outside the store; totals per currency are exact |
| Archive instead of delete | The ledger must stay attributable |

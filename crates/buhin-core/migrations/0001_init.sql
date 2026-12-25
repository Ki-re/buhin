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

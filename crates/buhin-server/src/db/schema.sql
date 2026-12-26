PRAGMA application_id = 0x42554853;  -- 'BUHS'

CREATE TABLE accounts (
  id         INTEGER PRIMARY KEY,
  name       TEXT NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
  created_at TEXT NOT NULL,
  removed_at TEXT
) STRICT;
CREATE TRIGGER accounts_no_delete BEFORE DELETE ON accounts
BEGIN SELECT RAISE(ABORT, 'accounts are marked as removed, not deleted'); END;

CREATE TABLE tokens (
  id          INTEGER PRIMARY KEY,
  account_id  INTEGER NOT NULL REFERENCES accounts (id),
  secret_hash TEXT NOT NULL CHECK (length(secret_hash) = 64),
  scope       TEXT NOT NULL CHECK (scope IN ('read', 'publish')),
  created_at  TEXT NOT NULL,
  revoked_at  TEXT
) STRICT;
CREATE INDEX tokens_account ON tokens (account_id);
CREATE TRIGGER tokens_no_delete BEFORE DELETE ON tokens
BEGIN SELECT RAISE(ABORT, 'tokens are revoked, not deleted'); END;

-- seq is the order of publication. A withdrawn package keeps its row, without its texts.
CREATE TABLE packages (
  seq          INTEGER PRIMARY KEY,
  digest       TEXT NOT NULL UNIQUE CHECK (length(digest) = 64),
  account_id   INTEGER NOT NULL REFERENCES accounts (id),
  size         INTEGER NOT NULL CHECK (size > 0),            -- bytes of the file
  manifest_size INTEGER NOT NULL CHECK (manifest_size > 0),   -- of manifest.json, unpacked
  part_count   INTEGER NOT NULL CHECK (part_count >= 0),
  name         TEXT NOT NULL,
  description  TEXT NOT NULL,
  author       TEXT NOT NULL,
  generator    TEXT NOT NULL,
  created_at   TEXT NOT NULL,   -- from the manifest: a claim of the publisher
  published_at TEXT NOT NULL,
  withdrawn_at TEXT,
  withdrawn_by TEXT CHECK (withdrawn_by IN ('publisher', 'operator')),
  UNIQUE (seq, account_id),
  CHECK ((withdrawn_at IS NULL) = (withdrawn_by IS NULL)),
  CHECK (withdrawn_at IS NULL OR name || description || author || generator = '')
) STRICT;
CREATE INDEX packages_account ON packages (account_id, seq);
CREATE TRIGGER packages_no_delete BEFORE DELETE ON packages
BEGIN SELECT RAISE(ABORT, 'packages are withdrawn, not deleted'); END;

-- The parts of visible packages only.
CREATE TABLE parts (
  seq         INTEGER PRIMARY KEY,
  package_seq INTEGER NOT NULL,
  account_id  INTEGER NOT NULL,
  part_id     TEXT NOT NULL,
  category    TEXT NOT NULL,
  mfr_key     TEXT NOT NULL DEFAULT '',
  mpn_key     TEXT CHECK (mpn_key <> ''),
  tag_keys    TEXT NOT NULL CHECK (json_valid(tag_keys)),   -- name_key of each tag
  summary     TEXT NOT NULL CHECK (json_valid(summary)),    -- PartSummary
  UNIQUE (package_seq, part_id),
  FOREIGN KEY (package_seq, account_id) REFERENCES packages (seq, account_id)
) STRICT;
CREATE UNIQUE INDEX parts_versions ON parts (account_id, part_id, package_seq);
CREATE INDEX parts_mpn_key ON parts (mpn_key) WHERE mpn_key IS NOT NULL;
CREATE INDEX parts_category ON parts (category);

CREATE TABLE part_params (
  part_seq INTEGER NOT NULL REFERENCES parts (seq),
  key      TEXT NOT NULL,
  text     TEXT NOT NULL,
  num      REAL,
  PRIMARY KEY (part_seq, key)
) STRICT, WITHOUT ROWID;
CREATE INDEX part_params_key_num ON part_params (key, num);

-- rowid = parts.seq
CREATE VIRTUAL TABLE parts_fts USING fts5 (body, tokenize = 'trigram');

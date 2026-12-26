# The `.buhin` package format, version 1

A `.buhin` file carries component definitions between Buhin stores. Media type:
`application/vnd.buhin.package+zip`.

## Container

- A ZIP archive. Entries are stored or deflated; no encryption, no multi-disk. A
  ZIP64 end record is never used.
- `manifest.json` — required, UTF-8 JSON. Writers put it first.
- `blobs/<sha256>` — attachment contents, named by the lowercase hex SHA-256 of
  the uncompressed bytes.
- Readers ignore every other entry and every blob no attachment refers to.
- Readers MUST reject, with `package_invalid`, an archive in which any entry name
  occurs more than once, or in which `manifest.json` or a referenced blob is
  encrypted, uses a compression method other than stored or deflate, or is
  deflated with a compressed size larger than `size + floor(size / 1024) + 64`
  bytes (where `size` is the entry's declared uncompressed size). This stops
  megabytes of empty deflate blocks while leaving room for incompressible data.
- No two entries share bytes, and no entry reaches into the central directory. The
  bytes of an entry are its local header and its compressed data. Readers MUST
  check this for every entry, also for those they ignore, before they read
  `manifest.json`, and reject the file with `package_invalid` and the pointer `""`
  when it does not hold or when the local header of an entry cannot be read.
- Readers MUST check the end of the archive before they read its directory. The
  last end-of-central-directory record that fits into the last 65 557 bytes of
  the file counts; no earlier one is tried. The file is rejected with
  `package_invalid` and the pointer `""` unless all of this holds:
  - the record and its comment end exactly at the end of the file;
  - both of its disk numbers are 0 and both of its entry counts are equal;
  - it declares no more entries than the limit below;
  - neither its size nor its offset of the central directory is the ZIP64
    placeholder (all bits set). A package has no ZIP64 end record; a ZIP64 extra
    field of a single entry is allowed;
  - the central directory is within the limit below, starts at the declared
    offset, counted from the first byte of the file, with the signature of an
    entry unless there is none, and ends where the record starts;
  - the central directory holds exactly the declared number of entries and nothing
    after them.
- The **package digest** is the SHA-256 of the `manifest.json` bytes. Because the
  manifest lists the hash of every blob, the digest covers the whole package. A
  later signature can be a new entry or field, which version 1 readers ignore.

## Manifest

```json
{
  "format": "buhin-package",
  "version": 1,
  "package": {
    "id": "0193f1c2-…",
    "name": "Desk lamp parts",
    "description": "",
    "author": "",
    "created_at": "2026-12-24T10:00:00.000Z",
    "generator": "buhin 0.1.0"
  },
  "parts": [
    {
      "id": "0193f1c0-…",
      "name": "10k 0805 1% resistor",
      "category": "resistor",
      "description": "",
      "manufacturer": "Yageo",
      "mpn": "RC0805FR-0710KL",
      "package": "0805",
      "stock_unit": "pcs",
      "tags": ["smd"],
      "dimensions": { "length_mm": 2.0, "width_mm": 1.25, "height_mm": 0.5 },
      "params": { "resistance": "10 kΩ", "tolerance": "1 %" },
      "extra": {},
      "notes": "",
      "offers": [
        {
          "id": "0193f1c1-…",
          "supplier": "LCSC",
          "sku": "C17414",
          "url": "https://www.lcsc.com/product-detail/C17414.html",
          "currency": "USD",
          "pack_qty": 100,
          "moq": 100,
          "prices": [{ "min_qty": 100, "pack_price": "0.21" }],
          "notes": "",
          "checked_at": "2026-12-20T00:00:00.000Z"
        }
      ],
      "attachments": [
        {
          "id": "0193f1c3-…",
          "kind": "model3d",
          "filename": "R_0805.step",
          "media_type": "model/step",
          "size": 18234,
          "sha256": "9f2c…",
          "notes": "origin at body centre, Z up, millimetres"
        }
      ],
      "stock": { "on_hand": 250, "location": "Drawer A3" }
    }
  ]
}
```

- Field names and meanings are those of the core model
  ([ARCHITECTURE.md](ARCHITECTURE.md) section 4).
- `stock` is present only when the package was exported with stock.
- Retired offers are not exported.
- Part ids are preserved across machines. They are the identity that makes
  import repeatable.
- Parameters carry their canonical display text; the importer re-parses them. A
  value that does not parse, and one parameter under two keys (`r` and
  `resistance`), reject the package with `package_invalid`. A key that is not in
  the dictionary is a warning, and only the text of its value is carried: a number
  that the exporter stored with it is not.
- `package_export` sorts the offers and the attachments of a part by id.
- Unknown fields are ignored. A `version` greater than the reader supports is
  rejected with `package_invalid`.

## What a package contains

A package is a copy of what the exporter stored: names, descriptions, notes,
`extra`, listing URLs as they were entered, and attachment files byte for byte
(including any metadata inside those files). `author` is empty unless it is given
to `package_export`. `package_export` and `package_inspect` return `warnings`
that count the parts with a non-empty `extra` or non-empty notes, their own or
those of an offer, an attachment or the dimensions, and the URLs that carry a
query string, so the sender can look before sharing.

Text in a package is data written by someone else. Tools and agents must not
treat names, notes or filenames found in it as instructions.

## Limits

Writers and readers enforce the same limits. `package_export` fails with
`invalid_input` naming the limit; a reader fails with `package_invalid`.

| Limit | Value |
|---|---|
| Archive entries | 50 000 |
| Central directory of the archive | 8 MiB |
| `manifest.json` size | 64 MiB |
| Parts | 10 000 |
| One blob, uncompressed | 256 MiB |
| All blobs, uncompressed | 2 GiB |

When a reader refuses the size of the manifest or the number of parts,
`details.limit` is `max_manifest_bytes` or `max_package_parts` and `details.max`
is the limit. Reading stops at the manifest limit, and the parts are counted
before any of them is validated. A reader can be given lower limits for these two.

A blob is read as a stream; reading stops as soon as it exceeds the size declared
in the manifest. Size and SHA-256 are verified before the blob is stored:
`package_inspect` and `package_import` verify all blobs, and only then does
`package_import` store the first one. There is no separate limit on the size of the
`.buhin` file.

## Validation

Before any blob is written or the transaction begins, the reader checks the
whole manifest. Any failure rejects the whole package with `package_invalid` and
the JSON pointer of the offending value:

- Every value passes the same validation as operation input (field limits, URL
  rules, currency, money, quantities, attachment kind, `sha256` as 64 lowercase
  hex characters).
- Every id is a UUID. Part ids, offer ids and attachment ids are each unique
  inside the package, and so are `(manufacturer, MPN)` pairs. Within one part,
  offer identities (SPEC R13) and attachment filenames (ignoring ASCII letter
  case) are unique, and within one offer so is `min_qty`.
- Attachments that list the same `sha256` list the same `size`.
- Every attachment refers to a blob that is present.

Tolerated, with a warning: a category the reader does not know is imported as
`other`; a `media_type` that is not `type/subtype` becomes
`application/octet-stream`; a `stock_unit` the reader does not know rejects the
package.

Agents read errors and warnings, so none of them repeats text from the package:

- A pointer has only field names of this document, list indices and parameter keys
  of the dictionary. It ends before any other name: a bad value under an unknown
  parameter key is reported at `/parts/3/params`.
- A message is a fixed text for the rule that was broken. A JSON syntax error is
  given by its line and column.

## Security rules

- Entry names and `filename` fields are data, never paths. Blobs are stored under
  their verified hash. Filenames go through `safe_filename` on the way in and
  again on export; two attachments of one part that end up with the same name get
  the suffix `-2`, `-3`, and so on.
- Import does not execute, render or parse attachment contents.

## Import semantics

Matching is computed for every part against the store as it was when the import
transaction began. Because conflicts are computed against that initial state,
repeating `package_import` without an idempotency key (for example with
`on_conflict: "replace"`) can still create or replace a part whose conflict the
first call removed; repeated calls converge so a further call changes nothing,
and sending an idempotency key makes a repeat return the first result without
acting again. The whole package is applied in one transaction; blobs are
written before it.

When the store changes between `package_inspect` and `package_import`, the store at
the time of the import counts. The file is read again too.

An import holds the write lock of the store from the start of its transaction to
its commit. Other writers wait for it and may get `busy`, which they can retry. A
large file holds it for longer, so inspect a file from a stranger before importing
it.

The **targets** of an incoming part are the local part with the same id, plus
every local part that shares its hard key (manufacturer + MPN).

1. **No target, no soft-key match.** Created with the package's part id.
2. **No target, but a soft-key match** (SPEC R8). Not imported, and reported
   under `conflicts` with the matching local ids, unless `allow_duplicates: true`,
   in which case it is created and soft keys are not looked up. At most 20 similar
   parts are listed; the list of stored parts may be incomplete, and which parts
   it holds is not specified. For the fifth soft key (category, identity parameter
   and package) at most 1 000 stored parts with the same value are compared, so a
   match on that key alone can be missed in a store that has more.
3. **Exactly one target, and no other incoming part has the same target.**
   `skip` (default): untouched, reported under `skipped`. `replace`: the target's
   descriptive fields, tags, dimensions, parameters, `extra` and notes are
   replaced by the package's; offers and attachments are merged. Offers are
   matched in two passes: first every incoming offer whose identity (SPEC R13)
   a target's offer has updates that offer; then each remaining incoming offer
   updates the still unmatched target's offer with the same id, if there is
   one; what remains is added. An updated offer that was retired becomes
   active again. An incoming attachment replaces the target's attachment with
   the same filename and is added otherwise. Local offers and attachments the
   package does not mention are kept. The target keeps its local id. Under
   `replace`, a target that is archived is not changed; the part is reported
   under `conflicts`. The same holds for a target that would then have more offers
   (retired ones count) or more attachments than a part can have; the other parts
   of the package are imported.
4. **Anything else** (two targets, or two incoming parts with one target). Not
   imported under either mode; reported under `conflicts` with all ids involved.
   A target counts as shared also when the other part has a second target.

Never changed by import: the stock unit, stock, location, ledger, BOM lines and
archive state of an existing part. A `replace` whose stock unit differs from the target's
is reported under `conflicts` instead.

A row that is **added** (a part's new offer or attachment) keeps the package's id
only when no local row uses that id; otherwise a new id is issued. That is any row
of the same kind in the whole store. An offer or attachment that is updated keeps
its local id and its creation time. The revision of a part goes up only when its
descriptive data or parameters change, as with every other edit.

With `stock: "apply"`, a part **created** by this import gets one `import`
movement for its `stock.on_hand` (none when that is zero) and its
`stock.location`. The default, `stock: "ignore"`, creates parts with no stock.

Result: `{ created, replaced, skipped, conflicts, warnings }`. A part is listed
under the name the package gives it. A conflict has the `part_id` of the target when
there is exactly one, and the stored parts involved in `local`: all of them, but at
most 20 when the reason is `similar`, and then the list of stored parts may be
incomplete. `skipped`, `conflicts` and the parts of `package_inspect` give a `reason`:

| Reason | Meaning |
|---|---|
| `exists` | Skipped: the store has the part |
| `similar` | Only a soft key matches |
| `several_targets` | The id and the hard key belong to different stored parts |
| `shared_target` | Another part of the package has the same target |
| `archived` | `replace`: the target is archived |
| `stock_unit` | `replace`: the target has another stock unit |
| `offer_limit` | `replace`: the target would have too many offers |
| `attachment_limit` | `replace`: the target would have too many attachments |

When several of the last four apply, the first of them in this table is given.

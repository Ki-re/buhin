# The `.buhin` package format, version 1

A `.buhin` file carries component definitions between Buhin stores. Media type:
`application/vnd.buhin.package+zip`.

## Container

- A ZIP archive (deflate or stored, no encryption, no multi-disk).
- `manifest.json` — required, UTF-8 JSON. Writers put it first.
- `blobs/<sha256>` — attachment contents, named by the lowercase hex SHA-256 of
  the uncompressed bytes.
- Readers ignore every other entry and every blob no attachment refers to.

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
          "prices": [{ "min_qty": 100, "unit_price": "0.0021" }],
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

- `stock` is present only when the package was exported with stock.
- Part and offer ids are preserved across machines. They are the identity that
  makes import idempotent.
- Parameters carry their canonical display text; the importer re-parses them.
- Unknown fields are ignored. A `version` greater than the reader supports is
  rejected with `package_invalid`.

## Reader limits

Readers MUST enforce these and fail with `package_invalid` when exceeded:

| Limit | Value |
|---|---|
| Archive entries | 10 000 |
| `manifest.json` size | 16 MiB |
| Parts | 50 000 |
| One blob, uncompressed | 256 MiB |
| All blobs, uncompressed | 2 GiB |

A blob is read as a stream; reading stops as soon as it exceeds the size declared
in the manifest. Size and SHA-256 are verified before anything is stored.

## Security rules

- Entry names and `filename` fields are data, never paths. Blobs are stored under
  their verified hash. Filenames are sanitized on the way in and again on export:
  base name only, no path separators, no control characters, no reserved device
  names, at most 120 characters.
- Import does not execute, render or parse attachment contents.

## Import semantics

For each part in the manifest, in one transaction for the whole package:

1. **Same id exists locally.** `skip` (default): untouched. `replace`: descriptive
   fields, parameters, offers and attachments are replaced by the package's.
   Stock, ledger, BOM lines and archive state are never touched.
2. **Different id, hard key clash** (same manufacturer + MPN, or same supplier +
   SKU on any offer). The local part is the same component. `skip`: untouched,
   reported under `conflicts` with both ids. `replace`: the local part is updated
   in place and keeps its local id.
3. **Soft key match** (same listing URL or name). Imported as a new part and
   reported under `warnings`.
4. **Otherwise.** Created with the package's id.

`stock` is applied only to parts created by this import, as one `import` movement
with idempotency key `import:<package id>:<part id>`.

Result: `{ created, replaced, skipped, conflicts, warnings }`.

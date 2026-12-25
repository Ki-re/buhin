<p align="center">
  <img src="assets/logo.svg" width="112" alt="Buhin logo">
</p>

<h1 align="center">Buhin</h1>

<p align="center">
  <b>部品</b> (<i>buhin</i>, "component") — an electronic component inventory that AI agents can read and write.
</p>

---

## Why

Agents that help with electronics projects forget what you own. You paste the
same product listing into the schematic agent, then into the BOM agent, then into
the 3D design tool, and next week you do it again.

Buhin is the shared memory. An agent that is handed a component stores it once:
specs, dimensions, prices, suppliers, stock and 3D model. Every other agent, in
every later session, finds it there.

## What it does

- **Parts with real structure.** Categories, typed parameters (`4k7`, `100nF`,
  `500mA` are parsed to SI values you can range-search), structured dimensions,
  tags, notes.
- **Several suppliers and prices per part**, with price breaks, pack sizes and
  listing links.
- **A stock ledger.** Every addition and subtraction is logged with a reason:
  purchased, used in a project, returned, broken, lost, recounted.
- **Projects and BOMs** with availability, shortages and costs per supplier,
  exported as CSV, Markdown or JSON.
- **Attachments.** 3D models (STEP, STL, 3MF, OpenSCAD or CadQuery source),
  datasheets, images, footprints, handed to tools as plain files.
- **Sharing.** Export parts to a single `.buhin` file and import it on another
  machine.
- **Safe with many agents at once.** Concurrent writers, retries and duplicate
  requests cannot corrupt the inventory or spend stock twice.

## How agents use it

The same operations are available three ways:

| Interface | Example |
|---|---|
| Command line | `buhin part_search mpn=7805` |
| MCP server | `buhin mcp` exposes one tool per operation |
| HTTP (v0.2) | `POST /api/v1/ops/part_search` from `buhin serve` |

Operations that read or write a local file (attachments and `.buhin` packages)
exist on the command line and the MCP server only; the web view will offer upload
and download instead.

`buhin ops` lists every operation and `buhin schema <op>` prints its input and
output schema.

## Quick start

Build it from source; the toolchain is pinned in `rust-toolchain.toml`:

```sh
cargo build --release
```

The binary is `target/release/buhin` (`buhin.exe` on Windows). Put it on your
`PATH`, then list the operations and read how agents are meant to use them:

```sh
buhin ops
buhin guide
```

Before you save a component, look whether it is there: by its part number first,
then by a few words:

```sh
buhin part_search mpn=7805
buhin part_search query="5 V regulator"
```

Nothing found, so save it with the stock you have. `buhin catalog_describe` lists the
categories, and `buhin schema part_create` all fields:

```sh
buhin part_create name="5 V regulator" category=regulator mpn=7805 package=TO-220 initial_stock=5 --idempotency-key regulator-1 --pretty
```

The result has the `id` of the new part. Use it in place of `<id>`:

```sh
buhin part_get part_id=<id> --pretty
buhin stock_add part_id=<id> quantity=10 reason=purchase --idempotency-key order-1
buhin stock_remove part_id=<id> quantity=1 reason=broken --idempotency-key broken-1
```

Plan a project with its bill of materials, and see what is available and what it
costs:

```sh
buhin project_create name="Desk lamp" slug=lamp
buhin bom_set_lines project=lamp lines='[{"part_id": "<id>", "quantity": 2, "refs": "U1, U2"}]'
buhin bom_get project=lamp --pretty
```

When you build it, take the parts from the stock. The bill of materials can be
saved as a file:

```sh
buhin bom_allocate project=lamp --idempotency-key lamp-build-1
buhin bom_export project=lamp format=csv --raw content --out lamp-bom.csv
```

Share the parts of the project as one file. On the other machine, look at what an
import would do, then import. Files from other people deserve the look. The path must
be absolute; the shell puts your home directory in the place of `$HOME`, in PowerShell
too:

```sh
buhin package_export project=lamp dest="$HOME/lamp.buhin"
buhin package_inspect path="$HOME/lamp.buhin" --pretty
buhin package_import path="$HOME/lamp.buhin"
```

PowerShell treats the quotes in a JSON value such as `lines` differently;
`buhin guide` says what to write there.

An idempotency key names one request. Repeating a call with the same key returns
the first result and changes nothing, so a retry is always safe; a new request
needs a new key.

To give an MCP client the same operations as tools, register a stdio server with
the command `buhin` (or the full path of the binary) and the single argument
`mcp`. It works on the same store as the command line, and any number of clients
can use it at the same time. Set `BUHIN_HOME` in the server's environment to use
another store.

For many calls at once, `buhin batch` reads JSON Lines from stdin and answers
each line.

## HTTP API

The web view and the HTTP API arrive with v0.2 as `buhin serve`, on
`127.0.0.1:7341`. The web view has a dashboard, the pages of parts (search with
filters, add and edit, stock changes, files and offers) and those of projects and their
BOM.

`GET /api/v1/ops` lists the operations with their input schemas, and a POST calls one:

```sh
curl http://127.0.0.1:7341/api/v1/ops/project_create \
  -H "Content-Type: application/json" -H "Idempotency-Key: lamp-1" \
  -d '{"name": "Desk lamp"}'
```

The answer is the JSON that the command line prints, or its error object with a status
of 400 or higher. `X-Buhin-Actor` names who makes the call.

What protects the inventory:

- It listens on this machine only, unless you choose another address, which needs an access token.
- A request for another host name, or sent by a page of another site, is refused.
- Scripts send the token as `Authorization: Bearer`; browsers log in once. It is never accepted in a URL.
- Operations that take a path of the local file system are not served.
- The server speaks plain HTTP. Beyond your own machine, put a TLS proxy in front of it.
- The server sets no time limit for request headers, for the body of an API call and for a download that nobody reads. If others can reach it, the proxy has to set these limits.

## How it works

A single Rust binary over a local SQLite store in `~/.buhin` (override with
`BUHIN_HOME`). Every capability is one *operation* in the core registry; the
command line, the MCP server and the HTTP API are generated from that registry,
so they never drift apart. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Status

In development. The plan and requirements are in [docs/SPEC.md](docs/SPEC.md).

| Milestone | Scope | State |
|---|---|---|
| v0.1 | Local store, CLI, MCP server, `.buhin` sharing, BOM export | in progress: the command line, `buhin batch` and the MCP server work with the operations below, `.buhin` packages included |
| v0.2 | Self-hosted web view and HTTP API | in progress: the HTTP server, its API and the pages of parts and projects exist as a library; `buhin serve` and the other pages follow |
| v0.3 | Server and marketplace for published components | planned |

These operations exist today:

| Group | Operations |
|---|---|
| Catalog | `catalog_describe` |
| Parts | `part_search`, `part_get`, `part_create`, `part_update`, `part_archive` |
| Suppliers and offers | `supplier_list`, `offer_set`, `offer_remove` |
| Attachments | `attachment_add`, `attachment_export`, `attachment_remove` |
| Stock | `stock_add`, `stock_remove`, `stock_set`, `stock_log` |
| Projects | `project_create`, `project_list`, `project_get`, `project_update` |
| Bill of materials | `bom_set_lines`, `bom_remove_lines`, `bom_get`, `bom_export`, `bom_allocate` |
| Sharing | `package_export`, `package_inspect`, `package_import` |
| Store | `store_info`, `store_check` |

## Documentation

- [Specification](docs/SPEC.md) — what Buhin does and the rules it follows
- [Architecture](docs/ARCHITECTURE.md) — primitives, schema, operations
- [`.buhin` format](docs/FORMAT.md) — the sharing file format
- [Registry server](docs/SERVER.md) — specification of the v0.3 marketplace
- [Design system](docs/DESIGN.md) — components and rules of the web view
- [Contributing](AGENTS.md) — rules for contributors and agents

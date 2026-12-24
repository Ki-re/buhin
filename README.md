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
| Command line | `buhin part_get part_id=<id>` |
| MCP server | `buhin mcp` exposes one tool per operation |
| HTTP (v0.2) | `POST /api/v1/ops/part_search` from `buhin serve` |

Operations that read or write a local file (attachments, `.buhin` packages)
exist on the command line and the MCP server only; the web view offers upload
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

Save a component with the stock you have. `buhin catalog_describe` lists the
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

## How it works

A single Rust binary over a local SQLite store in `~/.buhin` (override with
`BUHIN_HOME`). Every capability is one *operation* in the core registry; the
command line, the MCP server and the HTTP API are generated from that registry,
so they never drift apart. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Status

In development. The plan and requirements are in [docs/SPEC.md](docs/SPEC.md).

| Milestone | Scope | State |
|---|---|---|
| v0.1 | Local store, CLI, MCP server, `.buhin` sharing, BOM export | in progress: the store, the command line, `buhin batch` and the MCP server work; `buhin ops` lists the operations that exist so far |
| v0.2 | Self-hosted web view and HTTP API | planned |
| v0.3 | Server and marketplace for published components | planned |

## Documentation

- [Specification](docs/SPEC.md) — what Buhin does and the rules it follows
- [Architecture](docs/ARCHITECTURE.md) — primitives, schema, operations
- [`.buhin` format](docs/FORMAT.md) — the sharing file format
- [Registry server](docs/SERVER.md) — specification of the v0.3 marketplace
- [Design system](docs/DESIGN.md) — components and rules of the web view
- [Contributing](AGENTS.md) — rules for contributors and agents

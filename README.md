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
| Command line | `buhin part_search query=esp32 in_stock=true` |
| MCP server | `buhin mcp` exposes one tool per operation |
| HTTP (v0.2) | `POST /api/v1/ops/part_search` from `buhin serve` |

Operations that read or write a local file (attachments, `.buhin` packages)
exist on the command line and the MCP server only; the web view offers upload
and download instead.

`buhin ops` lists every operation and `buhin schema <op>` prints its input and
output schema.

## How it works

A single Rust binary over a local SQLite store in `~/.buhin` (override with
`BUHIN_HOME`). Every capability is one *operation* in the core registry; the
command line, the MCP server and the HTTP API are generated from that registry,
so they never drift apart. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Status

In development. The plan and requirements are in [docs/SPEC.md](docs/SPEC.md).

| Milestone | Scope | State |
|---|---|---|
| v0.1 | Local store, CLI, MCP server, `.buhin` sharing, BOM export | in progress |
| v0.2 | Self-hosted web view and HTTP API | planned |
| v0.3 | Server and marketplace for published components | planned |

## Documentation

- [Specification](docs/SPEC.md) — what Buhin does and the rules it follows
- [Architecture](docs/ARCHITECTURE.md) — primitives, schema, operations
- [`.buhin` format](docs/FORMAT.md) — the sharing file format
- [Registry server](docs/SERVER.md) — specification of the v0.3 marketplace
- [Design system](docs/DESIGN.md) — components and rules of the web view
- [Contributing](AGENTS.md) — rules for contributors and agents

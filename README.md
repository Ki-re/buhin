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

The inventory is one program: no database server, no web stack and no account. Stock stays right when
several agents write at once or repeat a call, and a 3D model comes back as a plain file that
the next tool can open.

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
- **Sharing and registries.** Export parts to a single `.buhin` file, or publish,
  search, and pull packages through a self-hosted `buhin-server` registry.
- **Safe with many agents at once.** Concurrent writers, retries and duplicate
  requests cannot corrupt the inventory or spend stock twice.

## How agents use it

The same operations are available three ways:

| Interface | Example |
|---|---|
| Command line | `buhin part_search mpn=7805` |
| MCP server | `buhin mcp` exposes one tool per operation |
| HTTP API | `buhin serve` exposes `POST /api/v1/ops/<op>` alongside the web view |

`buhin ops` lists every operation and `buhin schema <op>` prints its input and
output schema.

Most MCP clients take this entry in their configuration:

```json
{ "mcpServers": { "buhin": { "command": "buhin", "args": ["mcp"] } } }
```

If the client does not find `buhin`, write its full path.

## Quick start

Releases after v0.3.0 have binaries for Linux, Windows and macOS on the
[releases page](https://github.com/Ki-re/buhin/releases), with their checksums in
`SHA256SUMS`. Linux needs glibc 2.34 or later, so not Alpine. The binaries are not signed, so
Windows and macOS may ask before they run one. The licences of the libraries in them are in
`THIRD-PARTY-LICENSES.txt` in the archive (releases after v0.4.0).

To build from source, install Rust with [rustup](https://rustup.rs) and a C compiler; the
toolchain is pinned in `rust-toolchain.toml`:

```sh
cargo build --release
```

The binary is then `target/release/buhin` (`buhin.exe` on Windows).

Put the binary on your `PATH`, then list the operations and read how agents are meant to use them:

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

The result has the `id` of the new part. Use it in place of `<id>` to read the part, to
record what a supplier asks for it, and to change its stock:

```sh
buhin part_get part_id=<id> --pretty
buhin offer_set part_id=<id> supplier="Example Parts" sku=EX-7805 currency=EUR prices='[{"min_qty": 1, "pack_price": "0.45"}]'
buhin stock_add part_id=<id> quantity=10 reason=purchase --idempotency-key order-1
buhin stock_remove part_id=<id> quantity=1 reason=broken --idempotency-key broken-1
```

Keep its files with it. The file is copied into the store, and the result has the `id` of
the attachment, with which any agent gets the file back. A path must be absolute; the
shell puts your home directory in the place of `$HOME`, in PowerShell too:

```sh
buhin attachment_add part_id=<id> kind=model3d path="$HOME/7805.step"
buhin attachment_export attachment_id=<attachment-id> dest="$HOME/7805-copy.step"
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

Share the parts of the project as one file:

```sh
buhin package_export project=lamp dest="$HOME/lamp.buhin"
```

On the other machine, look at what an import would do, then import. Files from other
people deserve the look. To try it on one machine, import into a second store: `--home`
selects it for one call, as the variable `BUHIN_HOME` does for all:

```sh
buhin package_inspect path="$HOME/lamp.buhin" --home "$HOME/buhin-second" --pretty
buhin package_import path="$HOME/lamp.buhin" --home "$HOME/buhin-second"
```

PowerShell treats the quotes in a JSON value such as `lines` or `prices` differently;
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

## Web view and HTTP API

Start the self-hosted web view and HTTP API on `http://127.0.0.1:7341`:

```sh
buhin serve
```

Binding to loopback (`127.0.0.1` or `[::1]`) needs no token unless you pass one.
To listen on another address behind a TLS proxy, pass `--public-origin`; a token
is read from `--token` or `BUHIN_TOKEN`, or generated and printed on start:

```sh
buhin serve --bind 0.0.0.0:7341 --public-origin https://buhin.example.com
```

Over HTTP, `GET /api/v1/ops` lists the served operations and
`POST /api/v1/ops/<op>` calls one with a JSON object body (pass `Idempotency-Key`
and `Authorization: Bearer <token>` headers when required). Operations that take
local filesystem paths are kept off HTTP; the web view provides file upload and
download instead. Full details are in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), section 7.

## One inventory on several computers

One computer has the inventory and runs `buhin serve`. On the others, the command line,
`buhin batch` and `buhin mcp` use it instead of an inventory of their own. Both sides
need v0.4.0 or later. [docs/REMOTE.md](docs/REMOTE.md) has every step, with Docker, a proxy, and
how to move the inventory you have.

On the computer with the inventory, serve it behind a proxy that has a TLS certificate and
passes the `Host` header on. The proxy must accept request bodies of 300 MiB, for files; some
accept only 1 MiB unless you raise the limit. Give `buhin serve` a token of at least 32
characters, such as the output of `openssl rand -hex 32`, in the variable `BUHIN_TOKEN`:

```sh
buhin serve --bind 0.0.0.0:7341 --public-origin https://buhin.example.com
```

On every other computer, set `BUHIN_URL` to that address and `BUHIN_TOKEN` to the same token.
For an MCP client, put both in the environment of the server:

```json
{ "mcpServers": { "buhin": {
  "command": "buhin", "args": ["mcp"],
  "env": { "BUHIN_URL": "https://buhin.example.com", "BUHIN_TOKEN": "<token>" }
} } }
```

Calls then work as before, and none of them opens or creates an inventory on the computer itself.
If the server cannot be used, the call fails. `--home` selects a local inventory for one call.
Paths are those of the computer that makes the call: its files are sent, at most 256 MiB each, and
exports are written there.

`registry_*` operations are not available this way, because registries and their tokens belong to the
computer with the inventory.

## Building without the web server

To build the CLI and MCP binary without the web server (cargo feature `web`, on
by default):

```sh
cargo build --release --no-default-features
```

## Registry server and marketplace

`buhin-server` is a self-hosted registry server for sharing `.buhin` packages across
machines or teams:

```sh
cargo build --release --locked -p buhin-server
buhin-server account add alice
buhin-server token add alice --scope publish
buhin-server serve --bind 127.0.0.1:8780
```

Write the registry to a file, here `registry.json`, so that the token stays out of shell
history and agent transcripts:

```json
{ "name": "workshop", "base_url": "http://127.0.0.1:8780", "token": "<token>", "default": true }
```

Configure it, delete the file, then push, search, and pull:

```sh
buhin registry_set --json-file registry.json
buhin registry_push all=true name="Starter passives" acknowledge_warnings=true
buhin registry_search query="10k"
buhin registry_pull digest=<digest>
```

`registry_*` operations are available from the CLI and MCP server and are never exposed
over the local `buhin serve` HTTP API. See [docs/OPERATOR.md](docs/OPERATOR.md) for TLS
reverse-proxy setup, Docker deployment, backups, and upgrades, and
[docs/SERVER.md](docs/SERVER.md) for the full specification.

## Back up your inventory

Everything is in one directory, `~/.buhin` or what `BUHIN_HOME` names. Stop everything that
uses it, agents and `buhin serve` included, then copy the whole directory.

To restore it, stop everything again and move the present directory away. Then put the copy in
its place and run `buhin store_check`. Never copy over a directory that exists: changes left in
its `buhin.db-wal` would be applied to the restored inventory, and no check would notice.

Do not copy only `buhin.db`: recent changes can be in the files next to it, and attachments are
in `blobs/`. The copy also has the tokens of your registries, so keep it private.

## How it works

A single Rust binary over a local SQLite store in `~/.buhin` (override with
`BUHIN_HOME`). Every capability is one *operation* in the core registry; the
command line, the MCP server and the HTTP API are generated from that registry so
they never drift apart. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Status

`v0.4.0` is released. Further work is tracked in [docs/SPEC.md](docs/SPEC.md)
and GitHub issues.

| Milestone | Scope | State |
|---|---|---|
| v0.1 | Local store, CLI, MCP server, `.buhin` sharing, BOM export | released (v0.1.0): local store, CLI, `buhin batch`, MCP server, BOM export and `.buhin` packages |
| v0.2 | Self-hosted web view and HTTP API | released (v0.2.0): self-hosted web view, HTTP API and `buhin serve` |
| v0.3 | Server and marketplace for published components | released (v0.3.0): `buhin-server` registry server, client `registry_*` operations, Dockerfile, and operator guide |
| v0.4 | Remote store: one inventory for several computers | released (v0.4.0): the command line and MCP use the store of a `buhin serve`, with files; `registry_*` stays on the machine that has the store |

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
| Registries | `registry_list`, `registry_set`, `registry_remove`, `registry_search`, `registry_pull`, `registry_push` |
| Store | `store_info`, `store_check` |

## Documentation

- [Specification](docs/SPEC.md) — what Buhin does and the rules it follows
- [Architecture](docs/ARCHITECTURE.md) — primitives, schema, operations
- [`.buhin` format](docs/FORMAT.md) — the sharing file format
- [Registry server](docs/SERVER.md) — specification of the v0.3 marketplace
- [Remote inventory](docs/REMOTE.md) — running `buhin serve` on a server and moving your inventory to it
- [Operator guide](docs/OPERATOR.md) — deploying, securing, backing up, and upgrading `buhin-server`
- [Design system](docs/DESIGN.md) — components and rules of the web view
- [Contributing](CONTRIBUTING.md) — how to set up, find a task and send a change
- [Rules](AGENTS.md) — architecture, engineering and review rules for people and agents

## License

[MIT](LICENSE). Buhin is built with the help of coding agents.

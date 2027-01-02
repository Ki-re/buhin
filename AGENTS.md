# Working on Buhin

Rules for every contributor, human or agent. Read `docs/SPEC.md` (what) and
`docs/ARCHITECTURE.md` (how) before changing code.

## Setup

Rust is pinned by `rust-toolchain.toml`. If `cargo` is not on your `PATH`:

```sh
export PATH="$HOME/.cargo/bin:$PATH"            # bash
```
```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"   # PowerShell
```

If your task brief gives you a `CARGO_TARGET_DIR`, export it in every command that
runs cargo. Do not build into a `target/` directory of your own.

## Checks (all must pass before you push)

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

## Architecture rules

1. **Build on the primitives.** `docs/ARCHITECTURE.md` section 4 lists them. Use
   them; do not re-implement them, wrap them in a parallel abstraction, or bypass
   them. Many of them come from [Dodai](https://github.com/Ki-re/dodai), the engine that
   Buhin shares with other products: use it directly, and fix its defects there.
2. **A feature is an operation.** New behaviour is a new `Op` in
   `crates/buhin-core/src/ops/<group>.rs`. The CLI, MCP server and HTTP API pick
   it up from the registry. Transports contain no business rules.
3. **SQL lives in `buhin-core` only**, and in `crates/buhin-server/src/db/` for
   the registry server's own database only. Other crates call `Buhin::call` or
   `Buhin::run`.
4. **You do not change the schema, add a migration, add a crate dependency
   outside the approved list, add an error code, or change a primitive.** If you
   need one of these, file a primitive request (below).
5. **Stock changes go through `store::ledger::post`.** Nothing else writes
   `stock_movements` or `parts.on_hand`.
6. **Keys are computed in `normalize.rs`.** No ad-hoc lowercasing or trimming
   elsewhere.
7. **Operations are deterministic.** Take time, ids and actor from `Tx`. A write
   operation does no slow I/O inside `run`; it uses `prepare` (which also holds
   network I/O for reads and writes). Exception: `registry_set` and
   `registry_remove` atomically update `registries.json` inside `run` under the
   store's write lock. A read operation may write its output file inside `run`.
8. **Every operation declares `PATHS`.** A server never opens
   a path that came over HTTP: an operation that takes one is served only with a file
   of the server that stands for it; paths are absolute and never built from stored text
   except through `normalize::safe_filename`.
9. **Shared shapes come from `model.rs`**, limits from `validate.rs`. Do not
   define a second part, offer or summary type.
10. **Never `INSERT OR REPLACE`.** Check, then insert or update, and map conflicts
    to error codes; a raw SQLite constraint error reaching a caller is a bug.
11. Tests use a temporary home (`testkit::TestHome`), never the default store, and
    end with `testkit::assert_store_consistent`.

## Primitive requests

When the primitives cannot express what your task needs:

1. Stop that part of the work. Do not implement a workaround.
2. Open an issue with the `primitive-request` label, using the template: the
   need, why the existing primitives are not enough, the smallest API that would
   solve it, alternatives considered.
3. Continue with work that does not depend on it, and say in your report that
   you are blocked on the issue.

The lead accepts, changes or rejects the request on the issue. A small accepted
primitive (a dependency line, a visibility change, a limit rule of a few lines)
may be implemented in the pull request that needs it, with the request named in
the description. A larger one gets its own pull request. In both cases it is
reviewed by someone who did not write it and did not request it.

## Engineering rules

- Solve the task with the least code that is correct. No speculative options,
  layers or configuration (YAGNI). One implementation per concept (DRY): search
  the codebase before writing a helper.
- Small modules with one reason to change. Depend on the public API of a module,
  not its internals.
- No `unsafe`. No `unwrap`, `expect`, `panic!`, `todo!` or indexing that can panic
  outside tests. Errors are `buhin_core::Error` with the right code and a hint.
- Validate at the boundary (operation input, files, HTTP), trust inside.
- Every behaviour has a test that fails without it. Every error code an operation
  can return is exercised. Concurrency-sensitive code has a concurrent test.
- Public items have a one-line doc comment. Comments explain why, not what.
- Text that agents read (operation descriptions, hints, guide) is plain, specific
  and tells the reader what to do next.

## Git workflow

- `main` holds releases. `develop` is the integration branch. Work happens on
  `feature/<slug>`, `fix/<slug>`, `docs/<slug>` or `chore/<slug>` cut from
  `develop`, and returns through a pull request into `develop`.
- GitHub enforces part of this: `develop` and `main` change only through a pull
  request whose `ci` check is green, and nobody can force-push to them, delete them,
  or move a `v*` tag.
- Releases: `release/<version>` from `develop`, merged into `main` with a merge
  commit, tagged `v<version>`, then merged back into `develop`.
- Commits follow Conventional Commits (`feat(core): …`, `fix(cli): …`,
  `test: …`, `docs: …`). One logical change per commit. Imperative subject under
  72 characters; the body says why.
- Pull requests are small enough to review in one sitting, fill in the template,
  and are squash-merged once CI is green and the review verdict is `APPROVE`.
- **No AI attribution anywhere**: no `Co-authored-by` trailers, no "generated
  with" lines, no tool or model names in commits, PRs, issues, comments or docs.
  The general statement in `README.md` and `CONTRIBUTING.md` that coding agents help
  build Buhin is the one exception.
- **No secrets or private data**: no tokens, keys, real names, e-mail addresses,
  home-directory paths or machine names in the repository, in tests, in fixtures
  or in PR text. Use `example.com`, `~/.buhin` and invented data.

## Review protocol

Every PR is reviewed by someone who did not write it. The reviewer checks out the
branch, runs the checks, and posts one review comment:

```
gh pr review <number> --comment --body-file <file>
```

The comment ends with a line that is exactly `Verdict: APPROVE` or
`Verdict: REQUEST CHANGES`. Findings are listed as `blocking` or `nit`, each with
`file:line` and a concrete failure or fix. A reviewer verifies:

1. The change does what the task and the spec say, and nothing else.
2. Architecture rules 1–11 hold. Any new primitive, table, dependency or error
   code has an accepted primitive request.
3. Tests exist, fail without the change, and cover errors and concurrency where
   relevant.
4. Inputs are validated; paths, archives and HTTP input are treated as hostile.
5. The diff contains no attribution, secrets or private data.
6. For web UI changes: only components from `crates/buhin-web/src/ui/` and tokens
   from `docs/DESIGN.md` are used; the page works with the keyboard alone.

The author answers every blocking finding with a fix or a reasoned reply, then
asks for a re-review. Disagreements go to the lead.

## Definition of done

Checks pass locally and in CI; the review verdict is `APPROVE`; `README.md` and
`docs/` describe the behaviour that now exists; no TODOs left behind without an
issue.

# Contributing to Buhin

Thank you for helping. Small fixes, bug reports and documentation are as welcome as
features.

## Find something to do

- Issues labelled [`good first issue`](https://github.com/Ki-re/buhin/labels/good%20first%20issue)
  need no knowledge of the whole codebase. Comment on one before you start, so that nobody
  does the same work.
- For a new feature, open an issue first. A feature that does not fit
  [the specification](docs/SPEC.md) is easier to discuss than to rewrite.

## Set up

Install Rust with [rustup](https://rustup.rs); the version is pinned in
`rust-toolchain.toml`. You also need a C compiler, because SQLite is built from source.

```sh
git clone https://github.com/Ki-re/buhin
cd buhin
cargo test --workspace --all-features
```

Tests use temporary stores. To try your build without touching your own inventory, pass
`--home <dir>`.

## Send a change

1. Fork the repository and branch from `develop`, not `main`.
2. Make one logical change, with a test that fails without it.
3. Run the three checks listed in [AGENTS.md](AGENTS.md#checks-all-must-pass-before-you-push).
4. Open a pull request into `develop` and fill in the template.

CI runs the checks on Linux and Windows and must pass before a merge. For a contributor from
outside the project it starts after a maintainer approved the run.

[AGENTS.md](AGENTS.md) has the full rules for people and agents: architecture, commits and
review. The most important one: a new capability is an *operation* in `buhin-core`, and the
command line, MCP server and HTTP API pick it up from there.

## Working with coding agents

Buhin is built with the help of coding agents, and you may use them too. You are responsible
for what you send: read it, run it, and be able to explain it in the review.

## Security and conduct

Report a vulnerability as [SECURITY.md](SECURITY.md) says, never in a public issue. Everybody
who takes part follows the [code of conduct](CODE_OF_CONDUCT.md).

Contributions are licensed under the [MIT license](LICENSE) of the project.

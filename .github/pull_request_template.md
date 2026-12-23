## What

<!-- One or two sentences: the behaviour this adds or changes. -->

## Why

<!-- The requirement (SPEC R-number) or issue this serves. -->

## How it was verified

<!-- Commands run and what they showed. New tests and what they prove. -->

## Checklist

- [ ] `cargo fmt`, `cargo clippy -D warnings`, `cargo test` pass locally
- [ ] Built on the primitives in `docs/ARCHITECTURE.md`; no schema, dependency, error-code or primitive change without an accepted primitive request
- [ ] Tests fail without this change; error paths and concurrency covered where relevant
- [ ] Docs and README updated for behaviour that now exists
- [ ] No attribution lines, secrets or private data

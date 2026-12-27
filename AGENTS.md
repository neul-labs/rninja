# AGENTS.md

Guidance for coding agents (and humans) working on rninja, a Ninja-compatible build tool with build caching, written in Rust.

## Commands

These mirror `.github/workflows/ci.yml`. Run all of them before opening a PR.

```sh
cargo fmt --check --all                                   # format check (fix with: cargo fmt --all)
cargo clippy --all-features --all-targets -- -D warnings  # lint; warnings are errors
cargo build --all-features
cargo test --all-features --all-targets                   # unit tests
cargo test --all-features --doc                           # doc tests
```

Shell-based integration and generator tests (CMake, Meson, GN) live in `tests/` and need those tools installed: `tests/run_all_tests.sh`. They are not part of CI.

Docs site (MkDocs): `pip install -r documentation/requirements.txt && mkdocs serve -f documentation/mkdocs.yml`.

## Layout

- `src/main.rs`: the `rninja` binary (build mode and `-t` subtools)
- `src/bin/rninja-cached.rs`, `src/bin/rninja-daemon.rs`: remote cache server and local daemon binaries
- `src/cli.rs`: command-line flags (kept compatible with `ninja`)
- `src/parser/`: `build.ninja` lexer and parser
- `src/graph/`: dependency graph
- `src/executor/`: scheduling and running commands, depfile handling
- `src/cache/`: local cache (sled index + blobs) and `cache/remote/` client
- `src/daemon/`: daemon server, protocol and file watcher
- `src/admin/`: `-t cache-stats`, `-t cache-gc`, `-t cache-health`
- `src/output.rs`: human and JSON output
- `src/buildlog.rs`: `.ninja_log` compatibility
- `docs/`: design notes; `documentation/`: the user docs site
- `packages/npm`, `packages/pypi`: installer wrappers published by the release workflow

## Conventions

- rninja is a drop-in for Ninja: flags, `-t` tool names and user-facing messages such as `ninja: no work to do.` should match Ninja unless there is a documented reason.
- `--json` (alias `--machine`) prints one JSON object per line on stdout. Event types are the `JsonEvent` enum in `src/output.rs` (tagged with `"type"`, snake_case). Add new events there rather than printing ad-hoc JSON.
- The process exits non-zero on any build or tool failure.
- Cache behaviour is configured through `RNINJA_CACHE_*` environment variables (`src/cache/config.rs`). Tests must use a temporary directory via `RNINJA_CACHE_DIR` or `tempfile`, never the user's real cache.
- Add unit tests next to the code in a `#[cfg(test)] mod tests` block.

## Do not touch

- Benchmark figures and performance claims in `README.md` and `BENCHMARK.md`, and `benchmarks/results.json`, unless the change comes with a reproducible benchmark run.
- `.github/workflows/release.yml`, version numbers in `Cargo.toml`, and `packages/` publishing metadata: releases are handled by the maintainers.
- `LICENSE`.

## Picking work

- Open work is on the roadmap board: https://github.com/orgs/neul-labs/projects/1
- Issues labelled `agent-ready` name the files involved and have "Done when" criteria. Start there.
- Comment on the issue to claim it, keep the PR to one issue, and say in the PR that an agent helped.
- See `CONTRIBUTING.md` for the PR flow.


CI runs the CMake generator compatibility test (`cmake-generator` job in `.github/workflows/ci.yml`, running `tests/generators/cmake_test.sh`).

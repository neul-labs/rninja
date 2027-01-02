---
title: Changelog
description: Version history and release notes
---

# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The canonical changelog lives in
[`CHANGELOG.md`](https://github.com/neul-labs/rninja/blob/main/CHANGELOG.md)
at the repository root - this page mirrors it for navigability.

## [Unreleased]

### Added
- `rninja-cached` reads server tokens from a file with `--tokens-file` / `RNINJA_SERVER_TOKENS_FILE` ([#29](https://github.com/neul-labs/rninja/pull/29)).
- Daemon status reports persisted cache usage ([#32](https://github.com/neul-labs/rninja/pull/32)).
- `rninja -t cache-gc` prints a summary and honours `--json` ([#12](https://github.com/neul-labs/rninja/pull/12)).
- In `--json` mode, fatal errors are emitted as a JSON error event ([#13](https://github.com/neul-labs/rninja/pull/13)).

### Changed
- `-w` takes Ninja's warning flags (`dupbuild=err`, `phonycycle=err`, `list`, ...) instead of a log file path ([#31](https://github.com/neul-labs/rninja/pull/31)).
- `-d` can be repeated, `-d list` is implemented, and unknown debug modes are rejected ([#19](https://github.com/neul-labs/rninja/pull/19)).

### Fixed
- `-t clean` no longer deletes generator outputs such as `build.ninja` (use `-g`) or `.ninja_log` and `.ninja_deps`, and prints Ninja's `Cleaning... N files.`.
- Dependent commands wait for rebuilt inputs before they are scheduled; order-only inputs no longer trigger rebuilds ([#38](https://github.com/neul-labs/rninja/pull/38)).
- Escaped Ninja paths are parsed correctly and Windows command quoting is preserved, fixing CMake-generated Windows builds ([#34](https://github.com/neul-labs/rninja/pull/34)).

## [0.1.3] - 2026-05-10

### Fixed

- **npm OIDC publishing**: switched to Node 24.x (npm >= 11.5.1) for native OIDC trusted publishing support.
- **Homebrew formula update**: fixed SHA256 substitution regex in release workflow.
- **Release workflow**: removed invalid `--access public` flag for unscoped npm package.

## [0.1.2] - 2026-05-07

### Fixed

- **CI formatting check**: ran `cargo fmt --all` to fix formatting across the entire codebase.
- **CI doc warnings**: fixed bare URL rustdoc warning in `src/trace.rs`.
- **README badges**: added npm, PyPI, and CI badges.

## [0.1.1] - 2026-05-07

### Fixed

- **Cache restore now works**: cache hits actually restore output files from blob storage instead of being a no-op stub.
- **Environment variables in cache keys**: `CC`, `CXX`, `CFLAGS`, `LDFLAGS`, etc. are now included in action keys, preventing stale cache hits after compiler flag changes.
- **State machine enforcement** for `NodeState`, `SessionState`, `ConnectionState`, and `WatcherState` - invalid transitions are now rejected at compile time or logged at runtime.
- **Removed `panic!` in production path** in cache server handler.
- **`BuildLog::save` now resets the dirty flag** after successful writes.
- **Blocking NNG calls moved off the async runtime** via `tokio::task::spawn_blocking`.
- **Admin tools no longer `unwrap` JSON serialization**.
- **`handle_query` deduplication** in daemon server.

### Added

- **Homebrew formula** available via `brew tap neul-labs/tap`.
- **Pre-built binaries** for macOS (Intel & Apple Silicon) and Linux (x86_64 & aarch64).
- **NPM wrapper** for global installation via `npm install -g rninja-cli`.
- **PyPI wrapper** for installation via `pip install rninja-cli`.

## [0.1.0] - 2024-12-01

### Added

- Initial release of rninja
- Full Ninja build file compatibility
- Local build cache with BLAKE3 hashing
- Content-addressed blob storage using sled
- Remote cache support via nng transport
- Daemon mode for faster subsequent builds
- All standard ninja subtools (`clean`, `compdb`, `graph`, `deps`, `query`, etc.)
- Cache management tools (`cache-stats`, `cache-gc`, `cache-health`)
- Configuration via TOML files and environment variables
- Chrome trace output for build profiling
- JSON output mode for scripting and automation
- CMake, Meson, and GN generator compatibility

### Performance

- 23x faster no-op builds compared to ninja
- 2-5x faster warm incremental builds with caching
- 1.3-2x faster cold builds with improved parallelism

[Unreleased]: https://github.com/neul-labs/rninja/compare/v0.1.3...HEAD
[0.1.3]: https://github.com/neul-labs/rninja/releases/tag/v0.1.3
[0.1.2]: https://github.com/neul-labs/rninja/releases/tag/v0.1.2
[0.1.1]: https://github.com/neul-labs/rninja/releases/tag/v0.1.1
[0.1.0]: https://github.com/neul-labs/rninja/releases/tag/v0.1.0

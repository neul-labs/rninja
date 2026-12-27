# Drop-in Replacement Guide

rninja’s primary design goal is to replace the stock Ninja executable without requiring changes to existing generators or build descriptions. Use this guide to understand CLI compatibility, configuration knobs, and validation steps.

## CLI Compatibility

- **Command-line parity**: rninja accepts the same core flags as Ninja (`-C`, `-f`, `-j`, `-k`, `-l`, `-n`, `-t`, `-v`, `-d`). Unsupported or experimental flags should fail fast with clear messaging.
- **Environment variables**: rninja reads its own cache variables prefixed with `RNINJA_` (see `src/cache/config.rs`). Ninja's `NINJA_STATUS` is not read yet.
- **Flags**: cache tooling is exposed through `-t cache-stats`, `-t cache-gc` and `-t cache-health`; `-d stats` prints operation counts/timing.
- **Exit codes**: Success/failure codes mirror Ninja so scripts and CI pipelines do not need adjustments.
- **Phony targets and generator edges**: Depfiles are parsed. `restat` is parsed into `Node::restat` but the executor does not use it yet (see #72).
- **Simultaneous invocations**: separate `rninja` processes can run at once; the cache is namespaced per build directory and uses file locks.

## Execution Model

- The `rninja` CLI runs the build executor in-process (see `src/main.rs`); the `src/client/` daemon client exists but is not used by the CLI today.
- Commands run in parallel in the same process, with the cache shared through the cache directory.

## Configuration Layers

1. **Zero-config mode**: By default rninja stores cache metadata and blobs under `$XDG_CACHE_HOME/rninja` (or platform equivalent) and performs only local caching.
2. **Config files**: `.rninjarc` (project local), `~/.rninjarc`, and `~/.config/rninja/config.toml` (XDG) are read if present (see `src/config.rs`); `rninja -t config` shows the locations.
3. **Environment overrides**: `RNINJA_CACHE_DIR`, `RNINJA_CACHE_MODE`, `RNINJA_CACHE_REMOTE_SERVER`, `RNINJA_CACHE_TOKEN`, `RNINJA_CACHE_MAX_CONCURRENT` and the other `RNINJA_CACHE_*` variables from `src/cache/config.rs` override configuration without editing files.

## Migration Checklist

1. Install rninja alongside Ninja (`ninja.orig`) on developer workstations and CI agents.
2. Run `rninja --version` to confirm the binary runs.
3. Execute `rninja -C out/Default -n all` (dry run) to ensure parsing of `build.ninja` succeeds.
4. Perform side-by-side builds: `time ninja.orig target` vs `time rninja target`, comparing logs for unexpected differences.
5. Enable local cache and confirm repeated builds rehydrate objects (check `rninja -t cache-stats`).
6. Configure the remote cache (`RNINJA_CACHE_REMOTE_SERVER`, `RNINJA_CACHE_TOKEN`) and validate that another machine can fetch artifacts without running compilers.

If any discrepancy appears (missing depfile, command re-run unexpectedly), capture logs with `-d explain` and file an issue—semantic alignment is critical for trust.

## Troubleshooting Tips

- **Cache misses everywhere**: ensure commands are deterministic; non-deterministic outputs (timestamps, random seeds) invalidate cache entries.
- **Remote cache latency**: verify the remote endpoint is reachable and `RNINJA_CACHE_MAX_CONCURRENT` matches available bandwidth.
- **Scheduler differences**: if behavior diverges (e.g., target order), use `-d keepdepfile` and `-d explain` to confirm dependencies; rninja should still respect Ninja’s ordering constraints even if internal scheduling changes.

## Known differences from Ninja

Open compatibility issues tracked with `label:bug` include:

- #77 rebuild `build.ninja` first when it is itself a build output
- #76 let console-pool commands access the terminal directly
- #72 `restat = 1` (parsed but not yet applied)
- #71 `.ninja_log` uses Ninja's format
- #70 rebuild when a command line changes
- #69 run a multi-output edge once

Following this checklist keeps rninja a safe drop-in replacement while unlocking caching and scheduling improvements.

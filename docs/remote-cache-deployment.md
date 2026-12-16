# Remote Cache Deployment Guide

This guide covers deploying rninja's remote cache server (`rninja-cached`) for shared caching across teams and CI systems.

## Overview

The remote cache allows multiple developers and CI runners to share build artifacts, dramatically reducing build times for teams working on the same codebase.

```
┌─────────────┐     ┌─────────────┐     ┌─────────────┐
│ Developer A │     │ Developer B │     │   CI Runner │
│   rninja    │     │   rninja    │     │   rninja    │
└──────┬──────┘     └──────┬──────┘     └──────┬──────┘
       │                   │                   │
       └───────────────────┼───────────────────┘
                           │
                    ┌──────▼──────┐
                    │rninja-cached│
                    │   server    │
                    └──────┬──────┘
                           │
                    ┌──────▼──────┐
                    │ Blob Storage│
                    │  (disk/NFS) │
                    └─────────────┘
```

## Quick Start

### Single Server Setup

1. **Build the cache server:**
   ```bash
   cargo build --release
   ```

2. **Start the server** (authentication is on by default, so a token is required):
   ```bash
   ./target/release/rninja-cached \
       --listen tcp://0.0.0.0:9999 \
       --storage /var/cache/rninja \
       --tokens "$CACHE_TOKEN"
   ```

3. **Configure clients:**
   ```bash
   export RNINJA_CACHE_REMOTE_SERVER=tcp://cache.example.com:9999
   export RNINJA_CACHE_TOKEN="$CACHE_TOKEN"
   export RNINJA_CACHE_MODE=auto   # or "remote"
   ```

4. **Run builds:**
   ```bash
   rninja  # Will use remote cache automatically
   ```

## Server Configuration

### Command Line Options

```
rninja-cached [OPTIONS]

Options:
  -c, --config <FILE>        Configuration file (TOML)
  -l, --listen <ADDR>        Listen address (default: tcp://0.0.0.0:9999)
  -s, --storage <DIR>        Storage directory
  -t, --tokens <TOKENS>      Authentication tokens (comma-separated)
      --tokens-file <PATH>   File with one token per line (blank lines and # comments ignored)
  -m, --max-size <SIZE>      Maximum storage size, e.g. 10G, 500M (default: unlimited)
  -v, --verbose              Enable verbose logging
```

Command-line options override the config file and environment variables.
`--tokens` and `--tokens-file` cannot be combined.

### Environment Variables

Used when no `--config` file is given:

| Variable | Description | Default |
|----------|-------------|---------|
| `RNINJA_SERVER_LISTEN` | Listen address | `tcp://0.0.0.0:9999` |
| `RNINJA_SERVER_STORAGE` | Storage directory | `$XDG_DATA_HOME/rninja-cached`, else `~/.local/share/rninja-cached` |
| `RNINJA_SERVER_MAX_SIZE` | Maximum storage size, e.g. `10G`, `500M`, or bytes | Unlimited |
| `RNINJA_SERVER_TOKENS` | Authentication tokens (comma-separated) | None |
| `RNINJA_SERVER_ENTRY_TTL` | Cache entry lifetime in seconds | No expiry |

`RNINJA_SERVER_TOKENS_FILE` (path to a tokens file) is also read, and works together
with `--config`. Use either it or `RNINJA_SERVER_TOKENS`, not both.

### Configuration File

Create `/etc/rninja/cached.toml` and start the server with `--config /etc/rninja/cached.toml`:

```toml
listen_addr = "tcp://0.0.0.0:9999"
storage_dir = "/var/cache/rninja"
max_storage_size = 10737418240  # bytes (10GB); omit for unlimited
max_connections = 100
workers = 0                     # 0 = auto
entry_ttl_secs = 2592000        # 30 days; omit for no expiry

[auth]
require_auth = true
tokens = ["your-secret-token"]
```

Every key is optional. With `require_auth = true` (the default) the server refuses to start
unless at least one token is configured.

## Client Configuration

### Environment Variables

```bash
# Enable remote cache
export RNINJA_CACHE_MODE=remote      # or "auto" for fallback to the local cache

# Server address and token (both are required for the remote cache to be used)
export RNINJA_CACHE_REMOTE_SERVER=tcp://cache.example.com:9999
export RNINJA_CACHE_TOKEN=your-secret-token

# Optional
export RNINJA_CACHE_PUSH_POLICY=on_success   # never, on_success (default), always
export RNINJA_CACHE_PULL_POLICY=always       # always (default), on_miss, never
export RNINJA_CACHE_CONNECT_TIMEOUT=5        # seconds (default: 5)
export RNINJA_CACHE_REQUEST_TIMEOUT=30       # seconds (default: 30)
export RNINJA_CACHE_MAX_CONCURRENT=4         # parallel remote operations (default: 4)
```

If the server address and token are both set and no mode is given, the mode becomes `auto`.

### Configuration File

Builds read the cache settings from environment variables only, so the mode is set
with `RNINJA_CACHE_MODE`. `rninja -t config` shows the `[cache]` table of
`~/.config/rninja/config.toml`, but builds do not apply it.

```toml
[cache]
enabled = true
mode = "auto"  # "local", "remote", or "auto"
```

## Deployment Scenarios

### Scenario 1: Local Team Server

For a small team sharing a development server:

```bash
# On the server
sudo mkdir -p /var/cache/rninja
sudo chown $USER:$USER /var/cache/rninja

rninja-cached \
    --listen tcp://0.0.0.0:9999 \
    --storage /var/cache/rninja \
    --tokens "$CACHE_TOKEN" &

# On developer machines
export RNINJA_CACHE_REMOTE_SERVER=tcp://devserver.internal:9999
export RNINJA_CACHE_TOKEN="$CACHE_TOKEN"
```

### Scenario 2: Dedicated Cache Server

For larger teams with a dedicated cache server:

```bash
# On cache server (cache.internal)
rninja-cached \
    --listen tcp://0.0.0.0:9999 \
    --storage /data/rninja-cache \
    --tokens-file /etc/rninja/tokens \
    --max-size 100G

# On developer machines
export RNINJA_CACHE_REMOTE_SERVER=tcp://cache.internal:9999
export RNINJA_CACHE_TOKEN="$CACHE_TOKEN"
```

### Scenario 3: CI Integration

For CI systems (GitHub Actions, GitLab CI, Jenkins), point the runners at a running
`rninja-cached` server and store the token as a CI secret. A published container image
is not provided; build one from the Dockerfile below.

**GitHub Actions:**
```yaml
jobs:
  build:
    runs-on: ubuntu-latest
    env:
      RNINJA_CACHE_REMOTE_SERVER: tcp://cache.internal:9999
      RNINJA_CACHE_TOKEN: ${{ secrets.RNINJA_CACHE_TOKEN }}
      RNINJA_CACHE_MODE: auto
    steps:
      - uses: actions/checkout@v4
      - run: rninja
```

**GitLab CI:**
```yaml
build:
  variables:
    RNINJA_CACHE_REMOTE_SERVER: tcp://cache.internal:9999
    RNINJA_CACHE_MODE: auto
    # RNINJA_CACHE_TOKEN: set as a masked CI/CD variable
  script:
    - rninja
```

## Systemd Service

Create `/etc/systemd/system/rninja-cached.service`:

```ini
[Unit]
Description=rninja Remote Cache Server
After=network.target

[Service]
Type=simple
User=rninja
Group=rninja
ExecStart=/usr/local/bin/rninja-cached \
    --listen tcp://0.0.0.0:9999 \
    --storage /var/cache/rninja \
    --tokens-file /etc/rninja/tokens
Restart=always
RestartSec=5

# Security hardening
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/var/cache/rninja

[Install]
WantedBy=multi-user.target
```

Put one token per line in `/etc/rninja/tokens` and make it readable only by the `rninja` user.

Enable and start:
```bash
sudo systemctl daemon-reload
sudo systemctl enable rninja-cached
sudo systemctl start rninja-cached
```

## Docker Deployment

### Dockerfile

```dockerfile
FROM rust:1.75 as builder
WORKDIR /build
COPY . .
RUN cargo build --release --bin rninja-cached

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /build/target/release/rninja-cached /usr/local/bin/
EXPOSE 9999
VOLUME /cache
CMD ["rninja-cached", "--listen", "tcp://0.0.0.0:9999", "--storage", "/cache"]
```

### Docker Compose

```yaml
version: '3.8'
services:
  rninja-cache:
    build: .
    ports:
      - "9999:9999"
    volumes:
      - cache-data:/cache
    environment:
      - RNINJA_SERVER_TOKENS=${CACHE_TOKEN}
    restart: unless-stopped

volumes:
  cache-data:
```

## Monitoring

`rninja-cached` speaks rninja's own protocol on the listen address. It has no HTTP
endpoints, so `curl` health checks and a `/metrics` endpoint are not available.

### Health Check

Check the local cache directory with:

```bash
rninja -t cache-health
```

To check that the server is up, run a build from a client with
`RNINJA_CACHE_MODE=remote` and the server address and token set.

### Logging

Enable verbose logging for debugging:

```bash
RUST_LOG=debug rninja-cached --verbose ...
```

## Maintenance

### Garbage Collection

The tools below work on a cache directory on the machine where you run them
(`RNINJA_CACHE_DIR`, default `~/.cache/rninja`). The server has no automatic GC
interval; limit its storage with `--max-size` and `entry_ttl_secs`.

```bash
rninja -t cache-gc
```

### Cache Statistics

```bash
rninja -t cache-stats
```

### Clearing Cache

```bash
# Remove cache entries older than 7 days
rninja -t cache-gc 7

# Clear the server's cache (stop the server first)
rm -rf /var/cache/rninja/*
```

## Troubleshooting

### Connection Refused

```
Error: failed to connect to cache server
```

**Solutions:**
1. Check server is running: `systemctl status rninja-cached`
2. Check `RNINJA_CACHE_REMOTE_SERVER` matches the server's `--listen` address
3. Verify firewall rules for TCP connections

### Authentication Failed

```
Error: authentication failed
```

**Solutions:**
1. Verify `RNINJA_CACHE_TOKEN` on the client is one of the server's tokens
   (`--tokens`, `--tokens-file` or `RNINJA_SERVER_TOKENS`)
2. Check the token is set on both the client and the server

### Cache Miss Despite Existing Entry

**Possible causes:**
1. Different compiler version
2. Different build flags
3. Source file content changed

**Debug:**
```bash
RUST_LOG=debug rninja --verbose
```

### High Latency

**Solutions:**
1. Move cache server closer to clients
2. Increase cache server resources
3. Use local cache as L1 (`RNINJA_CACHE_MODE=auto`)

## Security Considerations

1. **Authentication**: Keep `require_auth` on (the default) and set tokens with `--tokens-file` in production, so tokens stay out of the process list
2. **Network**: Use TLS for remote connections (via reverse proxy)
3. **Isolation**: Run server with minimal privileges
4. **Storage**: Encrypt cache storage for sensitive projects

## Performance Tuning

### Server Side

```toml
max_connections = 200   # Increase for more concurrent clients
workers = 8             # 0 = auto
```

### Client Side

```bash
export RNINJA_CACHE_REQUEST_TIMEOUT=60   # Increase for slow networks
export RNINJA_CACHE_MAX_CONCURRENT=8     # More parallel remote operations
```

### Storage

- Use SSD for cache storage
- Consider NVMe for high-throughput scenarios
- NFS works but may have higher latency

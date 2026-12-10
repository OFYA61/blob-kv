# AGENTS.md

## Overview

- Rust workspace (edition 2024, resolver 3): a key-value store backed by an append-only log, exposed over TCP.
- Unix-only: the engine and the e2e tests use `std::os::unix` and `libc`.

## Workspace layout

| Crate | Targets | Depends on | Responsibility |
| --- | --- | --- | --- |
| `blob-kv-protocol` | lib | — | Wire encoding of requests and responses. |
| `blob-kv-engine` | lib (+ empty stub bin) | — | Append-only log storage and the in-memory hash index. |
| `blob-kv-client` | lib | protocol | Blocking TCP client (`std::net::TcpStream`). |
| `blob-kv-server` | bin | engine, protocol | Tokio TCP server exposing the engine. |
| `blob-kv-cli` | bin | client | Interactive REPL client (chumsky parser, reedline line editor). |
| `blob-kv-e2e-tests` | lib, 2 aliased bins, integration tests | client, engine, protocol | Runs the real server and CLI binaries. |

Dependency rules:

- `blob-kv-engine` never depends on `blob-kv-protocol`. The engine knows records and log files, not the wire format.
- Only `blob-kv-server` and `blob-kv-e2e-tests` use the engine.

## Engine (`blob-kv-engine`)

- `engine.rs`: `Engine` is a `LogManager` plus an `IndexManager`. Public API: `Engine::init`, `get`, `set`, `del`.
- `index.rs`: `IndexManager` wraps a `HashMap<String, IndexEntry>`, where an index entry is a `(log_index, pos)` pair. It exposes `add`, `get` and `del`.
- `log.rs`: `LogManager` holds one active (writable) log file and a list of inactive (read-only) log files. Each log file knows its own index. A new log file is created when appending a record would exceed `max_log_file_size`, and `generate_index` replays every log file into an `IndexManager`.
- `record.rs`: `Record` encoding and decoding.
- Data directory: `<data-dir>/logs/NNNNNN.log` (six digits, starting at `000000.log`). On startup the highest-numbered file becomes the active log and the others are opened read-only.
- Log file layout: a 16-byte header (8 magic bytes `RUSTKVDB`, 2-byte version, 6 reserved bytes) followed by records.
- Record layout, with all integers little-endian: length (4) | version (1) | op (1) | key length (4) | value length (4) | key | value | CRC-32 (4).
- Startup replays every log file to rebuild the index. A single corrupt record (checksum mismatch) fails `Engine::init`, so the server refuses to start.
- Every log file is opened with an exclusive lock. A second process using the same data directory fails at startup with a lock error.
- `del` on a missing key returns `false` and writes nothing.

## Server (`blob-kv-server`)

- `main.rs` builds the config, then the `Engine`, then calls `server::run`. The engine is shared as `Arc<tokio::sync::Mutex<Engine>>`, with one tokio task per connection. Connections stay open for many requests.
- A request that fails to parse gets an `InvalidRequest` response and the connection is closed.
- Logging uses `tracing` and is controlled by `RUST_LOG` (for example `RUST_LOG=debug`). The CLI does not initialize a logger. E2E `TestServer` runs the server with `RUST_LOG=debug`.
- Defaults: port `9999`, data directory `test-data` (git-ignored), runtime directory `/run/blob-kv`. The bound port is written to `<runtime-dir>/port`. Flags and `BLOB_KV_SERVER_*` environment variables are listed in `README.md`.

## Protocol and CLI

- The TCP protocol is binary, not text. Requests and responses have 16-byte headers, and multi-byte integers on the wire are big-endian. The on-disk format is little-endian.
- The text syntax `SET key value`, `GET key` and `DEL key` exists only in the CLI and is parsed with chumsky in `blob-kv-cli/src/command.rs`. Keys and values containing whitespace must be single- or double-quoted.

## Commands

- Build (release, as CI does): `cargo build --profile release`
- Lint (as CI does; any warning fails the command): `cargo clippy --all-targets --profile release -- -D warnings`
- Run the server: `RUST_LOG=debug cargo run --release -p blob-kv-server -- --data-dir ./data --runtime-dir /tmp/blob-kv`
- Run the CLI: `cargo run --release -p blob-kv-cli`
- All tests: `cargo test --release --workspace`
- One crate: `cargo test -p blob-kv-engine`
- One e2e file: `cargo test -p blob-kv-e2e-tests --test persistence`
- One test by name: `cargo test -p blob-kv-engine <test_name>`
- Format: `cargo fmt --all`. CI does not check formatting, but the codebase is rustfmt-clean.
- CI (`.github/workflows/build-and-test.yml`) runs three steps in release mode, in this order: clippy with `-D warnings` on all targets, build, tests.
- Docker: `docker compose up --build -d` serves on port `6379`, not `9999`. `docker compose exec blob-kv blob-kv-cli` is preconfigured for that port.

## Tests

- Unit tests are inline `#[cfg(test)] mod` blocks in the source file. Engine and protocol tests are named `it_<behavior>`; engine tests use `tempfile` for data directories.
- E2E tests live in `blob-kv-e2e-tests/tests/*.rs`, one file per behavior area. Each file starts with `mod common;` and uses `TestServer` and `TestClient` from `tests/common/mod.rs`.
- `blob-kv-e2e-tests/Cargo.toml` compiles the real `blob-kv-server/src/main.rs` and `blob-kv-cli/src/main.rs` as `blob-kv-server-e2e` and `blob-kv-cli-e2e` (`[[bin]]` targets with `test = false`), so the tests always exercise the current sources.
- Adding a dependency to `blob-kv-server` or `blob-kv-cli` also requires adding it to `blob-kv-e2e-tests/Cargo.toml`, otherwise the e2e build breaks.
- `TestServer` starts the server with `--port 0`, using `data/` and `runtime/` subdirectories of a temporary directory, reads the OS-assigned port from `<runtime-dir>/port`, and polls that address until it accepts connections.
- `TestClient` runs the CLI once per command through a pseudo-terminal, because reedline requires a terminal. It resolves the server address by reading `<runtime-dir>/port`.
- `TestClient` normalizes output: ANSI escapes are removed, the trailing `Aborted!` line is dropped from stdout, and reedline prompt lines (starting with `>`) are dropped from stderr.

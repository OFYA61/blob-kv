### Remove the global engine mutex

Previously `server::run` wrapped the engine in `Arc<tokio::sync::Mutex<Engine>>` and every handler awaited a lock on it. Now `server::run` takes an `Engine` directly.

* Each accepted connection clones the `Engine` handle and moves the clone into its Tokio task.
* Connection handlers receive the engine by reference and call `set`, `get`, and `del` directly.
* `handle_set`, `handle_get`, and `handle_del` are synchronous functions; there is no `.await` around engine access.
* `main.rs` passes the initialized `Engine` straight to `server::run` without an `Arc` or Tokio `Mutex` wrapper.

### Why

Synchronization now lives inside the engine, so the server no longer serializes all requests through one global lock. Any Rust crate embedding `blob-kv-engine` gets the same behavior: clone the engine handle for each worker or task and use it without adding an external `Mutex` around the engine. The server also no longer depends on `tokio::sync::Mutex` for engine access.

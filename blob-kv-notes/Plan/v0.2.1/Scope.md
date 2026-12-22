Make a single `Engine` instance usable from concurrent requests without callers wrapping it in an external `Mutex`. The engine coordinates access to its in-memory index and log files internally so that other Rust crates can embed `Engine` and share cloned handles across threads or Tokio tasks. This is the first step toward concurrent reads and writes on the same engine instance.

### Clonable, shared Engine

`Engine` becomes a cheap-to-clone handle around shared state. Cloning an `Engine` shares the same log manager, index, and data-directory lock. Internal read/write locks synchronize access to the index and the log manager, and the data-directory lock is released when the last handle is dropped.

### Concurrent reads and writes

Multiple `GET` operations can read concurrently. `SET` and `DEL` coordinate log appends and index updates through the engine's internal locks. Lock poisoning is returned as an engine error instead of panicking.

### Server without a global Mutex

The server no longer wraps the engine in `Arc<tokio::sync::Mutex<Engine>>`. It clones the `Engine` handle for each connection and calls the engine directly, leaving synchronization to the engine.
### Implementation details
* [[Engine concurrency]]
* [[Server changes]]

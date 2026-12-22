### Shared engine state

`Engine` is now a clonable handle around shared state:

```rust
pub struct Engine {
    inner: Arc<EngineInner>,
}

struct EngineInner {
    log_manager: RwLock<LogManager>,
    index: RwLock<IndexManager>,
    _lock: Lock,
}
```

All clones point at the same `EngineInner`, so they share one index, one set of log files, and one data-directory lock. The `Lock` is held inside `EngineInner` and released when the final clone is dropped. `set` and `del` still take `&mut self`, so callers that want concurrent access should clone the `Engine` handle and keep their own mutable handle for writes.

### Operation locking

| Operation | Flow                                                                                                                                     |
| --------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| `get`     | Read-lock the index, copy the `IndexEntry`, release the index lock, then read-lock the log manager and scan the record.                  |
| `set`     | Create and validate the record, write-lock the log manager to append it, then write-lock the index to update the key.                    |
| `del`     | Check the key under an index read lock, write-lock the log manager to append the tombstone, then write-lock the index to remove the key. |

`IndexEntry` now implements `Clone` and `Copy` so an index lookup result can be copied out before releasing the index read guard.

### Lock failure handling

A poisoned `std::sync::RwLock` is handled explicitly instead of using `unwrap`. Each operation returns a lock-acquisition error variant, and the server maps these to `InternalServerError`.

`LogManager::append` now returns `RecordAppendError`, which wraps either an I/O error or a `LogFileInitError`. `EngineSetError` and `EngineDelError` use the `RecordAppend` variant in place of the previous `LogAppend` variant. Internally the engine also maps a poisoned log-manager write lock to an append error.

### Notes

* Read locks are only held long enough to copy an index entry or scan a record.
* Write locks are taken separately around the log append and the index update.
* The engine remains synchronous and independent of Tokio; callers choose their own concurrency approach.

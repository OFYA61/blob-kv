Rework the `LogManager` so it owns its own locks and fix hint files so deletions survive restarts.

### Log manager owns its locks

`LogManager` manages its own synchronization around readers and writers instead of being wrapped in a global `RwLock`. Reads can continue while a write is taking place; only log rotation briefly synchronizes with readers.

### Hint files persist deletions

Hint files store the final `SET` or `DEL` record for each key instead of only surviving offsets. On startup, hint records are merged into the index so deleted keys do not reappear after reopening.

### Implementation details
* [[Step 01 - Rework LogManager]]
* [[Step 02 - Hint File Persists Deletion]]

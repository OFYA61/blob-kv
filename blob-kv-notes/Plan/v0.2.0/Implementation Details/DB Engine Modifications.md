### Tracking multiple log files

Currently the engine keeps track of a single log file. Store 2 types of log files `ActiveLog`, and `ImmutableLog`. The engine will contain the following field
```rust
active_log: ActiveLog,
immutable_logs: Vec<ImmutableLog>
```
`ImmutableLog` is going to open the immutable log files in read only mode. All append requests will use the `ActiveLog` for storing the record.
### In memory index

Currently the in memory index is a simple hash map
```rust
index: HashMap<String, u64>
```
Extract this into it's own module
```rust
struct IndexEntry {
	log_index: usize,
	offset: u64
}

struct Index {
	map: HashMap<String, IndexEntry>
}
```
If the `log_index` is equal to the size of `immutable_logs`, treat it as trying to access the active log for reading.
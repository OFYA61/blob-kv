### Tracking multiple log files

Currently the engine keeps track of a single log file. The engine should keep track of multiple log files, 1 active and multiple inactive log files. The inactive log files are going to be immutable and be opened in read only mode. All append requests will route to the single active log file.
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
#### Index start-up improvement

The index is being built after reading **all** the records from the log files. This has the side effect of allocating the sum of the size of the log files in memory before we start building the index containing all the records. Build the index while reading each log file. This'll save up memory by removing/updating existing entries from the index on the fly.
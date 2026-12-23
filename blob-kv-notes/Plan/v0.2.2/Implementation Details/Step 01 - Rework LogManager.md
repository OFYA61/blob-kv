**Goal**: rework the `LogManager` so that it owns it's own locks instead of having a top level `RwLock<LogManager>` on the `EngineInner` struct. We want to allow as much concurrent processing as we can. Currently a single write blocks all reads going through.

Keep the public API for the `LogManager` exactly the same, but without any mutable methods: this is required to be able to remove
```rust
impl LogManager {
	pub fn init(config: LogConfig) -> Result<Self, LogManagerInitError>;
	pub fn generate_index(&self) -> Result<IndexManager, RecordScanError>;
	pub fn scan_record(&self, log_index: usize, pos: u64) -> Result<LogRecord, RecordScanError>;
	pub fn append(&self, record: &LogRecord) -> Result<AppendResult, RecordAppendError>;
}
```

### `File` rework

Split the `File` into 2 structs. `FileWriter` and `FileReader`
```rust
struct FileReader {
	file: fs::File,
	path: PathBuf
}

struct FileWriter {
	file: fs::File,
	path: PathBuf,
	size_in_bytes: u64
}

impl FileReader {
	fn open(path: &PathBuf) -> io::Result<Self>;
	fn read_exact_at(&self, buf: &mut[u8], offset: u64) -> io::Result<()>;
	fn scan_record_bytes_at(&self, pos: u64) -> Result<Vec<u8>, RecordScanError>;
}

impl FileWriter {
	fn open(path: &PathBuf) -> io::Result<Self>;
	fn append_buf(&mut self, buf: &[u8]) -> io::Result<u64>;
}
```

`FileReader` must not cache the file size at open. The active log keeps growing after its reader has been opened, and the open file handle will see the appended bytes, so reads must rely on `read_exact_at` hitting EOF instead of checking bounds against a stale size captured at open time. `FileWriter` still keeps `size_in_bytes` updated on every append since `append` uses it to decide when to rotate.
### `LogFile`  rework

There are 2 types of log files:
* `active`: the newest log file to which the records get appended
* `inactive`: read only log files who exceeded the maximum capacity limit
In order to allow reads to go through while a write is taking place on the `active` log we need 2 file handles for the active log, 1 for reading only, and 1 for writing only. The `inactive` logs will only need a single read handle.
#### New struct `LogFileReader`

A new struct `LogFileReader` will contain the read file handle for log files
```rust
struct LogFileReader {
	file: FileReader,
	index: usize
}

impl LogFileReader {
	fn init(path: PathBuf, index: usize) -> Result<Self, LogFileReaderInitError>;
	fn populate_index(&self, index: &mut IndexManager, skip_hint_file: bool) -> Result<(), RecordScanError>;
	fn scan_record(&self, pos: u64) -> Result<LogRecord, RecordScanError>;
	
	fn get_hint_file_path(&self) -> Result<PathBuf, HintFileNameDeductionError>;
	fn get_pending_hint_file_path(&self) -> Result<PathBuf, HintFileNameDeductionError>;
}
```

#### New struct `LogCatalog`

The active log reader and the inactive log readers need to be read together as a single snapshot, otherwise a read could see the new active log while the old active log is not yet in the inactive list (or the other way around). So we group them together in an immutable struct:
```rust
struct LogCatalog {
	active_log_reader: Arc<LogFileReader>,
	inactive_log_readers: Vec<Arc<LogFileReader>>
}
```

In the `LogManager` struct we'll replace the `inactive_logs: Vec<LogFile>` with `catalog: RwLock<Arc<LogCatalog>>`. The lock only protects which `Arc<LogCatalog>` is currently installed, not its contents. Readers take the read lock, clone the `Arc` out of it and then do the scanning on the snapshot without holding the lock. A write never touches the catalog lock except when rotating, so it doesn't block reads. During rotation we build a new `LogCatalog` (cloning the `Vec` of `Arc`s and pushing the old active reader) and swap the whole `Arc` under the write lock. Readers that already hold the old snapshot stay valid, because the `Arc` keeps the old readers and their file handles alive and the rotated log file is read only from that point on.
#### New struct `LogFileWriter`

A new struct `LogFileWriter` will contain the write file handle for a log file
```rust
struct LogFileWriter {
	file: FileWriter,
	index: usize
}

impl LogFileWriter {
	fn init(path: PathBuf, index: usize) -> Result<Self, LogFileWriterInitError>
	/// Appends the record to the file and returns back the offset at which it was appended at
	fn append(&mut self, record: &LogRecord) -> io::Result<u64>;
}
```

In the `LogManager` struct we'll replace the `active_log: LogFile` with 2 new fields:
* `catalog: RwLock<Arc<LogCatalog>>` (holds `active_log_reader` and `inactive_log_readers`)
* `active_log_writer: Mutex<LogFileWriter>`

The `Mutex` on the writer is only there to serialize writers (and rotations) against each other, normal appends don't touch the catalog lock at all, so reads can go through while a write is taking place. Rotation happens inside `append` while holding the writer lock: create the new log file along with its reader and writer, build a new `LogCatalog` with the old active reader appended to the inactive readers list, swap it in under the catalog write lock, start generating the hint file for the old active log and replace the writer. Since `append` is the only place that mutates the catalog and it's serialized by the writer `Mutex`, the snapshot taken before acquiring the catalog write lock can't have been changed by anybody else in the meantime. The lock order is always writer `Mutex` -> catalog lock, and read paths only take the catalog lock, so there is no deadlock.
### `HintFile` rework

Apply the same rule of reader and writer separation for the hint files as well. Plus, the current implementation of the `HintFile` is very ugly imo. It must be cleaned up.
#### New struct `HintFileReader`

This'll only be used when generating the index on startup.
```rust
struct HintFileReader {
	file: FileReader,
	index: usize
}

impl HintFileReader {
	/// Opens a hint file reader for the given log
	fn open_for_log(log :&LogFileReader) -> Result<Option<Self>, HintFileReaderOpenError>;
	/// Gets the index stored in the hint file
	fn get_index(&self) -> Result<IndexManager, RecordScanError>
}
```
#### New method to generate hint file for rotated log

Instead of a struct, have a simple function that will just generate the log file async.
```rust
fn generate_hint_file_for_log_async(log_reader: &LogFileReader) {
	// In a `thread::spawn`
	// 1. Open a log file reader
	// 2. Open a file in write mode in pending hint file path
	// 3. Read the index from the log file reader
	// 4. Append `HintRecord`s from the index into the file
	// 5. Rename the hint file into it's final name
	// 6. If any error happened, remove the pending hint file 
}
```
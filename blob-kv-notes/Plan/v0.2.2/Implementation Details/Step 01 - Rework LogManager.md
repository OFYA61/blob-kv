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
	fn write_all(&mut self, buf:&[u8]) -> io::Result<u64>;
}
```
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

In the `LogManager` struct we'll replace the `inactive_logs: Vec<LogFile>` with `inactive_logs: RwLock<Vec<Arc<LogFileReader>>>`. We'll have to have a `RwLock` around it since we'll have to append new inactive logs to it as the active record gets filled up.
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
* `active_log_reader: Arc<LogFileReader>`
* `active_log_writer: Arc<Mutex<LogFileWriter>>`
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
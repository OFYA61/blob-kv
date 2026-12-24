**Goal**: fix hint files so they preserve deletions and startup index generation produces the same result from a hint file as from scanning the log file directly. To do this, rework hint files to store the final `SET` or `DEL` record for every key touched by the log file. Replace the `IndexManager` returned by the hint file reader with a new `HintRecords` struct containing separate maps for `SET` and `DEL` records, and merge those records into the index during startup. After this, v0.2.2 is ready to release.

The public API for the `LogManager` stays the same. These changes are internal.

### `HintRecord` rework

Store the operation alongside the key and file offset so a hint record can represent both `SET` and `DEL` records.

```rust
pub struct HintRecord {
	pub key: String,
	pub op: RecordOp,
	pub pos: u64
}

impl HintRecord {
	pub fn new(key: &str, op: RecordOp, pos: u64) -> Result<Self, RecordCreateError>;
	pub fn encoded_size(&self) -> u64;
	pub fn encode(&self) -> Vec<u8>;
	pub fn decode(bytes: &[u8]) -> Result<Self, RecordDecodeError>;
}
```

Update the hint record layout to include the operation:

| Field | Purpose | Size |
| --- | --- | --- |
| Record length | The size of the encoded record | 4 bytes |
| Operation | `SET` or `DEL` | 1 byte |
| File offset | Offset of the record in the log file | 8 bytes |
| Key length | Number of key bytes | 4 bytes |
| Key bytes | Stores the key in UTF-8 | Variable |
| Checksum | CRC-32 of every field before the checksum | 4 bytes |

Update `HINT_RECORD_HEADER_LENGTH` for the new op byte. `decode` uses `RecordOp::from` and returns `RecordDecodeError::InvalidOp` for an unknown op byte. Remove the stale `#[allow(dead_code)]` comments once hint file generation uses the new record fields.

### New struct `HintRecords`

Instead of turning hint records directly into an `IndexManager`, read them into two maps. A key is only present in one of the maps at a time, always representing its final operation in that log file.

```rust
struct HintRecords {
	set_records: HashMap<String, IndexEntry>,
	del_records: HashMap<String, IndexEntry>
}

impl HintRecords {
	fn new() -> Self;
	/// Stores the record as the final operation for the key, removing any
	/// previous entry for that key from the opposite map.
	fn insert(&mut self, record: HintRecord, log_index: usize);
	/// Applies the DEL records first, then the SET records, to the index.
	fn merge_into(&self, index: &mut IndexManager);
}
```

`insert` enforces the invariant that each hint file only stores the final operation per key:

* `RecordOp::Set`: remove the key from `del_records`, then insert its `IndexEntry` into `set_records`.
* `RecordOp::Del`: remove the key from `set_records`, then insert its `IndexEntry` into `del_records`.

`merge_into` calls `index.del` for every key in `del_records` and `index.add` for every entry in `set_records`. The two maps are disjoint within a hint file, so the order between them does not matter, but applying `DEL`s first keeps the merge safe even if a hint file contains duplicate records.

### `HintFileReader` changes

`HintFileReader` will return `HintRecords` instead of an `IndexManager`.

```rust
impl HintFileReader {
	/// Opens a hint file reader for the given log
	fn open_for_log(log: &LogFileReader) -> Result<Option<Self>, HintFileReaderOpenError>;
	/// Gets the final SET and DEL records stored in the hint file
	fn get_records(&self) -> Result<HintRecords, RecordScanError>;
}
```

`get_records` reads every `HintRecord` from the hint file and inserts it into a `HintRecords` value using `self.index` and `record.pos`. If a malformed hint file contains multiple records for the same key, the last record wins.

### `LogFileReader` scanning changes

Split the log scan into a reusable method that builds `HintRecords`:

```rust
impl LogFileReader {
	fn populate_index(&self, index: &mut IndexManager, skip_hint_file: bool) -> Result<(), RecordScanError>;
	fn scan_hint_records(&self) -> Result<HintRecords, RecordScanError>;
}
```

`scan_hint_records` scans the log file records in order and calls `HintRecords::insert` for each `Set` or `Del` record, preserving the existing decode failure handling. This guarantees a hint file always contains exactly the final `SET` or `DEL` record for every key in that log file.

`populate_index` then becomes:

1. When a hint file exists and can be read, call `get_records()` and `hint_records.merge_into(index)`.
2. If there is no hint file or reading it fails, call `scan_hint_records()` and `hint_records.merge_into(index)` instead of updating the index directly during the scan.

Since inactive log files are processed in ascending log order and the active log is processed last, a `DEL` record in a newer hint file removes a key added by an older hint file, and a `SET` record in a newer hint file overwrites an older `SET` or `DEL`.

For example, with log 0 containing `SET key old` and log 1 containing `DEL key`, log 0's hint adds `key` to the index and log 1's hint deletes it, so `key` is absent after startup.

Existing hint files created with the old layout will fail to decode after this change. `populate_index` already logs hint read errors and falls back to scanning the log file, so no migration is required.

### Hint file generation changes

Update `generate_hint_file_for_log` to use `HintRecords`:

1. Open a log file reader.
2. Open a file writer at the pending hint file path.
3. Call `log_reader.scan_hint_records()` to get the final `SET` and `DEL` records for the log file.
4. Write one `HintRecord` for every entry in `set_records` and `del_records`, with the matching operation.
5. Sync the hint file and rename it to its final name.
6. If any error happened, remove the pending hint file.

Remove the old `FIX` comment about missing deletions.

### Tests

* Update `HintRecord` tests to cover encoding and decoding both `SET` and `DEL` records, and rejecting an invalid operation byte.
* Update hint file tests to use `HintFileReader::get_records` and `HintRecords` instead of an `IndexManager`.
* Add tests asserting a hint file stores the final operation for duplicate keys in a log file: `SET` then `SET` keeps the latest `SET`, `SET` then `DEL` stores a `DEL`, and `DEL` then `SET` stores a `SET`.
* Add a startup test with rotating logs where a key is set in an earlier log and deleted in a later log, both with hint files, and assert the key is absent after reopening and generating the index.
* Add an engine test that deletes a key, triggers log rotation to create a hint file, reopens the engine, and asserts the deleted key stays deleted.

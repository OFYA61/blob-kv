use std::{
    fs,
    io::{self, Seek, Write},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
};

use bon::Builder;

use crate::{
    index::{IndexEntry, IndexManager},
    record::{Record, RecordDecodeError, RecordOp},
};

const HEADER_LENGTH: usize = 16; // last 6 bytes are reserved
const MAGIC_BYTES: [u8; 8] = [0x52, 0x55, 0x53, 0x54, 0x4B, 0x56, 0x44, 0x42];
const VERSION_BYTES_START: usize = MAGIC_BYTES.len();
const VERSION_BYTES_LENGTH: usize = 2;
const VERSION_EXPECTED: u16 = 1;
pub const DEFAULT_MAX_LOG_FILE_SIZE: u64 = 256 * 1024 * 1024;
const DEFAULT_HEADER: [u8; HEADER_LENGTH] = {
    let mut header = [0u8; HEADER_LENGTH];

    let mut i = 0;
    while i < MAGIC_BYTES.len() {
        header[i] = MAGIC_BYTES[i];
        i += 1;
    }

    let version = VERSION_EXPECTED.to_le_bytes();

    i = 0;
    while i < VERSION_BYTES_LENGTH {
        header[VERSION_BYTES_START + i] = version[i];
        i += 1;
    }

    header
};

#[derive(Debug, Builder)]
pub struct LogConfig {
    data_dir: String,

    /// Maximum size of a log file in bytes.
    #[builder(default = DEFAULT_MAX_LOG_FILE_SIZE)]
    max_log_file_size: u64,
}

pub struct LogManager {
    active_log: LogFile,
    inactive_logs: Vec<LogFile>,
    active_log_index: usize,
    config: LogConfig,
}

impl LogManager {
    pub fn init(config: LogConfig) -> Result<Self, LogManagerInitError> {
        tracing::info!(dir = config.data_dir, "Initializing LogManager");

        tracing::info!(
            dir = config.data_dir,
            "Creating data dir if it's not present"
        );
        let data_dir = &config.data_dir;
        fs::create_dir_all(data_dir)?;

        tracing::info!(
            dir = config.data_dir,
            "Creating data log dir if it's not present"
        );
        let log_dir = Path::new(&data_dir).join("logs");
        fs::create_dir_all(&log_dir)?;

        let mut log_file_names: Vec<String> = fs::read_dir(&log_dir)?
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                let name = entry.file_name();
                let keep = name.len() == 10
                    && name.to_string_lossy().ends_with(".log")
                    && name.to_string_lossy()[..6]
                        .chars()
                        .all(|c| c.is_ascii_digit());

                if !keep {
                    tracing::error!(file = name.to_str(), "Invalid log file name format");
                }

                keep
            })
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        log_file_names.sort();
        tracing::info!(
            dir = config.data_dir,
            "Found log files {:?}",
            log_file_names
        );

        // Keep track of the active log seperatly
        let active_log_file_name = match log_file_names.pop() {
            Some(name) => name.clone(),
            None => String::from("000000.log"),
        };

        let mut inactive_logs = Vec::with_capacity(log_file_names.len());
        for (index, file_name) in log_file_names.iter().enumerate() {
            tracing::info!(name = file_name, "Opening inactive log file");
            inactive_logs.push(LogFile::init(log_dir.join(file_name), true, index)?);
        }

        tracing::info!(name = active_log_file_name, "Opening active log file");
        let active_log_index = log_file_names.len();
        let active_log =
            LogFile::init(log_dir.join(&active_log_file_name), false, active_log_index)?;

        tracing::info!(dir = config.data_dir, "LogManager initialization complete");
        Ok(Self {
            active_log,
            inactive_logs,
            active_log_index,
            config,
        })
    }

    pub fn generate_index(&self) -> Result<IndexManager, RecordScanError> {
        tracing::info!(dir = self.config.data_dir, "Initiating full log scan");

        let mut index_manager = IndexManager::new();

        for (index, log_file) in self.inactive_logs.iter().enumerate() {
            tracing::info!(
                log_file_index = index,
                path = log_file.path.to_str(),
                "Scanning inactive log file"
            );
            log_file.populate_index(&mut index_manager)?;
        }

        tracing::info!(
            path = self.active_log.path.to_str(),
            "Scanning active log file"
        );
        self.active_log.populate_index(&mut index_manager)?;

        tracing::info!(dir = self.config.data_dir, "Full log scan complete");
        Ok(index_manager)
    }

    pub fn scan_record(&self, log_index: usize, pos: u64) -> Result<Record, RecordScanError> {
        tracing::debug!(log_index = log_index, pos = pos, "Scanning record");
        if log_index == self.inactive_logs.len() {
            tracing::debug!(
                log_index = log_index,
                pos = pos,
                log_path = self.active_log.path.to_str(),
                "Record in active log"
            );
            return self.active_log.scan_record(pos);
        }

        match self.inactive_logs.get(log_index) {
            Some(log_file) => {
                tracing::debug!(
                    log_index = log_index,
                    pos = pos,
                    log_path = log_file.path.to_str(),
                    "Record in inactive log"
                );
                log_file.scan_record(pos)
            }
            None => {
                tracing::error!(
                    log_index = log_index,
                    "Record scan failure, log file at given index is not present"
                );
                Err(RecordScanError::InvalidLogIndex(log_index))
            }
        }
    }

    pub fn append(&mut self, record: &Record) -> Result<IndexEntry, LogFileInitError> {
        tracing::debug!(
            key = record.key.as_str(),
            op = record.op.to_string(),
            "Record append initiated"
        );

        if self.config.max_log_file_size < record.encoded_size() + self.active_log.size_in_bytes {
            tracing::info!(
                max_log_file_size = self.config.max_log_file_size,
                "Maximum log file size exceeded"
            );

            let next_log_index = self.active_log.next_log_index()?;
            let old_active_log_path = self.active_log.path.clone();
            let log_path = old_active_log_path.with_file_name(format!("{:06}.log", next_log_index));
            tracing::info!(log_path = log_path.to_str(), "Creating new active log file");
            let new_active_log = LogFile::init(log_path.clone(), false, self.active_log_index + 1)?;
            tracing::info!(log_path = log_path.to_str(), "New active log file created");

            tracing::info!(
                path = old_active_log_path.to_str(),
                "Marking current log as inactive"
            );
            self.active_log.file.unlock()?;
            self.active_log = new_active_log;
            let new_inactive_log = LogFile::init(old_active_log_path, true, self.active_log_index)?;
            self.inactive_logs.push(new_inactive_log);
            self.active_log_index += 1;
        }

        let pos = self.active_log.append(record)?;
        tracing::debug!(
            key = record.key.as_str(),
            op = record.op.to_string(),
            "Record appended"
        );

        Ok(IndexEntry::new(self.active_log_index, pos))
    }
}

#[derive(Debug)]
struct LogFile {
    file: fs::File,
    path: PathBuf,
    index: usize,
    read_only: bool,
    size_in_bytes: u64,
}

impl LogFile {
    fn init(path: PathBuf, read_only: bool, index: usize) -> Result<Self, LogFileInitError> {
        let exists = path.exists();

        let mut file = fs::OpenOptions::new()
            .create(!read_only)
            .read(true)
            .append(!read_only)
            .open(&path)?;
        file.try_lock()?;

        if exists {
            let mut header_buf = [0u8; HEADER_LENGTH];
            file.read_exact_at(&mut header_buf, 0)?;

            if !header_buf[0..8].eq(&MAGIC_BYTES) {
                return Err(LogFileInitError::InvalidMagic);
            }

            let version = u16::from_le_bytes(
                header_buf[VERSION_BYTES_START..VERSION_BYTES_START + VERSION_BYTES_LENGTH]
                    .try_into()
                    .unwrap(),
            );
            if version != VERSION_EXPECTED {
                return Err(LogFileInitError::InvalidVersion(version));
            }
        } else {
            file.write_all(&DEFAULT_HEADER)?;
        }

        let size_in_bytes = fs::metadata(&path)?.len();

        tracing::debug!(path = path.to_str(), write = !read_only, "Log file opened");

        Ok(Self {
            file,
            read_only,
            index,
            path,
            size_in_bytes,
        })
    }

    fn append(&mut self, record: &Record) -> io::Result<u64> {
        assert!(!self.read_only);

        let encoding = record.encode();
        let position = self.file.seek(io::SeekFrom::End(0))?;
        self.file.write_all(&encoding)?;
        self.file.sync_data()?;
        self.size_in_bytes += record.encoded_size();

        Ok(position)
    }

    fn populate_index(&self, index: &mut IndexManager) -> Result<(), RecordScanError> {
        let file_size = self.file.metadata()?.len();
        let mut offset = HEADER_LENGTH as u64;
        let mut decode_failures = Vec::new();

        while offset < file_size {
            let bytes = self.scan_record_bytes(offset)?;
            let record = match Record::decode(&bytes) {
                Ok(r) => r,
                Err(err) => {
                    tracing::error!(
                        offset,
                        len = bytes.len(),
                        "Failed to decode record with error={:?}",
                        err
                    );
                    decode_failures.push(RecordDecodeFailure {
                        position: offset,
                        error: err,
                    });
                    offset += bytes.len() as u64;
                    continue;
                }
            };

            match record.op {
                RecordOp::Set => index.add(&record.key, IndexEntry::new(self.index, offset)),
                RecordOp::Del => {
                    index.del(&record.key);
                }
            }
            offset += bytes.len() as u64;
        }

        // TODO: consider if a full on failure makes sense if there are corrupt records
        if !decode_failures.is_empty() {
            return Err(RecordScanError::DecodingFailures(decode_failures));
        }

        Ok(())
    }

    fn scan_record(&self, position: u64) -> Result<Record, RecordScanError> {
        let record = Record::decode(&self.scan_record_bytes(position)?)?;
        Ok(record)
    }

    fn scan_record_bytes(&self, position: u64) -> Result<Vec<u8>, RecordScanError> {
        let mut len_buf = [0u8; 4];
        self.file.read_exact_at(&mut len_buf, position)?;

        let len = u32::from_le_bytes(len_buf);
        if position > self.size_in_bytes || self.size_in_bytes - position < len as u64 {
            return Err(RecordScanError::UnexpectedEOF);
        }

        let mut buffer = vec![0u8; len as usize];
        self.file.read_exact_at(&mut buffer, position)?;

        Ok(buffer)
    }

    fn next_log_index(&self) -> Result<usize, LogFileInitError> {
        self.path
            .file_stem()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse::<usize>().ok())
            .and_then(|index| index.checked_add(1))
            .ok_or_else(|| LogFileInitError::InvalidFileName(self.path.clone()))
    }
}

#[derive(thiserror::Error, Debug)]
pub enum LogManagerInitError {
    #[error(transparent)]
    LogFileInitError(#[from] LogFileInitError),
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
}

#[derive(thiserror::Error, Debug)]
pub enum LogFileInitError {
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
    #[error("lock error: {0:?}")]
    Lock(#[from] fs::TryLockError),
    #[error("invalid magic")]
    InvalidMagic,
    #[error("invalid version '{0}'")]
    InvalidVersion(u16),
    #[error("invalid log file name: {0:?}")]
    InvalidFileName(PathBuf),
}

#[derive(thiserror::Error, Debug)]
pub enum RecordScanError {
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
    #[error("decode error: {0:?}")]
    Decoding(#[from] RecordDecodeError),
    #[error("failed to decode record(s): {0:?}")]
    DecodingFailures(Vec<RecordDecodeFailure>),
    #[error("invalid log file index: {0:?}")]
    InvalidLogIndex(usize),
    #[error("Unexpected EOF")]
    UnexpectedEOF,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordDecodeFailure {
    pub position: u64,
    pub error: RecordDecodeError,
}

#[cfg(test)]
mod test_log_file {
    use std::{
        assert_matches,
        fs::{File, OpenOptions},
    };

    use crate::{
        index::IndexManager,
        record::{RecordDecodeError, RecordOp},
    };

    use super::*;
    use tempfile::{TempDir, tempdir};

    const LOG: &str = "000000.log";
    const LOG_INDEX: usize = 3;

    fn get_dir() -> TempDir {
        tempdir().expect("Failed to create temporary dir")
    }

    fn create_empty_log(dir: &TempDir) {
        let mut file = File::create(dir.path().join(LOG)).expect("Failed to create empty log");
        file.write_all(&DEFAULT_HEADER)
            .expect("Failed to write default header to log");
    }

    fn create_log(dir: &TempDir, read_only: bool) -> LogFile {
        LogFile::init(dir.path().join(LOG), read_only, LOG_INDEX).expect("Failed to initialize log")
    }

    #[test]
    fn it_creates_new_log_when_initializing() {
        let dir = get_dir();
        let path = dir.path().join(LOG);
        let log = create_log(&dir, false);
        assert!(path.exists());
        assert_eq!(log.index, LOG_INDEX);

        drop(log);
        let log = create_log(&dir, true);
        assert_eq!(log.index, LOG_INDEX);
    }

    #[test]
    fn it_fails_to_initialize_when_log_file_is_locked() {
        let dir = get_dir();
        let path = dir.path().join(LOG);
        let log = create_log(&dir, false);
        assert!(path.exists());

        let result = LogFile::init(dir.path().join(LOG), true, LOG_INDEX);
        assert_matches!(result, Err(LogFileInitError::Lock(_)));

        drop(log);
    }

    #[test]
    fn it_opens_existing_log_when_initializing() {
        let dir = get_dir();
        create_empty_log(&dir);
        let log = create_log(&dir, true);
        assert_eq!(log.index, LOG_INDEX);
    }

    #[test]
    fn it_fails_opening_existing_log_with_invalid_magic() {
        let dir = get_dir();
        let mut file = File::create(dir.path().join(LOG)).expect("Failed to create empty log");
        let mut header = DEFAULT_HEADER;
        header[0] = 0xFF;
        file.write_all(&header)
            .expect("Failed to write header to log");

        let result = LogFile::init(dir.path().join(LOG), true, LOG_INDEX);
        assert_matches!(result, Err(LogFileInitError::InvalidMagic));
    }

    #[test]
    fn it_fails_opening_existing_log_with_invalid_version() {
        let dir = get_dir();
        let mut file = File::create(dir.path().join(LOG)).expect("Failed to create empty log");
        let mut header = DEFAULT_HEADER;
        header[VERSION_BYTES_START] = 0xFF;
        file.write_all(&header)
            .expect("Failed to write header to log");

        let result = LogFile::init(dir.path().join(LOG), true, LOG_INDEX);
        assert_matches!(result, Err(LogFileInitError::InvalidVersion(255)));
    }

    #[test]
    fn it_appends() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let record = Record::new("hello", "world", RecordOp::Set).unwrap();

        let pos1 = log.append(&record).expect("Failed to append record");
        assert_eq!(pos1, HEADER_LENGTH as u64);
        let record_scan = log.scan_record(pos1).expect("Failed to scan record");
        assert_eq!(record, record_scan);
    }

    #[test]
    fn it_appends_and_retrieves_multiple_records() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let record1 = Record::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = Record::new("hello2", "world2", RecordOp::Set).unwrap();
        let record3 = Record::new("hello3", "", RecordOp::Set).unwrap();

        let pos1 = log.append(&record1).expect("Failed to append record1");
        let pos2 = log.append(&record2).expect("Failed to append record2");
        let pos3 = log.append(&record3).expect("Failed to append record3");

        assert_eq!(pos1, HEADER_LENGTH as u64);
        assert_eq!(pos2, (HEADER_LENGTH + record1.encode().len()) as u64);
        assert_eq!(
            pos3,
            (HEADER_LENGTH + record1.encode().len() + record2.encode().len()) as u64
        );

        let record1_scan = log.scan_record(pos1).expect("Failed to scan record1");
        let record2_scan = log.scan_record(pos2).expect("Failed to scan record2");
        let record3_scan = log.scan_record(pos3).expect("Failed to scan record3");
        assert_eq!(record1, record1_scan);
        assert_eq!(record2, record2_scan);
        assert_eq!(record3, record3_scan);
    }

    #[test]
    fn it_populates_index_with_multiple_records() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let record1 = Record::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = Record::new("hello2", "", RecordOp::Set).unwrap();
        let record3 = Record::new("hello3", "world3", RecordOp::Set).unwrap();

        let pos1 = log.append(&record1).expect("Failed to append record1");
        let pos2 = log.append(&record2).expect("Failed to append record2");
        let pos3 = log.append(&record3).expect("Failed to append record3");

        let mut index = IndexManager::new();
        log.populate_index(&mut index)
            .expect("Failed to populate index");

        for (record, pos) in [(&record1, pos1), (&record2, pos2), (&record3, pos3)] {
            let entry = index
                .get(&record.key)
                .expect("Failed to find record in index");
            assert_eq!(entry.log_index, LOG_INDEX);
            assert_eq!(entry.pos, pos);
        }
    }

    #[test]
    fn it_keeps_the_latest_index_entry_for_duplicate_keys() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let first = Record::new("hello", "world", RecordOp::Set).unwrap();
        let second = Record::new("hello", "mars", RecordOp::Set).unwrap();

        log.append(&first).expect("Failed to append first record");
        let second_pos = log.append(&second).expect("Failed to append second record");

        let mut index = IndexManager::new();
        log.populate_index(&mut index)
            .expect("Failed to populate index");

        let entry = index.get("hello").expect("Failed to find record in index");
        assert_eq!(entry.log_index, LOG_INDEX);
        assert_eq!(entry.pos, second_pos);
    }

    #[test]
    fn it_removes_deleted_keys_when_populating_index() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let set = Record::new("hello", "world", RecordOp::Set).unwrap();
        let del = Record::new("hello", "", RecordOp::Del).unwrap();

        log.append(&set).expect("Failed to append set record");
        log.append(&del).expect("Failed to append delete record");

        let mut index = IndexManager::new();
        log.populate_index(&mut index)
            .expect("Failed to populate index");

        assert!(index.get("hello").is_none());
    }

    #[test]
    fn it_rejects_invalid_record_positions() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let record = Record::new("hello", "world", RecordOp::Set).unwrap();
        let pos = log.append(&record).expect("Failed to append record");

        let result = log.scan_record(pos + 1);
        assert_matches!(result, Err(_));
    }

    #[test]
    fn it_fails_populating_index_when_records_are_corrupt() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let record1 = Record::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = Record::new("hello2", "", RecordOp::Set).unwrap();
        let record3 = Record::new("hello3", "world3", RecordOp::Set).unwrap();

        let pos1 = log.append(&record1).expect("Failed to append record1");
        let pos2 = log.append(&record2).expect("Failed to append record2");
        let pos3 = log.append(&record3).expect("Failed to append record3");

        // Close the log and modify the checksums of record1 and record3
        drop(log);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.path().join(LOG))
            .expect("Failed to open log file");

        let corrupt = |position: u64| {
            let mut byte = [0u8; 1];
            file.read_exact_at(&mut byte, position)
                .expect("Failed to read log byte");
            byte[0] ^= 0xFF;
            file.write_at(&byte, position)
                .expect("Failed to corrupt log byte");
        };

        corrupt(pos2 - 1);
        corrupt(pos3 + record3.encode().len() as u64 - 1);
        drop(file);

        let log =
            LogFile::init(dir.path().join(LOG), true, LOG_INDEX).expect("Failed to reopen log");
        let mut index = IndexManager::new();

        let result = log.populate_index(&mut index);
        assert_matches!(
            result,
            Err(RecordScanError::DecodingFailures(failures))
                if failures.len() == 2
                    && failures[0].position == pos1
                    && failures[0].error == RecordDecodeError::ChecksumMismatch
                    && failures[1].position == pos3
                    && failures[1].error == RecordDecodeError::ChecksumMismatch
        );
    }
}

#[cfg(test)]
mod test_log_manager {
    use crate::{index::IndexManager, record::RecordOp};

    use super::*;
    use tempfile::{TempDir, tempdir};

    fn get_dir() -> TempDir {
        tempdir().expect("Failed to create temporary dir")
    }

    fn create_manager(dir: &TempDir, max_log_file_size: u64) -> LogManager {
        LogManager::init(
            LogConfig::builder()
                .data_dir(
                    dir.path()
                        .to_str()
                        .expect("Failed to stringify temp dir path")
                        .to_string(),
                )
                .max_log_file_size(max_log_file_size)
                .build(),
        )
        .expect("Failed to create LogManager")
    }

    fn create_records() -> Vec<Record> {
        vec![
            Record::new("key1", "value1", RecordOp::Set).unwrap(),
            Record::new("key2", "value2", RecordOp::Set).unwrap(),
            Record::new("key3", "value3", RecordOp::Set).unwrap(),
            Record::new("key4", "value4", RecordOp::Set).unwrap(),
            Record::new("key5", "value5", RecordOp::Set).unwrap(),
        ]
    }

    fn create_empty_log(dir: &TempDir, name: &str) {
        let log_dir = dir.path().join("logs");
        fs::create_dir_all(&log_dir).expect("Failed to create log dir");
        let mut file = fs::File::create(log_dir.join(name)).expect("Failed to create log file");
        file.write_all(&DEFAULT_HEADER)
            .expect("Failed to write default header to log");
    }

    const MAX_LOG_FILE_SIZE: u64 = 100;

    fn expected_locations(records: &[Record]) -> [(usize, u64); 5] {
        [
            (0, HEADER_LENGTH as u64),
            (0, HEADER_LENGTH as u64 + records[0].encoded_size()),
            (
                0,
                HEADER_LENGTH as u64 + records[0].encoded_size() + records[1].encoded_size(),
            ),
            (1, HEADER_LENGTH as u64),
            (1, HEADER_LENGTH as u64 + records[3].encoded_size()),
        ]
    }

    fn assert_index_entry(index: &IndexManager, key: &str, log_index: usize, pos: u64) {
        let entry = index
            .get(key)
            .expect("Failed to find key in generated index");
        assert_eq!(entry.log_index, log_index);
        assert_eq!(entry.pos, pos);
    }

    #[test]
    fn it_creates_new_log_files_when_appending_records() {
        let dir = get_dir();
        let records = create_records();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for record in &records {
            manager.append(record).expect("Failed to append record");
        }

        let log_dir = dir.path().join("logs");
        assert!(log_dir.join("000000.log").is_file());
        assert!(log_dir.join("000001.log").is_file());
        assert!(!log_dir.join("000002.log").exists());

        let index = manager.generate_index().expect("Failed to generate index");

        for (record, (log_index, pos)) in records.iter().zip(expected_locations(&records)) {
            assert_index_entry(&index, &record.key, log_index, pos);
        }
        assert!(index.get("missing").is_none());
    }

    #[test]
    fn it_names_the_next_log_after_the_active_log_file() {
        let dir = get_dir();
        create_empty_log(&dir, "000005.log");

        let mut manager = create_manager(&dir, 40);
        let first = Record::new("first", "one", RecordOp::Set).unwrap();
        let second = Record::new("second", "two", RecordOp::Set).unwrap();

        let first_entry = manager
            .append(&first)
            .expect("Failed to append first record");
        let second_entry = manager
            .append(&second)
            .expect("Failed to append second record");

        assert_eq!(first_entry.log_index, 1);
        assert_eq!(second_entry.log_index, 2);

        let log_dir = dir.path().join("logs");
        assert!(log_dir.join("000005.log").is_file());
        assert!(log_dir.join("000006.log").is_file());
        assert!(log_dir.join("000007.log").is_file());
        assert!(!log_dir.join("000001.log").exists());
        assert!(!log_dir.join("000002.log").exists());
        assert!(!log_dir.join("000003.log").exists());
        assert!(!log_dir.join("000004.log").exists());
    }

    #[test]
    fn it_generates_index_after_reopening_log_files() {
        let dir = get_dir();
        let records = create_records();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for record in &records {
            manager.append(record).expect("Failed to append record");
        }
        drop(manager);

        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);
        let index = manager.generate_index().expect("Failed to generate index");

        for (record, (log_index, pos)) in records.iter().zip(expected_locations(&records)) {
            assert_index_entry(&index, &record.key, log_index, pos);
        }
    }

    #[test]
    fn it_appends_and_scans_a_record_after_reopening_log_files() {
        let dir = get_dir();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for record in &create_records() {
            manager.append(record).expect("Failed to append record");
        }
        drop(manager);

        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);
        let record = Record::new("after-reopen", "appended", RecordOp::Set).unwrap();

        let entry = manager
            .append(&record)
            .expect("Failed to append record after reopening");
        let fetched = manager
            .scan_record(entry.log_index, entry.pos)
            .expect("Failed to scan record appended after reopening");

        assert_eq!(fetched, record);
    }

    #[test]
    fn it_scans_records_from_inactive_log_files_after_reopening() {
        let dir = get_dir();
        let records = create_records();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for record in &records {
            manager.append(record).expect("Failed to append record");
        }
        drop(manager);

        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for (record, (log_index, pos)) in records.iter().zip(expected_locations(&records)).take(3) {
            assert_eq!(log_index, 0);
            let fetched = manager
                .scan_record(log_index, pos)
                .expect("Failed to scan record from inactive log file");
            assert_eq!(fetched, *record);
        }
    }

    #[test]
    fn it_keeps_the_latest_index_entry_for_duplicate_keys() {
        let dir = get_dir();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        let first = Record::new("key", "first", RecordOp::Set).unwrap();
        let second = Record::new("key", "second", RecordOp::Set).unwrap();

        manager
            .append(&first)
            .expect("Failed to append first record");
        let latest = manager
            .append(&second)
            .expect("Failed to append second record");

        let index = manager.generate_index().expect("Failed to generate index");
        assert_index_entry(&index, "key", latest.log_index, latest.pos);
    }

    #[test]
    fn it_omits_deleted_keys_from_generated_index() {
        let dir = get_dir();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        let set = Record::new("key", "value", RecordOp::Set).unwrap();
        let del = Record::new("key", "", RecordOp::Del).unwrap();

        manager.append(&set).expect("Failed to append set record");
        manager
            .append(&del)
            .expect("Failed to append delete record");

        let index = manager.generate_index().expect("Failed to generate index");
        assert!(index.get("key").is_none());
    }

    #[test]
    fn it_fetches_records_by_log_index_and_pos() {
        let dir = get_dir();
        let records = create_records();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for record in &records {
            manager.append(record).expect("Failed to append record");
        }

        let expected_locations = expected_locations(&records);

        for (record, (log_index, pos)) in records.iter().zip(expected_locations) {
            let fetched = manager
                .scan_record(log_index, pos)
                .expect("Failed to scan record");
            assert_eq!(fetched, *record);
        }
    }
}

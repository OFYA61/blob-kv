use std::{
    fs,
    io::{self, Seek, Write},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
};

use bon::Builder;

use crate::{
    engine::IndexEntry,
    record::{Record, RecordDecodeError},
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
                name.len() == 10
                    && name.to_string_lossy().ends_with(".log")
                    && name.to_string_lossy()[..6]
                        .chars()
                        .all(|c| c.is_ascii_digit())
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
        let active_log_index = log_file_names.len();

        tracing::info!(name = active_log_file_name, "Opening active log file");
        let active_log = LogFile::init(log_dir.join(&active_log_file_name), false)?;
        let mut inactive_logs = Vec::with_capacity(log_file_names.len());
        for file_name in &log_file_names {
            tracing::info!(name = file_name, "Opening inactive log file");
            inactive_logs.push(LogFile::init(log_dir.join(file_name), true)?);
        }

        tracing::info!(dir = config.data_dir, "LogManager initialization complete");
        Ok(Self {
            active_log,
            inactive_logs,
            active_log_index,
            config,
        })
    }

    pub fn scan_full(&self) -> Result<Vec<RecordIndex>, RecordScanError> {
        tracing::info!(dir = self.config.data_dir, "Initiating full log scan");

        let mut records = Vec::new();
        for (index, log_file) in self.inactive_logs.iter().enumerate() {
            tracing::info!(
                log_file_index = index,
                path = log_file.path.to_str(),
                "Scanning inactive log file"
            );
            let log_records = log_file.scan_full()?;
            for record_wrap in log_records {
                let record_index = RecordIndex::from_wrap(record_wrap, index);
                records.push(record_index);
            }
        }

        tracing::info!(
            path = self.active_log.path.to_str(),
            "Scanning active log file"
        );
        let log_records = self.active_log.scan_full()?;
        for record_wrap in log_records {
            let record_index = RecordIndex::from_wrap(record_wrap, self.active_log_index);
            records.push(record_index);
        }

        tracing::info!(dir = self.config.data_dir, "Full log scan complete");
        Ok(records)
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

            self.active_log_index += 1;
            let log_path = PathBuf::from(&self.config.data_dir)
                .join("logs")
                .join(format!("{:06}.log", self.active_log_index));
            tracing::info!(log_path = log_path.to_str(), "Creating new active log file");
            let new_active_log = LogFile::init(PathBuf::from(&log_path), false)?;
            tracing::info!(log_path = log_path.to_str(), "New active log file created");

            self.active_log.file.unlock()?;
            let old_active_log_path = self.active_log.path.clone();
            self.active_log = new_active_log;

            tracing::info!(
                path = old_active_log_path.to_str(),
                "Marking current log as inactive"
            );
            let new_inactive_log = LogFile::init(old_active_log_path, true)?;
            self.inactive_logs.push(new_inactive_log);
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
    read_only: bool,
    size_in_bytes: u64,
}

impl LogFile {
    fn init(path: PathBuf, read_only: bool) -> Result<Self, LogFileInitError> {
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
            path,
            size_in_bytes,
        })
    }

    fn append(&mut self, record: &Record) -> io::Result<u64> {
        assert!(!self.read_only);

        let encoding = record.encode();
        let position = self.file.seek(io::SeekFrom::End(0))?;
        self.file.write_all(&encoding)?;

        self.size_in_bytes += record.encoded_size();

        Ok(position)
    }

    fn scan_full(&self) -> Result<Vec<RecordWrap>, RecordScanError> {
        let file_size = self.file.metadata()?.len();
        let mut offset = HEADER_LENGTH as u64;
        let mut records = Vec::new();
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

            records.push(RecordWrap {
                record,
                pos: offset,
            });
            offset += bytes.len() as u64;
        }

        if !decode_failures.is_empty() {
            return Err(RecordScanError::DecodingFailures(decode_failures));
        }

        Ok(records)
    }

    fn scan_record(&self, position: u64) -> Result<Record, RecordScanError> {
        let record = Record::decode(&self.scan_record_bytes(position)?)?;
        Ok(record)
    }

    fn scan_record_bytes(&self, position: u64) -> Result<Vec<u8>, RecordScanError> {
        let mut len_buf = [0u8; 4];
        self.file.read_exact_at(&mut len_buf, position)?;

        let len = u32::from_le_bytes(len_buf);
        let mut buffer = vec![0u8; len as usize];
        self.file.read_exact_at(&mut buffer, position)?;

        Ok(buffer)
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordDecodeFailure {
    pub position: u64,
    pub error: RecordDecodeError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordIndex {
    pub record: Record,
    pub log_index: usize,
    pub pos: u64,
}

impl RecordIndex {
    fn from_wrap(wrap: RecordWrap, log_index: usize) -> Self {
        Self {
            record: wrap.record,
            log_index,
            pos: wrap.pos,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecordWrap {
    record: Record,
    pos: u64,
}

#[cfg(test)]
mod test_log_file {
    use std::{
        assert_matches,
        fs::{File, OpenOptions},
    };

    use crate::record::{RecordDecodeError, RecordOp};

    use super::*;
    use tempfile::{TempDir, tempdir};

    const LOG: &str = "000000.log";

    fn get_dir() -> TempDir {
        tempdir().expect("Failed to create temporary dir")
    }

    fn create_empty_log(dir: &TempDir) {
        let mut file = File::create(dir.path().join(LOG)).expect("Failed to create empty log");
        file.write_all(&DEFAULT_HEADER)
            .expect("Failed to write default header to log");
    }

    #[test]
    fn it_creates_new_log_when_initializing() {
        let dir = get_dir();
        let path = dir.path().join(LOG);
        let log = LogFile::init(dir.path().join(LOG), false).expect("Failed to create log");
        assert!(path.exists());

        drop(log);
        let _ = LogFile::init(dir.path().join(LOG), true).expect("Failed to reopen log");
    }

    #[test]
    fn it_fails_to_initialize_when_log_file_is_locked() {
        let dir = get_dir();
        let path = dir.path().join(LOG);
        let log = LogFile::init(dir.path().join(LOG), false).expect("Failed to create log");
        assert!(path.exists());

        let result = LogFile::init(dir.path().join(LOG), true);
        assert_matches!(result, Err(LogFileInitError::Lock(_)));

        drop(log);
    }

    #[test]
    fn it_opens_existing_log_when_initializing() {
        let dir = get_dir();
        create_empty_log(&dir);
        let _ = LogFile::init(dir.path().join(LOG), true).expect("Failed to open existing log");
    }

    #[test]
    fn it_fails_opening_existing_log_with_invalid_magic() {
        let dir = get_dir();
        let mut file = File::create(dir.path().join(LOG)).expect("Failed to create empty log");
        let mut header = DEFAULT_HEADER;
        header[0] = 0xFF;
        file.write_all(&header)
            .expect("Failed to write header to log");

        let result = LogFile::init(dir.path().join(LOG), true);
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

        let result = LogFile::init(dir.path().join(LOG), true);
        assert_matches!(result, Err(LogFileInitError::InvalidVersion(255)));
    }

    #[test]
    fn it_appends() {
        let dir = get_dir();
        let mut log = LogFile::init(dir.path().join(LOG), false).expect("Failed to create log");

        let record = Record::new("hello", "world", RecordOp::Set).unwrap();

        let pos1 = log.append(&record).expect("Failed to append record");
        assert_eq!(pos1, HEADER_LENGTH as u64);
        let record_scan = log.scan_record(pos1).expect("Failed to scan record");
        assert_eq!(record, record_scan);
    }

    #[test]
    fn it_appends_and_retrieves_multiple_records() {
        let dir = get_dir();
        let mut log = LogFile::init(dir.path().join(LOG), false).expect("Failed to create log");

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
    fn it_scans_multiple_records() {
        let dir = get_dir();
        let mut log = LogFile::init(dir.path().join(LOG), false).expect("Failed to create log");

        let record1 = Record::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = Record::new("hello2", "", RecordOp::Set).unwrap();
        let record3 = Record::new("hello3", "world3", RecordOp::Set).unwrap();

        let pos1 = log.append(&record1).expect("Failed to append record1");
        let pos2 = log.append(&record2).expect("Failed to append record2");
        let pos3 = log.append(&record3).expect("Failed to append record3");

        let scan = log.scan_full().expect("Failed to scan records");
        assert_eq!(scan.len(), 3);
        assert_eq!(scan[0].record, record1);
        assert_eq!(scan[0].pos, pos1);
        assert_eq!(scan[1].record, record2);
        assert_eq!(scan[1].pos, pos2);
        assert_eq!(scan[2].record, record3);
        assert_eq!(scan[2].pos, pos3);
    }

    #[test]
    fn it_rejects_invalid_record_positions() {
        let dir = get_dir();
        let mut log = LogFile::init(dir.path().join(LOG), false).expect("Failed to create log");

        let record = Record::new("hello", "world", RecordOp::Set).unwrap();
        let pos = log.append(&record).expect("Failed to append record");

        let result = log.scan_record(pos + 1);
        assert_matches!(result, Err(_));
    }

    #[test]
    fn it_fails_scanning_when_records_are_corrupt() {
        let dir = get_dir();
        let mut log = LogFile::init(dir.path().join(LOG), false).expect("Failed to create log");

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

        let log = LogFile::init(dir.path().join(LOG), true).expect("Failed to reopne log");

        let result = log.scan_full();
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
    use crate::record::RecordOp;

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

        let indexed_records = manager.scan_full().expect("Failed to scan records");
        let expected_locations = expected_locations(&records);

        assert_eq!(indexed_records.len(), records.len());
        for ((indexed, record), (log_index, pos)) in
            indexed_records.iter().zip(&records).zip(expected_locations)
        {
            assert_eq!(indexed.record, *record);
            assert_eq!(indexed.log_index, log_index);
            assert_eq!(indexed.pos, pos);
        }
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

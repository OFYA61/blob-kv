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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RotatedLog {
    pub index: usize,
    pub path: PathBuf,
}

pub struct AppendResult {
    pub index_entry: IndexEntry,
    /// Populated when the active log was rotated during the append.
    #[allow(dead_code)] // TODO: Remove in follow up changes when generating hint file
    pub rotated_log: Option<RotatedLog>,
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

    pub fn append(&mut self, record: &Record) -> Result<AppendResult, LogFileInitError> {
        tracing::debug!(
            key = record.key.as_str(),
            op = record.op.to_string(),
            "Record append initiated"
        );

        let rotated_log;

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

            rotated_log = Some(RotatedLog {
                index: new_inactive_log.index,
                path: new_inactive_log.path.clone(),
            });

            self.inactive_logs.push(new_inactive_log);
            self.active_log_index += 1;
        } else {
            rotated_log = None;
        }

        let pos = self.active_log.append(record)?;
        tracing::debug!(
            key = record.key.as_str(),
            op = record.op.to_string(),
            "Record appended"
        );

        Ok(AppendResult {
            index_entry: IndexEntry::new(self.active_log_index, pos),
            rotated_log,
        })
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
#[path = "log_test.rs"]
mod log_test;

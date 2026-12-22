use std::{
    fs,
    io::{self, Seek, Write},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    thread,
};

use bon::Builder;

use crate::{
    index::{IndexEntry, IndexManager},
    record::{HintRecord, LogRecord, RecordCreateError, RecordDecodeError, RecordOp},
};

const LOG_FILE_HEADER_LENGTH: usize = 16; // last 6 bytes are reserved
const LOG_FILE_MAGIC_BYTES: [u8; 8] = [0x52, 0x55, 0x53, 0x54, 0x4B, 0x56, 0x44, 0x42];
const LOG_FILE_VERSION_BYTES_START: usize = LOG_FILE_MAGIC_BYTES.len();
const LOG_FILE_VERSION_BYTES_LENGTH: usize = 2;
const LOG_FILE_VERSION_EXPECTED: u16 = 1;
pub const LOG_FILE_DEFAULT_MAX_SIZE: u64 = 256 * 1024 * 1024;
const HINT_FILE_SUFFIX: &str = ".hint";
const HINT_FILE_PENDING_SUFFIX: &str = ".hint.tmp";
const LOG_FILE_DEFAULT_HEADER: [u8; LOG_FILE_HEADER_LENGTH] = {
    let mut header = [0u8; LOG_FILE_HEADER_LENGTH];

    let mut i = 0;
    while i < LOG_FILE_MAGIC_BYTES.len() {
        header[i] = LOG_FILE_MAGIC_BYTES[i];
        i += 1;
    }

    let version = LOG_FILE_VERSION_EXPECTED.to_le_bytes();

    i = 0;
    while i < LOG_FILE_VERSION_BYTES_LENGTH {
        header[LOG_FILE_VERSION_BYTES_START + i] = version[i];
        i += 1;
    }

    header
};

#[derive(Debug, Clone, Builder)]
pub struct LogConfig {
    log_dir: PathBuf,
    max_log_file_size: u64,
}

pub struct AppendResult {
    pub index_entry: IndexEntry,
}

pub struct LogManager {
    active_log: LogFile,
    inactive_logs: Vec<LogFile>,
    active_log_index: usize,
    config: LogConfig,
}

impl LogManager {
    pub fn init(config: LogConfig) -> Result<Self, LogManagerInitError> {
        tracing::info!(log_dir = config.log_dir.to_str(), "Initializing LogManager");

        tracing::info!(
            log_dir = config.log_dir.to_str(),
            "Creating log dir if it's not present"
        );
        fs::create_dir_all(&config.log_dir)?;

        let mut log_file_names: Vec<String> = fs::read_dir(&config.log_dir)?
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();

                if name.ends_with(HINT_FILE_PENDING_SUFFIX) {
                    remove_pending_hint_file(&entry.path());
                    return false;
                }

                if name.ends_with(HINT_FILE_SUFFIX) {
                    return false;
                }

                let keep = name.len() == 10
                    && name.ends_with(".log")
                    && name[..6].chars().all(|c| c.is_ascii_digit());

                if !keep {
                    tracing::error!(file = name.as_ref(), "Invalid log file name format");
                }

                keep
            })
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        log_file_names.sort();
        tracing::info!(
            log_dir = config.log_dir.to_str(),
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
            inactive_logs.push(LogFile::init(config.log_dir.join(file_name), true, index)?);
        }

        tracing::info!(name = active_log_file_name, "Opening active log file");
        let active_log_index = log_file_names.len();
        let active_log = LogFile::init(
            config.log_dir.join(&active_log_file_name),
            false,
            active_log_index,
        )?;

        tracing::info!(
            log_dir = config.log_dir.to_str(),
            "LogManager initialization complete"
        );
        Ok(Self {
            active_log,
            inactive_logs,
            active_log_index,
            config,
        })
    }

    pub fn generate_index(&self) -> Result<IndexManager, RecordScanError> {
        tracing::info!(
            log_dir = self.config.log_dir.to_str(),
            "Initiating full log scan"
        );

        let mut index_manager = IndexManager::new();

        for (index, log_file) in self.inactive_logs.iter().enumerate() {
            tracing::info!(
                log_file_index = index,
                path = log_file.path.to_str(),
                "Scanning inactive log file"
            );
            log_file.populate_index(&mut index_manager, false)?;
        }

        tracing::info!(
            path = self.active_log.path.to_str(),
            "Scanning active log file"
        );
        self.active_log.populate_index(&mut index_manager, false)?;

        tracing::info!(
            log_dir = self.config.log_dir.to_str(),
            "Full log scan complete"
        );
        Ok(index_manager)
    }

    pub fn scan_record(&self, log_index: usize, pos: u64) -> Result<LogRecord, RecordScanError> {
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

    pub fn append(&mut self, record: &LogRecord) -> Result<AppendResult, RecordAppendError> {
        tracing::debug!(
            key = record.key.as_str(),
            op = record.op.to_string(),
            "Record append initiated"
        );

        if self.config.max_log_file_size
            < record.encoded_size() + self.active_log.file.size_in_bytes
        {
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
            self.active_log = new_active_log;
            let new_inactive_log = LogFile::init(old_active_log_path, true, self.active_log_index)?;

            HintFile::generate_hint_file_for_log(&new_inactive_log);
            self.inactive_logs.push(new_inactive_log);
            self.active_log_index += 1;
        }

        let pos = self.active_log.append(record)?;
        tracing::debug!(
            key = record.key.as_str(),
            op = record.op.to_string(),
            "Record appended"
        );

        Ok(AppendResult {
            index_entry: IndexEntry::new(self.active_log_index, pos),
        })
    }
}

#[derive(Debug)]
struct LogFile {
    file: File,
    path: PathBuf,
    index: usize,
    read_only: bool,
}

impl LogFile {
    fn init(path: PathBuf, read_only: bool, index: usize) -> Result<Self, LogFileInitError> {
        let exists = path.exists();

        let mut file = File::open(&path, read_only)?;

        if exists {
            let mut header_buf = [0u8; LOG_FILE_HEADER_LENGTH];
            file.read_exact_at(&mut header_buf, 0)?;

            if !header_buf[0..8].eq(&LOG_FILE_MAGIC_BYTES) {
                return Err(LogFileInitError::InvalidMagic);
            }

            let version = u16::from_le_bytes(
                header_buf[LOG_FILE_VERSION_BYTES_START
                    ..LOG_FILE_VERSION_BYTES_START + LOG_FILE_VERSION_BYTES_LENGTH]
                    .try_into()
                    .unwrap(),
            );
            if version != LOG_FILE_VERSION_EXPECTED {
                return Err(LogFileInitError::InvalidVersion(version));
            }
        } else {
            file.append_buf(&LOG_FILE_DEFAULT_HEADER)?;
        }

        tracing::debug!(path = path.to_str(), write = !read_only, "Log file opened");

        Ok(Self {
            file,
            read_only,
            index,
            path,
        })
    }

    fn append(&mut self, record: &LogRecord) -> io::Result<u64> {
        assert!(!self.read_only);
        let position = self.file.append_buf(&record.encode())?;
        Ok(position)
    }

    fn populate_index(
        &self,
        index: &mut IndexManager,
        skip_hint_file: bool,
    ) -> Result<(), RecordScanError> {
        if !skip_hint_file {
            match HintFile::open_for_log_file(self) {
                Ok(Some(file)) => match file.get_index() {
                    Ok(hint_index) => {
                        index.merge(hint_index);
                        tracing::info!(
                            log_path = self.path.to_str(),
                            "Got index from hint file generated for the log"
                        );
                        return Ok(());
                    }
                    Err(err) => {
                        tracing::error!(
                            log_path = self.path.to_str(),
                            ?err,
                            "Error while reading index from hint file, falling back to reading it from the log file"
                        );
                    }
                },
                Ok(None) => {
                    tracing::debug!(
                        log_path = self.path.to_str(),
                        "No hint file found for log, reading log file"
                    );
                }
                Err(err) => {
                    tracing::debug!(
                        log_path = self.path.to_str(),
                        ?err,
                        "Failed to open hint file for log, reading log file"
                    );
                }
            };
        }

        let file_size = self.file.size_in_bytes;
        let mut offset = LOG_FILE_HEADER_LENGTH as u64;
        let mut decode_failures = Vec::new();

        while offset < file_size {
            let bytes = self.file.scan_record_bytes_at(offset)?;
            let record = match LogRecord::decode(&bytes) {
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

    fn scan_record(&self, pos: u64) -> Result<LogRecord, RecordScanError> {
        let record = LogRecord::decode(&self.file.scan_record_bytes_at(pos)?)?;
        Ok(record)
    }

    fn next_log_index(&self) -> Result<usize, LogFileInitError> {
        self.path
            .file_stem()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse::<usize>().ok())
            .and_then(|index| index.checked_add(1))
            .ok_or_else(|| LogFileInitError::InvalidFileName(self.path.clone()))
    }

    fn get_hint_file_path(&self) -> Result<PathBuf, HintFileNameDeductionFromLogError> {
        self.get_file_path_with_suffix(HINT_FILE_SUFFIX)
    }

    fn get_pending_hint_file_path(&self) -> Result<PathBuf, HintFileNameDeductionFromLogError> {
        self.get_file_path_with_suffix(HINT_FILE_PENDING_SUFFIX)
    }

    fn get_file_path_with_suffix(
        &self,
        suffix: &str,
    ) -> Result<PathBuf, HintFileNameDeductionFromLogError> {
        let log_dir = match self.path.parent() {
            Some(path) => path,
            None => {
                tracing::error!("Log file has no parent folder");
                return Err(HintFileNameDeductionFromLogError::LogHasNoParentFolder);
            }
        };

        let file_stem = match self.path.file_stem() {
            Some(stem) => stem,
            None => {
                tracing::error!("Failed to get log file stem");
                return Err(HintFileNameDeductionFromLogError::FailedToGetLogFileStem);
            }
        };

        let file_name = format!("{}{}", file_stem.to_string_lossy(), suffix);
        Ok(log_dir.join(file_name))
    }
}

#[derive(Debug)]
struct HintFile {
    file: File,
    path: PathBuf,
    index: usize,
}

impl HintFile {
    fn create_for_log_file(log_file: &LogFile) -> Result<Self, HintFileOpenError> {
        let path = log_file.get_hint_file_path()?;
        let pending_path = log_file.get_pending_hint_file_path()?;
        let file = File::create(&pending_path)?;
        let index = log_file.index;
        Ok(Self { file, path, index })
    }

    fn open_for_log_file(log_file: &LogFile) -> Result<Option<Self>, HintFileOpenError> {
        let path = log_file.get_hint_file_path()?;
        if !path.exists() {
            return Ok(None);
        }
        let file = File::open(&path, true)?;
        let index = log_file.index;
        Ok(Some(Self { file, path, index }))
    }

    #[cfg(test)]
    fn open(path: &PathBuf, index: usize) -> Result<Self, HintFileOpenError> {
        let file = File::open(path, true)?;
        Ok(Self {
            file,
            path: path.clone(),
            index,
        })
    }

    /// Publishes a fully written hint file under its final name.
    fn finalize(mut self) -> Result<(), HintFileOpenError> {
        self.file.rename(&self.path)?;
        Ok(())
    }

    fn get_index(&self) -> Result<IndexManager, RecordScanError> {
        let mut index = IndexManager::new();

        let file_size = self.file.size_in_bytes;
        let mut offset = 0;

        while offset < file_size {
            let bytes = self.file.scan_record_bytes_at(offset)?;
            let record = HintRecord::decode(&bytes)?;

            index.add(&record.key, IndexEntry::new(self.index, record.pos));
            offset += bytes.len() as u64;
        }

        Ok(index)
    }

    /// Generates a `HintFile` for the given log async
    fn generate_hint_file_for_log(rotated_log: &LogFile) {
        let log_path = rotated_log.path.clone();
        let log_index = rotated_log.index;

        let _ = thread::spawn(move || {
            tracing::info!(
                log = log_path.to_str(),
                "Generating hint file for rotated log"
            );

            match Self::write_hint_file(&log_path, log_index) {
                Ok(()) => tracing::info!(
                    log = log_path.to_str(),
                    "Generated hint file for rotated log"
                ),
                Err(err) => tracing::error!(
                    log = log_path.to_str(),
                    error = ?err,
                    "Failed to generate hint file for rotated log"
                ),
            }
        });
    }

    fn write_hint_file(log_path: &Path, log_index: usize) -> Result<(), HintFileGenerationError> {
        let log = LogFile::init(log_path.to_path_buf(), true, log_index)?;
        let pending_path = log.get_pending_hint_file_path()?;

        let result = (move || -> Result<(), HintFileGenerationError> {
            let mut hint_file = HintFile::create_for_log_file(&log)?;
            let mut index = IndexManager::new();
            log.populate_index(&mut index, true)?;

            for (key, entry) in &index {
                let record = HintRecord::new(key, entry.pos)?;
                hint_file.file.append_buf(&record.encode())?;
            }

            hint_file.finalize()?;
            Ok(())
        })();

        if result.is_err() {
            remove_pending_hint_file(&pending_path);
        }

        result
    }
}

fn remove_pending_hint_file(path: &Path) {
    tracing::warn!(path = path.to_str(), "Removing pending hint file");

    match fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => tracing::warn!(
            path = path.to_str(),
            error = ?err,
            "Failed to remove pending hint file"
        ),
    }
}

#[derive(Debug)]
struct File {
    file: fs::File,
    path: PathBuf,
    size_in_bytes: u64,
}

impl File {
    fn open(path: &PathBuf, read_only: bool) -> io::Result<Self> {
        let file = fs::OpenOptions::new()
            .create(!read_only)
            .read(true)
            .append(!read_only)
            .open(path)?;
        let size_in_bytes = file.metadata()?.len();

        Ok(Self {
            file,
            path: path.clone(),
            size_in_bytes,
        })
    }

    fn create(path: &PathBuf) -> io::Result<Self> {
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(path)?;

        Ok(Self {
            file,
            path: path.clone(),
            size_in_bytes: 0,
        })
    }

    fn rename(&mut self, new_path: &Path) -> io::Result<()> {
        fs::rename(&self.path, new_path)?;
        self.path = new_path.to_path_buf();
        Ok(())
    }

    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        self.file.read_exact_at(buf, offset)
    }

    /// Sets the cursor to the end and writes, returns the starting position of the written buffer
    fn append_buf(&mut self, buf: &[u8]) -> io::Result<u64> {
        let pos = self.file.seek(io::SeekFrom::End(0))?;
        self.write_all(buf)?;
        self.size_in_bytes += buf.len() as u64;
        Ok(pos)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.file.write_all(buf)?;
        self.file.sync_data()?;
        Ok(())
    }

    fn scan_record_bytes_at(&self, pos: u64) -> Result<Vec<u8>, RecordScanError> {
        // Each record in the engine starts with 4 bytes that determine it's length
        let mut len_buf = [0u8; 4];
        self.file.read_exact_at(&mut len_buf, pos)?;

        let len = u32::from_le_bytes(len_buf);
        if pos > self.size_in_bytes || self.size_in_bytes - pos < len as u64 {
            return Err(RecordScanError::UnexpectedEOF);
        }

        let mut buffer = vec![0u8; len as usize];
        self.file.read_exact_at(&mut buffer, pos)?;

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
    #[error("invalid magic")]
    InvalidMagic,
    #[error("invalid version '{0}'")]
    InvalidVersion(u16),
    #[error("invalid log file name: {0:?}")]
    InvalidFileName(PathBuf),
}

#[derive(thiserror::Error, Debug)]
pub enum RecordAppendError {
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    LogFileInitError(#[from] LogFileInitError),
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

#[derive(thiserror::Error, Debug)]
enum HintFileNameDeductionFromLogError {
    #[error("log file has no parent folder")]
    LogHasNoParentFolder,
    #[error("failed to get log file stem")]
    FailedToGetLogFileStem,
}

#[derive(thiserror::Error, Debug)]
enum HintFileOpenError {
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
    #[error("failed to deduct path from log file: {0:?}")]
    PathDeductionFromLog(#[from] HintFileNameDeductionFromLogError),
}

#[derive(thiserror::Error, Debug)]
enum HintFileGenerationError {
    #[error(transparent)]
    LogFileInit(#[from] LogFileInitError),
    #[error(transparent)]
    HintFileOpen(#[from] HintFileOpenError),
    #[error(transparent)]
    PathDeductionFromLog(#[from] HintFileNameDeductionFromLogError),
    #[error(transparent)]
    RecordScan(#[from] RecordScanError),
    #[error(transparent)]
    RecordCreate(#[from] RecordCreateError),
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
}

#[cfg(test)]
#[path = "log_test.rs"]
mod log_test;

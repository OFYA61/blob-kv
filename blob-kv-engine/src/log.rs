use std::{
    collections::HashMap,
    fs,
    io::{self, Seek, Write},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    thread,
};

use bon::Builder;

use crate::{
    index::{IndexEntry, IndexManager},
    record::{HintRecord, LogRecord, RecordDecodeError, RecordOp},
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

struct LogCatalog {
    active_log_reader: Arc<LogFileReader>,
    inactive_log_readers: Vec<Arc<LogFileReader>>,
}

pub struct LogManager {
    catalog: RwLock<Arc<LogCatalog>>,
    active_log_writer: Mutex<LogFileWriter>,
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
                    remove_file(&entry.path());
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

        let active_log_file_name = match log_file_names.pop() {
            Some(name) => name.clone(),
            None => String::from("000000.log"),
        };

        let mut inactive_log_readers = Vec::with_capacity(log_file_names.len());
        for (index, file_name) in log_file_names.iter().enumerate() {
            tracing::info!(name = file_name, "Opening inactive log file");
            inactive_log_readers.push(Arc::new(LogFileReader::init(
                config.log_dir.join(file_name),
                index,
            )?));
        }

        tracing::info!(name = active_log_file_name, "Opening active log file");
        let active_log_index = log_file_names.len();
        let active_log_path = config.log_dir.join(&active_log_file_name);
        let active_log_writer = Mutex::new(LogFileWriter::init(
            active_log_path.clone(),
            active_log_index,
        )?);
        let active_log_reader = Arc::new(LogFileReader::init(active_log_path, active_log_index)?);

        tracing::info!(
            log_dir = config.log_dir.to_str(),
            "LogManager initialization complete"
        );
        Ok(Self {
            active_log_writer,
            catalog: RwLock::new(Arc::new(LogCatalog {
                active_log_reader,
                inactive_log_readers,
            })),
            config,
        })
    }

    pub fn generate_index(&self) -> Result<IndexManager, RecordScanError> {
        tracing::info!(
            log_dir = ?self.config.log_dir,
            "Initiating full log scan"
        );

        let mut index_manager = IndexManager::new();

        let catalog = self.catalog.read().unwrap();
        let inactive_log_readers = &catalog.inactive_log_readers;

        for log_file in inactive_log_readers {
            log_file.populate_index(&mut index_manager, false)?;
        }

        catalog
            .active_log_reader
            .populate_index(&mut index_manager, false)?;

        tracing::info!(
            log_dir = ?self.config.log_dir,
            "Full log scan complete"
        );
        Ok(index_manager)
    }

    pub fn scan_record(&self, log_index: usize, pos: u64) -> Result<LogRecord, RecordScanError> {
        tracing::debug!(log_index, pos, "Scanning record");

        let catalog = Arc::clone(&self.catalog.read().unwrap());
        let inactive_log_readers = &catalog.inactive_log_readers;

        if log_index == inactive_log_readers.len() {
            tracing::debug!(log_index, pos, "Record in active log");
            return catalog.active_log_reader.scan_record(pos);
        }

        match inactive_log_readers.get(log_index) {
            Some(log_file) => {
                tracing::debug!(log_index, pos, "Record in inactive log");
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

    pub fn append(&self, record: &LogRecord) -> Result<AppendResult, RecordAppendError> {
        tracing::debug!(
            key = record.key,
            op = record.op.to_string(),
            "Record append initiated"
        );

        let mut active_log_writer = self.active_log_writer.lock().unwrap();

        if self.config.max_log_file_size
            < record.encoded_size() + active_log_writer.file.size_in_bytes()?
        {
            let old_catalog = Arc::clone(&self.catalog.read().unwrap());
            let old_active_reader = Arc::clone(&old_catalog.active_log_reader);
            let next_index = active_log_writer.index + 1;
            let next_log_file_number =
                get_next_log_file_name_without_extension(&active_log_writer.file.path)
                    .map_err(|_| RecordAppendError::InvalidNextLogFileName)?;
            let path = active_log_writer
                .file
                .path
                .with_file_name(format!("{:06}.log", next_log_file_number));

            let path_existed = path.exists();
            let new_writer = LogFileWriter::init(path.clone(), next_index)?;
            let new_reader = match LogFileReader::init(path.clone(), next_index) {
                Ok(reader) => Arc::new(reader),
                Err(err) => {
                    drop(new_writer);
                    if !path_existed && let Err(err) = fs::remove_file(&path) {
                        tracing::error!(
                            path = path.to_str(),
                            ?err,
                            "Failed to remove newly created log file after reader init failure"
                        );
                    }
                    return Err(err.into());
                }
            };

            let mut inactive_log_readers = old_catalog.inactive_log_readers.clone();
            inactive_log_readers.push(Arc::clone(&old_active_reader));

            *self.catalog.write().unwrap() = Arc::new(LogCatalog {
                active_log_reader: new_reader,
                inactive_log_readers,
            });

            generate_hint_file_for_log(&old_active_reader);
            *active_log_writer = new_writer;
        }

        let pos = active_log_writer.append(record)?;
        tracing::debug!(record.key, op = record.op.to_string(), "Record appended");
        Ok(AppendResult {
            index_entry: IndexEntry::new(active_log_writer.index, pos),
        })
    }
}

#[derive(Debug)]
struct LogFileReader {
    file: FileReader,
    index: usize,
}

impl LogFileReader {
    fn init(path: PathBuf, index: usize) -> Result<Self, LogFileReaderInitError> {
        let file = FileReader::open(path.clone())?;
        verify_log_file_header(&path)?;
        tracing::debug!(path = path.to_str(), "Opened LogFileReader");

        Ok(Self { file, index })
    }

    fn populate_index(
        &self,
        index: &mut IndexManager,
        skip_hint_file: bool,
    ) -> Result<(), RecordScanError> {
        tracing::info!(
            self.index,
            ?self.file.path,
            "Scanning inactive log file"
        );

        if !skip_hint_file {
            match HintFileReader::open_for_log(self) {
                Ok(Some(file)) => match file.get_records() {
                    Ok(hint_records) => {
                        hint_records.merge_into(index);
                        tracing::info!(
                            log = ?self.file.path,
                            "Got records from hint file generated for the log"
                        );
                        return Ok(());
                    }
                    Err(err) => {
                        tracing::error!(
                            log = ?self.file.path,
                            ?err,
                            "Error while reading records from hint file, falling back to reading it from the log file"
                        );
                    }
                },
                Ok(None) => {
                    tracing::debug!(
                        log = ?self.file.path,
                        "No hint file found for log, reading log file"
                    );
                }
                Err(err) => {
                    tracing::debug!(
                        log = ?self.file.path,
                        ?err,
                        "Failed to open hint file for log, reading log file"
                    );
                }
            };
        }

        let file_size = self.file.file.metadata()?.len();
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
        tracing::debug!(?self.file.path, pos, "Scanning record from log");
        let record = LogRecord::decode(&self.file.scan_record_bytes_at(pos)?)?;
        Ok(record)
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
        let log_dir = match self.file.path.parent() {
            Some(path) => path,
            None => {
                tracing::error!("Log file has no parent folder");
                return Err(HintFileNameDeductionFromLogError::LogHasNoParentFolder);
            }
        };

        let file_stem = match self.file.path.file_stem() {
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
struct LogFileWriter {
    file: FileWriter,
    index: usize,
}

impl LogFileWriter {
    fn init(path: PathBuf, index: usize) -> Result<Self, LogFileWriterInitError> {
        let exists = path.exists();

        let mut file = FileWriter::open(path.clone(), false)?;

        if exists {
            verify_log_file_header(&path)?;
        } else {
            file.append_and_sync_buf(&LOG_FILE_DEFAULT_HEADER)?;
        }

        tracing::debug!(path = path.to_str(), "Opened LogFileWriter");

        Ok(Self { file, index })
    }

    /// Appends the record to the file and returns back the offset at which it was appended at
    fn append(&mut self, record: &LogRecord) -> io::Result<u64> {
        let position = self.file.append_and_sync_buf(&record.encode())?;
        Ok(position)
    }
}

fn get_next_log_file_name_without_extension(path: &Path) -> Result<usize, ()> {
    path.file_stem()
        .and_then(|name| name.to_str())
        .and_then(|name| name.parse::<usize>().ok())
        .and_then(|index| index.checked_add(1))
        .ok_or(())
}

fn verify_log_file_header(path: &Path) -> Result<(), LogFileHeaderError> {
    let file_reader = FileReader::open(path.to_path_buf())?;
    let mut header_buf = [0u8; LOG_FILE_HEADER_LENGTH];
    file_reader.read_exact_at(&mut header_buf, 0)?;

    if !header_buf[0..8].eq(&LOG_FILE_MAGIC_BYTES) {
        return Err(LogFileHeaderError::InvalidMagic);
    }

    let version = u16::from_le_bytes(
        header_buf[LOG_FILE_VERSION_BYTES_START
            ..LOG_FILE_VERSION_BYTES_START + LOG_FILE_VERSION_BYTES_LENGTH]
            .try_into()
            .unwrap(),
    );
    if version != LOG_FILE_VERSION_EXPECTED {
        return Err(LogFileHeaderError::InvalidVersion(version));
    }

    Ok(())
}

struct HintRecords {
    set_records: HashMap<String, IndexEntry>,
    del_records: HashMap<String, IndexEntry>,
}

impl HintRecords {
    fn new() -> Self {
        Self {
            set_records: HashMap::new(),
            del_records: HashMap::new(),
        }
    }

    fn insert(&mut self, record: HintRecord, log_index: usize) {
        let entry = IndexEntry::new(log_index, record.pos);
        match record.op {
            RecordOp::Set => {
                self.del_records.remove(&record.key);
                self.set_records.insert(record.key, entry);
            }
            RecordOp::Del => {
                self.set_records.remove(&record.key);
                self.del_records.insert(record.key, entry);
            }
        }
    }

    fn merge_into(&self, index: &mut IndexManager) {
        for key in self.del_records.keys() {
            index.del(key);
        }
        for (key, entry) in &self.set_records {
            index.add(key, *entry);
        }
    }

    fn from_log_reader(log_reader: &LogFileReader) -> Result<Self, RecordScanError> {
        let file_size = log_reader.file.file.metadata()?.len();
        let mut offset = LOG_FILE_HEADER_LENGTH as u64;
        let mut hint_records = Self::new();
        let mut decode_failures = Vec::new();

        while offset < file_size {
            let bytes = log_reader.file.scan_record_bytes_at(offset)?;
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

            hint_records.insert(
                HintRecord {
                    key: record.key,
                    op: record.op,
                    pos: offset,
                },
                log_reader.index,
            );
            offset += bytes.len() as u64;
        }

        // TODO: consider if a full on failure makes sense if there are corrupt records
        if !decode_failures.is_empty() {
            return Err(RecordScanError::DecodingFailures(decode_failures));
        }

        Ok(hint_records)
    }
}

#[derive(Debug)]
struct HintFileReader {
    file: FileReader,
    index: usize,
}

impl HintFileReader {
    fn open_for_log(log: &LogFileReader) -> Result<Option<Self>, HintFileReaderOpenError> {
        let path = log.get_hint_file_path()?;
        if !path.exists() {
            return Ok(None);
        }
        let file = FileReader::open(path)?;
        let index = log.index;
        Ok(Some(Self { file, index }))
    }

    fn get_records(&self) -> Result<HintRecords, RecordScanError> {
        let mut records = HintRecords::new();

        let file_size = self.file.size_in_bytes()?;
        let mut offset = 0;
        while offset < file_size {
            let bytes = self.file.scan_record_bytes_at(offset)?;
            let record = HintRecord::decode(&bytes)?;

            records.insert(record, self.index);
            offset += bytes.len() as u64;
        }

        Ok(records)
    }
}

/// Generates a `HintFile` for the given log async
fn generate_hint_file_for_log(rotated_log: &LogFileReader) {
    let log_path = rotated_log.file.path.clone();
    let log_index = rotated_log.index;

    let _ = thread::spawn(move || {
        tracing::info!(?log_path, log_index, "Generating hint file for rotated log");

        let log_reader = match LogFileReader::init(log_path.clone(), log_index) {
            Ok(r) => r,
            Err(err) => {
                tracing::error!(
                    ?err,
                    "Failed to open LogFileReader for generating hint file"
                );
                return;
            }
        };
        let pending_hint_path = match log_reader.get_pending_hint_file_path() {
            Ok(r) => r,
            Err(err) => {
                tracing::error!(
                    ?err,
                    "Failed to get pending hint file path from log file path"
                );
                return;
            }
        };
        let final_hint_path = match log_reader.get_hint_file_path() {
            Ok(r) => r,
            Err(err) => {
                tracing::error!(?err, "Failed to get hint file path from log file path");
                return;
            }
        };

        let mut hint_writer = match FileWriter::open(pending_hint_path.clone(), true) {
            Ok(fw) => fw,
            Err(err) => {
                tracing::error!(?err, "Failed to open file writer for hint file");
                return;
            }
        };

        let result = move || -> Result<(), ()> {
            let hint_records = match HintRecords::from_log_reader(&log_reader) {
                Ok(records) => records,
                Err(err) => {
                    tracing::error!(
                        ?err,
                        "Failed to read records from log file for hint file generation"
                    );
                    return Err(());
                }
            };

            for (key, entry, op) in hint_records
                .set_records
                .iter()
                .map(|(key, entry)| (key, entry, RecordOp::Set))
                .chain(
                    hint_records
                        .del_records
                        .iter()
                        .map(|(key, entry)| (key, entry, RecordOp::Del)),
                )
            {
                let record = match HintRecord::new(key, op, entry.pos) {
                    Ok(r) => r,
                    Err(err) => {
                        tracing::error!(?err, key, ?op, entry.pos, "Failed to create HintRecord");
                        return Err(());
                    }
                };
                if let Err(err) = hint_writer.append_buf(&record.encode()) {
                    tracing::error!(?err, "Failed to append HintRecord to hint file");
                    return Err(());
                }
            }

            if let Err(err) = hint_writer.sync() {
                tracing::error!(?err, "Failed to sync newly created hint file");
                return Err(());
            }

            if let Err(err) = fs::rename(&hint_writer.path, &final_hint_path) {
                tracing::error!(from=?hint_writer.path, to=?final_hint_path, ?err, "Failed to rename hint file to finalize it");
                return Err(());
            }

            Ok(())
        }();

        if result.is_err() {
            remove_file(&pending_hint_path);
            tracing::error!(?log_path, "Failed to generate hint file for rotated log");
            return;
        }

        tracing::info!(?log_path, "Generated hint file for rotated log");
    });
}

fn remove_file(path: &Path) {
    tracing::warn!(path = path.to_str(), "Removing pending hint file");

    match fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => tracing::warn!(
            ?path,
            error = ?err,
            "Failed to remove pending hint file"
        ),
    }
}

#[derive(Debug)]
struct FileReader {
    file: fs::File,
    path: PathBuf,
}

impl FileReader {
    fn open(path: PathBuf) -> io::Result<Self> {
        let file = fs::OpenOptions::new()
            .create(false)
            .write(false)
            .append(false)
            .read(true)
            .open(&path)?;
        Ok(Self { file, path })
    }

    fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        self.file.read_exact_at(buf, offset)
    }

    fn scan_record_bytes_at(&self, pos: u64) -> Result<Vec<u8>, RecordScanError> {
        // Each record in the engine starts with 4 bytes that determine it's length
        let mut len_buf = [0u8; 4];
        self.read_exact_at(&mut len_buf, pos)?;

        let len = u32::from_le_bytes(len_buf);
        if pos + len as u64 > self.file.metadata()?.len() {
            return Err(RecordScanError::UnexpectedEOF);
        }
        let mut buffer = vec![0u8; len as usize];
        self.read_exact_at(&mut buffer, pos)?;

        Ok(buffer)
    }

    fn size_in_bytes(&self) -> io::Result<u64> {
        Ok(self.file.metadata()?.len())
    }
}

#[derive(Debug)]
struct FileWriter {
    file: fs::File,
    path: PathBuf,
}

impl FileWriter {
    /// If `truncate` is `true`, if a pervious file existed, it's contents will be discared
    fn open(path: PathBuf, truncate: bool) -> io::Result<Self> {
        let file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(!truncate)
            .truncate(truncate)
            .open(&path)?;
        Ok(Self { file, path })
    }

    fn append_and_sync_buf(&mut self, buf: &[u8]) -> io::Result<u64> {
        let pos = self.file.seek(io::SeekFrom::End(0))?;
        self.file.write_all(buf)?;
        self.sync()?;
        Ok(pos)
    }

    fn append_buf(&mut self, buf: &[u8]) -> io::Result<u64> {
        let pos = self.file.seek(io::SeekFrom::End(0))?;
        self.file.write_all(buf)?;
        Ok(pos)
    }

    fn sync(&self) -> io::Result<()> {
        self.file.sync_data()
    }

    fn size_in_bytes(&self) -> io::Result<u64> {
        // TODO: find ways to avoid calling `metadata` to skip a syscall
        Ok(self.file.metadata()?.len())
    }
}

#[derive(thiserror::Error, Debug)]
pub enum LogManagerInitError {
    #[error(transparent)]
    LogFileWriterInitError(#[from] LogFileWriterInitError),
    #[error(transparent)]
    LogFileReaderInitError(#[from] LogFileReaderInitError),
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
}

#[derive(thiserror::Error, Debug)]
pub enum LogFileHeaderError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("Got invalid magic for log file")]
    InvalidMagic,
    #[error("Got invalid version for log file {0}")]
    InvalidVersion(u16),
}

#[derive(thiserror::Error, Debug)]
pub enum LogFileReaderInitError {
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Header(#[from] LogFileHeaderError),
}

#[derive(thiserror::Error, Debug)]
pub enum LogFileWriterInitError {
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Header(#[from] LogFileHeaderError),
}

#[derive(thiserror::Error, Debug)]
pub enum RecordAppendError {
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    LogFileWriterInitError(#[from] LogFileWriterInitError),
    #[error(transparent)]
    LogFileReaderInitError(#[from] LogFileReaderInitError),
    #[error("invalid next log file name for rotating log")]
    InvalidNextLogFileName,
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
    #[error("unexpected EOF")]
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
enum HintFileReaderOpenError {
    #[error("io error: {0:?}")]
    Io(#[from] io::Error),
    #[error("failed to deduct path from log file: {0:?}")]
    PathDeductionFromLog(#[from] HintFileNameDeductionFromLogError),
}

#[cfg(test)]
#[path = "log_test.rs"]
mod log_test;

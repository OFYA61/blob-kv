use std::{
    io,
    path::PathBuf,
    sync::{Arc, RwLock},
};

use bon::Builder;

use crate::{
    index::{IndexEntry, IndexManager},
    lock::Lock,
    log::{
        LOG_FILE_DEFAULT_MAX_SIZE, LogConfig, LogManager, LogManagerInitError, RecordAppendError,
        RecordScanError,
    },
    record::{LogRecord, RecordCreateError, RecordOp},
};

#[derive(Debug, Builder)]
pub struct EngineConfig {
    data_dir: PathBuf,

    /// Maximum size of a log file in bytes.
    #[builder(default = LOG_FILE_DEFAULT_MAX_SIZE)]
    max_log_file_size: u64,
}

impl EngineConfig {
    fn log_config(&self) -> LogConfig {
        LogConfig::builder()
            .log_dir(self.data_dir.join("logs"))
            .max_log_file_size(self.max_log_file_size)
            .build()
    }
}

#[derive(Clone)]
pub struct Engine {
    inner: Arc<EngineInner>,
}

struct EngineInner {
    log_manager: RwLock<LogManager>,
    index: RwLock<IndexManager>,
    _lock: Lock,
}

impl Engine {
    pub fn init(config: EngineConfig) -> Result<Self, EngineInitError> {
        tracing::debug!("Engine initiating {:?}", config);

        let lock = Lock::acquire(&config.data_dir)?;
        let log_manager = LogManager::init(config.log_config())?;

        let index = RwLock::new(log_manager.generate_index()?);
        let log_manager = RwLock::new(log_manager);

        tracing::debug!("Engine initiated");
        Ok(Self {
            inner: Arc::new(EngineInner {
                log_manager,
                index,
                _lock: lock,
            }),
        })
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, EngineGetError> {
        tracing::debug!(key, "Fetching value for key");
        let entry = match self.inner.index.read() {
            Ok(index) => match index.get(key) {
                None => return Ok(None),
                Some(entry) => *entry,
            },
            Err(err) => {
                tracing::error!(?err, "Failed to aquire read lock on index");
                return Err(EngineGetError::FailedToAquireIndexReadLock);
            }
        };

        let record = match self.inner.log_manager.read() {
            Ok(log_manager) => log_manager.scan_record(entry.log_index, entry.pos)?,
            Err(err) => {
                tracing::error!(?err, "Failed to aquire read lock on log manager");
                return Err(EngineGetError::FailedToAquireLogReadLock);
            }
        };
        Ok(Some(record.value.clone()))
    }

    pub fn set(&mut self, key: &str, value: &str) -> Result<(), EngineSetError> {
        tracing::debug!(key, "Setting value for key: {}", value);

        let record = LogRecord::new(key, value, RecordOp::Set)?;
        match self.append_log(record) {
            Ok(index_entry) => match self.inner.index.write() {
                Ok(mut index) => index.add(key, index_entry),
                Err(err) => {
                    tracing::error!(?err, "Failed to aquire write lock on index");
                    return Err(EngineSetError::FailedToAquireIndexWriteLock);
                }
            },
            Err(err) => {
                tracing::error!(
                    key,
                    value,
                    "Failed to append set entry to log with error '{:?}'",
                    err
                );
                return Err(err.into());
            }
        };

        tracing::debug!(key, "Set value for key");
        Ok(())
    }

    pub fn del(&mut self, key: &str) -> Result<bool, EngineDelError> {
        tracing::debug!(key, "Deleting value for key");

        match self.inner.index.read() {
            Ok(index) => {
                if !index.contains_key(key) {
                    tracing::debug!(key, "Key not present");
                    return Ok(false);
                }
            }
            Err(err) => {
                tracing::error!(?err, "Failed to aquire write lock on index");
                return Err(EngineDelError::FailedToAquireIndexReadLock);
            }
        }

        let del_record = LogRecord::new(key, "", RecordOp::Del)?;
        if let Err(e) = self.append_log(del_record) {
            tracing::error!(
                key,
                "Failed to append delete record to log, adding key back to index with error '{:?}'",
                e
            );
            return Err(e.into());
        }

        match self.inner.index.write() {
            Ok(mut index) => {
                index.del(key);

                tracing::debug!(key, "Deleted value for key");
            }
            Err(err) => {
                tracing::error!(?err, "Failed to aquire write lock on index");
                return Err(EngineDelError::FailedToAquireIndexWriteLock);
            }
        };

        Ok(true)
    }

    fn append_log(&mut self, record: LogRecord) -> Result<IndexEntry, EngineAppendError> {
        match self.inner.log_manager.write() {
            Ok(mut log_manager) => Ok(log_manager.append(&record)?.index_entry),
            Err(err) => {
                tracing::error!(?err, "Failed to aquire write lock on log manager");
                Err(EngineAppendError::FailedToAquireLogWriteLock)
            }
        }
    }
}

#[derive(thiserror::Error, Debug)]
enum EngineAppendError {
    #[error(transparent)]
    RecordAppend(#[from] RecordAppendError),
    #[error("failed to aquire write lock on log")]
    FailedToAquireLogWriteLock,
}

impl From<EngineAppendError> for EngineSetError {
    fn from(err: EngineAppendError) -> Self {
        match err {
            EngineAppendError::RecordAppend(err) => Self::RecordAppend(err),
            EngineAppendError::FailedToAquireLogWriteLock => Self::FailedToAquireLogWriteLock,
        }
    }
}

impl From<EngineAppendError> for EngineDelError {
    fn from(err: EngineAppendError) -> Self {
        match err {
            EngineAppendError::RecordAppend(err) => Self::RecordAppend(err),
            EngineAppendError::FailedToAquireLogWriteLock => Self::FailedToAquireLogWriteLock,
        }
    }
}

#[derive(thiserror::Error, Debug)]
pub enum EngineInitError {
    #[error("failed to acquire data directory lock: {0:?}")]
    Lock(#[from] io::Error),
    #[error("failed to initialize log manager: {0:?}")]
    LogInit(#[from] LogManagerInitError),
    #[error("failed to scan log: {0:?}")]
    LogScan(#[from] RecordScanError),
}

#[derive(thiserror::Error, Debug)]
pub enum EngineGetError {
    #[error("failed to scan log: {0:?}")]
    LogScan(#[from] RecordScanError),
    #[error("failed to aquire read lock on index")]
    FailedToAquireIndexReadLock,
    #[error("failed to aquire read lock on log")]
    FailedToAquireLogReadLock,
}

#[derive(thiserror::Error, Debug)]
pub enum EngineSetError {
    #[error("failed to append record to log: {0:?}")]
    RecordAppend(#[from] RecordAppendError),
    #[error("failed to create record: {0:?}")]
    RecordCreate(#[from] RecordCreateError),
    #[error("failed to aquire write lock on index")]
    FailedToAquireIndexWriteLock,
    #[error("failed to aquire write lock on log")]
    FailedToAquireLogWriteLock,
}

#[derive(thiserror::Error, Debug)]
pub enum EngineDelError {
    #[error("failed to append record to log: {0:?}")]
    RecordAppend(#[from] RecordAppendError),
    #[error("failed to create record: {0:?}")]
    RecordCreate(#[from] RecordCreateError),
    #[error("failed to aquire read lock on index")]
    FailedToAquireIndexReadLock,
    #[error("failed to aquire write lock on index")]
    FailedToAquireIndexWriteLock,
    #[error("failed to aquire write lock on log")]
    FailedToAquireLogWriteLock,
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod engine_test;

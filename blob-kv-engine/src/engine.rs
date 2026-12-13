use std::{io, path::PathBuf};

use bon::Builder;

use crate::{
    index::{IndexEntry, IndexManager},
    lock::Lock,
    log::{
        LOG_FILE_DEFAULT_MAX_SIZE, LogConfig, LogFileInitError, LogManager, LogManagerInitError,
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

pub struct Engine {
    log_manager: LogManager,
    index: IndexManager,
    _lock: Lock,
}

impl Engine {
    pub fn init(config: EngineConfig) -> Result<Self, EngineInitError> {
        tracing::debug!("Engine initiating {:?}", config);

        let lock = Lock::acquire(&config.data_dir)?;
        let log_manager = LogManager::init(config.log_config())?;

        let index = log_manager.generate_index()?;

        tracing::debug!("Engine initiated");
        Ok(Self {
            log_manager,
            index,
            _lock: lock,
        })
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, EngineGetError> {
        tracing::debug!(key, "Fetching value for key");
        match self.index.get(key) {
            None => Ok(None),
            Some(entry) => {
                let record = self.log_manager.scan_record(entry.log_index, entry.pos)?;
                Ok(Some(record.value.clone()))
            }
        }
    }

    pub fn set(&mut self, key: &str, value: &str) -> Result<(), EngineSetError> {
        tracing::debug!(key, "Setting value for key: {}", value);

        let record = LogRecord::new(key, value, RecordOp::Set)?;
        match self.append_log(record) {
            Ok(index_entry) => self.index.add(key, index_entry),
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

        if !self.index.contains_key(key) {
            tracing::debug!(key, "Key not present");
            return Ok(false);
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
        self.index.del(key);

        tracing::debug!(key, "Deleted value for key");
        Ok(true)
    }

    fn append_log(&mut self, record: LogRecord) -> Result<IndexEntry, LogFileInitError> {
        Ok(self.log_manager.append(&record)?.index_entry)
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
}

#[derive(thiserror::Error, Debug)]
pub enum EngineSetError {
    #[error("failed to append record to log: {0:?}")]
    LogAppend(#[from] LogFileInitError),
    #[error("failed to create record: {0:?}")]
    RecordCreate(#[from] RecordCreateError),
}

#[derive(thiserror::Error, Debug)]
pub enum EngineDelError {
    #[error("failed to append record to log: {0:?}")]
    LogAppend(#[from] LogFileInitError),
    #[error("failed to create record: {0:?}")]
    RecordCreate(#[from] RecordCreateError),
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod engine_test;

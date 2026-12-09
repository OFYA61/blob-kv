use bon::Builder;

use crate::{
    index::IndexManager,
    log::{LogConfig, LogFileInitError, LogManager, LogManagerInitError, RecordScanError},
    record::{Record, RecordCreateError, RecordOp},
};

#[derive(Debug, Builder)]
pub struct EngineConfig {
    log_config: LogConfig,
}

pub struct Engine {
    log_manager: LogManager,
    index: IndexManager,
}

impl Engine {
    pub fn init(config: EngineConfig) -> Result<Self, EngineInitError> {
        tracing::debug!("Engine initiating {:?}", config);

        let EngineConfig { log_config } = config;

        let log_manager = LogManager::init(log_config)?;
        let index = log_manager.generate_index()?;

        tracing::debug!("Engine initiated");
        Ok(Self { log_manager, index })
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

        let record = Record::new(key, value, RecordOp::Set)?;
        match self.log_manager.append(&record) {
            Ok(entry) => self.index.add(key, entry),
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

        let index_record = self.index.del(key);
        if index_record.is_none() {
            tracing::debug!(key, "Key not present");
            return Ok(false);
        }

        let del_record = Record::new(key, "", RecordOp::Del)?;
        if let Err(e) = self.log_manager.append(&del_record) {
            tracing::error!(
                key,
                "Failed to append delete record to log, adding key back to index with error '{:?}'",
                e
            );
            if let Some(index_record) = index_record {
                self.index.add(key, index_record);
            }
            return Err(e.into());
        }

        tracing::debug!(key, "Deleted value for key");
        Ok(true)
    }
}

#[derive(thiserror::Error, Debug)]
pub enum EngineInitError {
    #[error("failed to initialize log: {0:?}")]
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
mod test {
    use std::{
        assert_matches,
        fs::{self, OpenOptions},
        os::unix::fs::FileExt,
        path::{Path, PathBuf},
    };

    use crate::{log::LogFileInitError, record::RecordDecodeError};
    use tempfile::{TempDir, tempdir};

    use super::*;

    const LOG: &str = "000000.log";

    fn get_dir() -> TempDir {
        tempdir().expect("Failed to create temporary dir")
    }

    fn get_log_path(dir: &TempDir) -> PathBuf {
        dir.path().join("logs").join(LOG)
    }

    fn create_engine_config(dir: &TempDir) -> EngineConfig {
        EngineConfig::builder()
            .log_config(
                LogConfig::builder()
                    .data_dir(String::from(
                        dir.path()
                            .to_str()
                            .expect("Failed to stringify temp dir path"),
                    ))
                    .build(),
            )
            .build()
    }

    fn create_engine(dir: &TempDir) -> Engine {
        Engine::init(create_engine_config(dir)).expect("Failed to create engine")
    }

    fn flip_byte(path: &Path, position: u64) {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .expect("Failed to open log file");

        let mut byte = [0u8; 1];
        file.read_exact_at(&mut byte, position)
            .expect("Failed to read log byte");
        byte[0] ^= 0xFF;
        file.write_at(&byte, position)
            .expect("Failed to corrupt log byte");
    }

    #[test]
    fn it_gets_existing_key() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");

        let value = engine.get("hello").expect("Failed to get key");
        assert_eq!(value, Some("world".to_string()));
    }

    #[test]
    fn it_returns_none_when_key_does_not_exist() {
        let dir = get_dir();
        let engine = create_engine(&dir);

        let value = engine.get("missing").expect("Failed to get key");
        assert_eq!(value, None);
    }

    #[test]
    fn it_gets_overwritten_value() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");
        engine
            .set("hello", "mars")
            .expect("Failed to overwrite key");

        let value = engine.get("hello").expect("Failed to get key");
        assert_eq!(value, Some("mars".to_string()));
    }

    #[test]
    fn it_gets_empty_value() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("empty", "").expect("Failed to set empty value");

        let value = engine.get("empty").expect("Failed to get key");
        assert_eq!(value, Some(String::new()));
    }

    #[test]
    fn it_gets_unicode_key_and_value() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        let key = "clé-日本語-🔑";
        let value = "héllo 🌍 — Ω";
        engine.set(key, value).expect("Failed to set key");

        let value = engine.get(key).expect("Failed to get key");
        assert_eq!(value, Some("héllo 🌍 — Ω".to_string()));
    }

    #[test]
    fn it_gets_multiple_keys() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("one", "1").expect("Failed to set key one");
        engine.set("two", "2").expect("Failed to set key two");

        let one = engine.get("one").expect("Failed to get key one");
        let two = engine.get("two").expect("Failed to get key two");
        assert_eq!(one, Some("1".to_string()));
        assert_eq!(two, Some("2".to_string()));
    }

    #[test]
    fn it_fails_to_get_when_record_is_corrupt() {
        let dir = get_dir();
        let path = get_log_path(&dir);
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");
        let pos = engine.index.get("hello").expect("Failed to find key").pos;
        let record_len = Record::new("hello", "world", RecordOp::Set)
            .expect("Failed to create record")
            .encode()
            .len() as u64;

        flip_byte(&path, pos + record_len - 1);

        let result = engine.get("hello");
        assert_matches!(
            result,
            Err(EngineGetError::LogScan(RecordScanError::Decoding(
                RecordDecodeError::ChecksumMismatch
            )))
        );
    }

    #[test]
    fn it_deletes_key() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");
        let deleted = engine.del("hello").expect("Failed to delete key");
        assert!(deleted);

        let value = engine.get("hello").expect("Failed to get key");
        assert_eq!(value, None);
    }

    #[test]
    fn it_returns_false_when_deleting_missing_key() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        let deleted = engine.del("missing").expect("Failed to delete key");
        assert!(!deleted);

        let value = engine.get("missing").expect("Failed to get key");
        assert_eq!(value, None);
    }

    #[test]
    fn it_does_not_append_when_deleting_missing_key() {
        let dir = get_dir();
        let path = get_log_path(&dir);
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");
        let len_before = fs::metadata(&path)
            .expect("Failed to read log metadata")
            .len();

        let deleted = engine.del("missing").expect("Failed to delete key");
        assert!(!deleted);

        let len_after = fs::metadata(&path)
            .expect("Failed to read log metadata")
            .len();
        assert_eq!(len_before, len_after);
    }

    #[test]
    fn it_persists_values_across_reopen() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");
        engine.set("goodbye", "moon").expect("Failed to set key");
        drop(engine);

        let engine = Engine::init(create_engine_config(&dir)).expect("Failed to reopen engine");
        let hello = engine.get("hello").expect("Failed to get key");
        let goodbye = engine.get("goodbye").expect("Failed to get key");
        assert_eq!(hello, Some("world".to_string()));
        assert_eq!(goodbye, Some("moon".to_string()));
    }

    #[test]
    fn it_persists_overwritten_value_across_reopen() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");
        engine
            .set("hello", "mars")
            .expect("Failed to overwrite key");
        drop(engine);

        let engine = Engine::init(create_engine_config(&dir)).expect("Failed to reopen engine");
        let value = engine.get("hello").expect("Failed to get key");
        assert_eq!(value, Some("mars".to_string()));
    }

    #[test]
    fn it_persists_deletion_across_reopen() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");
        let deleted = engine.del("hello").expect("Failed to delete key");
        assert!(deleted);
        drop(engine);

        let engine = Engine::init(create_engine_config(&dir)).expect("Failed to reopen engine");
        let value = engine.get("hello").expect("Failed to get key");
        assert_eq!(value, None);
    }

    #[test]
    fn it_gets_new_value_after_deleting_and_setting_again() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");
        let deleted = engine.del("hello").expect("Failed to delete key");
        assert!(deleted);
        engine.set("hello", "again").expect("Failed to set key");

        let value = engine.get("hello").expect("Failed to get key");
        assert_eq!(value, Some("again".to_string()));
    }

    #[test]
    fn it_fails_to_rebuild_index_when_a_record_is_corrupt() {
        let dir = get_dir();
        let path = get_log_path(&dir);
        let mut engine = create_engine(&dir);

        engine.set("first", "one").expect("Failed to set key");
        engine.set("second", "two").expect("Failed to set key");

        let first_pos = engine.index.get("first").expect("Failed to find key").pos;
        let first_len = Record::new("first", "one", RecordOp::Set)
            .expect("Failed to create record")
            .encode()
            .len() as u64;
        drop(engine);

        flip_byte(&path, first_pos + first_len - 1);

        let result = Engine::init(create_engine_config(&dir));
        assert!(matches!(
            result,
            Err(EngineInitError::LogScan(RecordScanError::DecodingFailures(failures)))
                if failures.len() == 1
                    && failures[0].position == first_pos
                    && failures[0].error == RecordDecodeError::ChecksumMismatch
        ));
    }

    #[test]
    fn it_rejects_empty_key_on_set() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        let result = engine.set("", "world");
        assert_matches!(
            result,
            Err(EngineSetError::RecordCreate(RecordCreateError::InvalidKey(
                _
            )))
        );

        let value = engine.get("").expect("Failed to get key");
        assert_eq!(value, None);
    }

    #[test]
    fn it_fails_to_create_engine_when_log_is_locked() {
        let dir = get_dir();
        let engine = Engine::init(create_engine_config(&dir)).expect("Failed to create engine");

        let result = Engine::init(create_engine_config(&dir));
        assert!(matches!(
            result,
            Err(EngineInitError::LogInit(
                LogManagerInitError::LogFileInitError(LogFileInitError::Lock(_))
            ))
        ));

        drop(engine);
    }
}

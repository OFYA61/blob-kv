use super::*;

#[cfg(test)]
mod test {
    use std::{
        assert_matches,
        fs::{self, OpenOptions},
        io,
        os::unix::fs::FileExt,
        path::{Path, PathBuf},
        thread,
        time::{Duration, Instant},
    };

    use crate::record::RecordDecodeError;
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
            .data_dir(dir.path().to_path_buf())
            .build()
    }

    fn create_engine(dir: &TempDir) -> Engine {
        Engine::init(create_engine_config(dir)).expect("Failed to create engine")
    }

    fn wait_for_non_empty_file(path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(5);

        while Instant::now() < deadline {
            if fs::metadata(path).is_ok_and(|metadata| metadata.len() > 0) {
                return;
            }

            thread::sleep(Duration::from_millis(10));
        }

        panic!("Timed out waiting for non-empty file at {path:?}");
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
        let pos = engine
            .inner
            .index
            .read()
            .expect("Failed to acquire index read lock")
            .get("hello")
            .expect("Failed to find key")
            .pos;
        let record_len = LogRecord::new("hello", "world", RecordOp::Set)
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
    fn it_does_not_generate_hint_file_without_log_rotation() {
        let dir = get_dir();
        let mut engine = create_engine(&dir);

        engine.set("hello", "world").expect("Failed to set key");

        let hint_path = dir.path().join("logs").join("000000.hint");
        assert!(
            !hint_path.exists(),
            "expected no hint file without rotation"
        );
    }

    #[test]
    fn it_generates_hint_file_when_log_rotates() {
        let dir = get_dir();
        let mut engine = Engine::init(
            EngineConfig::builder()
                .data_dir(dir.path().to_path_buf())
                .max_log_file_size(60)
                .build(),
        )
        .expect("Failed to create engine");

        engine.set("hello", "world").expect("Failed to set key");
        engine
            .set("goodbye", "moon")
            .expect("Failed to set key that triggers rotation");

        let hint_path = dir.path().join("logs").join("000000.hint");
        wait_for_non_empty_file(&hint_path);
    }

    #[test]
    fn it_persists_deletion_across_reopen_when_hint_files_are_used() {
        let dir = get_dir();
        let mut engine = Engine::init(
            EngineConfig::builder()
                .data_dir(dir.path().to_path_buf())
                .max_log_file_size(60)
                .build(),
        )
        .expect("Failed to create engine");

        engine.set("hello", "world").expect("Failed to set key");
        assert!(engine.del("hello").expect("Failed to delete key"));
        engine.set("other", "thing").expect("Failed to set key");

        let log_dir = dir.path().join("logs");
        wait_for_non_empty_file(&log_dir.join("000000.hint"));
        wait_for_non_empty_file(&log_dir.join("000001.hint"));
        drop(engine);

        let engine = Engine::init(create_engine_config(&dir)).expect("Failed to reopen engine");
        let hello = engine.get("hello").expect("Failed to get deleted key");
        let other = engine.get("other").expect("Failed to get key");
        assert_eq!(hello, None);
        assert_eq!(other, Some("thing".to_string()));
    }

    #[test]
    fn it_fails_to_rebuild_index_when_a_record_is_corrupt() {
        let dir = get_dir();
        let path = get_log_path(&dir);
        let mut engine = create_engine(&dir);

        engine.set("first", "one").expect("Failed to set key");
        engine.set("second", "two").expect("Failed to set key");

        let first_pos = engine
            .inner
            .index
            .read()
            .expect("Failed to acquire index read lock")
            .get("first")
            .expect("Failed to find key")
            .pos;
        let first_len = LogRecord::new("first", "one", RecordOp::Set)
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
    fn it_fails_to_start_second_engine_on_same_data_dir() {
        let dir = get_dir();
        let _engine = create_engine(&dir);

        let result = Engine::init(create_engine_config(&dir));
        let Err(err) = result else {
            panic!("expected second engine initialization to fail");
        };

        assert_matches!(
            err,
            EngineInitError::Lock(err) if err.kind() == io::ErrorKind::WouldBlock
        );
    }
}

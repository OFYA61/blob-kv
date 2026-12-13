use super::*;

#[cfg(test)]
mod test_log_file {
    use std::{
        assert_matches,
        fs::{File, OpenOptions},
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
        file.write_all(&LOG_FILE_DEFAULT_HEADER)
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
        let mut header = LOG_FILE_DEFAULT_HEADER;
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
        let mut header = LOG_FILE_DEFAULT_HEADER;
        header[LOG_FILE_VERSION_BYTES_START] = 0xFF;
        file.write_all(&header)
            .expect("Failed to write header to log");

        let result = LogFile::init(dir.path().join(LOG), true, LOG_INDEX);
        assert_matches!(result, Err(LogFileInitError::InvalidVersion(255)));
    }

    #[test]
    fn it_appends() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let record = LogRecord::new("hello", "world", RecordOp::Set).unwrap();

        let pos1 = log.append(&record).expect("Failed to append record");
        assert_eq!(pos1, LOG_FILE_HEADER_LENGTH as u64);
        let record_scan = log.scan_record(pos1).expect("Failed to scan record");
        assert_eq!(record, record_scan);
    }

    #[test]
    fn it_appends_and_retrieves_multiple_records() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let record1 = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = LogRecord::new("hello2", "world2", RecordOp::Set).unwrap();
        let record3 = LogRecord::new("hello3", "", RecordOp::Set).unwrap();

        let pos1 = log.append(&record1).expect("Failed to append record1");
        let pos2 = log.append(&record2).expect("Failed to append record2");
        let pos3 = log.append(&record3).expect("Failed to append record3");

        assert_eq!(pos1, LOG_FILE_HEADER_LENGTH as u64);
        assert_eq!(
            pos2,
            (LOG_FILE_HEADER_LENGTH + record1.encode().len()) as u64
        );
        assert_eq!(
            pos3,
            (LOG_FILE_HEADER_LENGTH + record1.encode().len() + record2.encode().len()) as u64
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

        let record1 = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = LogRecord::new("hello2", "", RecordOp::Set).unwrap();
        let record3 = LogRecord::new("hello3", "world3", RecordOp::Set).unwrap();

        let pos1 = log.append(&record1).expect("Failed to append record1");
        let pos2 = log.append(&record2).expect("Failed to append record2");
        let pos3 = log.append(&record3).expect("Failed to append record3");

        let mut index = IndexManager::new();
        log.populate_index(&mut index, false)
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

        let first = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let second = LogRecord::new("hello", "mars", RecordOp::Set).unwrap();

        log.append(&first).expect("Failed to append first record");
        let second_pos = log.append(&second).expect("Failed to append second record");

        let mut index = IndexManager::new();
        log.populate_index(&mut index, false)
            .expect("Failed to populate index");

        let entry = index.get("hello").expect("Failed to find record in index");
        assert_eq!(entry.log_index, LOG_INDEX);
        assert_eq!(entry.pos, second_pos);
    }

    #[test]
    fn it_removes_deleted_keys_when_populating_index() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let set = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let del = LogRecord::new("hello", "", RecordOp::Del).unwrap();

        log.append(&set).expect("Failed to append set record");
        log.append(&del).expect("Failed to append delete record");

        let mut index = IndexManager::new();
        log.populate_index(&mut index, false)
            .expect("Failed to populate index");

        assert!(index.get("hello").is_none());
    }

    #[test]
    fn it_rejects_invalid_record_positions() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let record = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let pos = log.append(&record).expect("Failed to append record");

        let result = log.scan_record(pos + 1);
        assert_matches!(result, Err(_));
    }

    #[test]
    fn it_fails_populating_index_when_records_are_corrupt() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let record1 = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = LogRecord::new("hello2", "", RecordOp::Set).unwrap();
        let record3 = LogRecord::new("hello3", "world3", RecordOp::Set).unwrap();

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

        let result = log.populate_index(&mut index, false);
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

    #[test]
    fn it_keeps_hint_file_pending_until_finalized() {
        let dir = get_dir();
        let mut log = create_log(&dir, false);

        let first = LogRecord::new("alpha", "one", RecordOp::Set).unwrap();
        let second = LogRecord::new("beta", "two", RecordOp::Set).unwrap();
        let first_pos = log.append(&first).expect("Failed to append first record");
        let second_pos = log.append(&second).expect("Failed to append second record");

        let hint_path = log
            .get_hint_file_path()
            .expect("Failed to deduce hint file path");
        let pending_path = log
            .get_pending_hint_file_path()
            .expect("Failed to deduce pending hint file path");

        let mut hint_file =
            HintFile::create_for_log_file(&log).expect("Failed to create pending hint file");

        assert!(pending_path.is_file());
        assert!(!hint_path.exists());

        for (record, pos) in [(&first, first_pos), (&second, second_pos)] {
            let hint_record =
                HintRecord::new(&record.key, pos).expect("Failed to create hint record");
            hint_file
                .file
                .append_buf(&hint_record.encode())
                .expect("Failed to append hint record");
        }

        hint_file.finalize().expect("Failed to finalize hint file");

        assert!(!pending_path.exists());
        assert!(hint_path.is_file());

        let index = HintFile::open(&hint_path, LOG_INDEX)
            .expect("Failed to open finalized hint file")
            .get_index()
            .expect("Failed to read finalized hint file");

        let first_entry = index.get(&first.key).expect("Failed to find first key");
        assert_eq!(first_entry.log_index, LOG_INDEX);
        assert_eq!(first_entry.pos, first_pos);

        let second_entry = index.get(&second.key).expect("Failed to find second key");
        assert_eq!(second_entry.log_index, LOG_INDEX);
        assert_eq!(second_entry.pos, second_pos);
    }
}

#[cfg(test)]
mod test_file {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn it_renames_file() {
        let dir = tempdir().expect("Failed to create temporary dir");
        let path = dir.path().join("before");
        let new_path = dir.path().join("after");

        let mut file = File::create(&path).expect("Failed to create file");
        file.append_buf(b"contents")
            .expect("Failed to write to file");
        file.rename(&new_path).expect("Failed to rename file");

        assert!(!path.exists());
        assert!(new_path.exists());
        assert_eq!(
            fs::read(&new_path).expect("Failed to read renamed file"),
            b"contents"
        );
    }
}

#[cfg(test)]
mod test_log_manager {
    use std::{
        path::Path,
        time::{Duration, Instant},
    };

    use super::*;
    use tempfile::{TempDir, tempdir};

    fn get_dir() -> TempDir {
        tempdir().expect("Failed to create temporary dir")
    }

    fn create_manager(dir: &TempDir, max_log_file_size: u64) -> LogManager {
        LogManager::init(
            LogConfig::builder()
                .log_dir(dir.path().join("logs"))
                .max_log_file_size(max_log_file_size)
                .build(),
        )
        .expect("Failed to create LogManager")
    }

    fn create_records() -> Vec<LogRecord> {
        vec![
            LogRecord::new("key1", "value1", RecordOp::Set).unwrap(),
            LogRecord::new("key2", "value2", RecordOp::Set).unwrap(),
            LogRecord::new("key3", "value3", RecordOp::Set).unwrap(),
            LogRecord::new("key4", "value4", RecordOp::Set).unwrap(),
            LogRecord::new("key5", "value5", RecordOp::Set).unwrap(),
        ]
    }

    fn create_empty_log(dir: &TempDir, name: &str) {
        let log_dir = dir.path().join("logs");
        fs::create_dir_all(&log_dir).expect("Failed to create log dir");
        let mut file = fs::File::create(log_dir.join(name)).expect("Failed to create log file");
        file.write_all(&LOG_FILE_DEFAULT_HEADER)
            .expect("Failed to write default header to log");
    }

    const MAX_LOG_FILE_SIZE: u64 = 100;

    fn expected_locations(records: &[LogRecord]) -> [(usize, u64); 5] {
        [
            (0, LOG_FILE_HEADER_LENGTH as u64),
            (0, LOG_FILE_HEADER_LENGTH as u64 + records[0].encoded_size()),
            (
                0,
                LOG_FILE_HEADER_LENGTH as u64
                    + records[0].encoded_size()
                    + records[1].encoded_size(),
            ),
            (1, LOG_FILE_HEADER_LENGTH as u64),
            (1, LOG_FILE_HEADER_LENGTH as u64 + records[3].encoded_size()),
        ]
    }

    fn assert_index_entry(index: &IndexManager, key: &str, log_index: usize, pos: u64) {
        let entry = index
            .get(key)
            .expect("Failed to find key in generated index");
        assert_eq!(entry.log_index, log_index);
        assert_eq!(entry.pos, pos);
    }

    fn wait_for_hint_index(log_file: &LogFile, expected_entries: usize) -> IndexManager {
        let hint_path = log_file
            .get_hint_file_path()
            .expect("Failed to deduce hint file path");
        let deadline = Instant::now() + Duration::from_secs(5);

        loop {
            if let Ok(hint_file) = HintFile::open(&hint_path, log_file.index)
                && let Ok(index) = hint_file.get_index()
                && index.into_iter().count() == expected_entries
            {
                return index;
            }

            assert!(
                Instant::now() < deadline,
                "Timed out waiting for hint file index"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn flip_byte(path: &Path, position: u64) {
        let file = std::fs::OpenOptions::new()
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

    const MAX_LOG_FILE_SIZE_FOR_HINT: u64 = 80;

    #[test]
    fn it_generates_hint_file_with_expected_index() {
        let dir = get_dir();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

        let first = LogRecord::new("alpha", "one", RecordOp::Set).unwrap();
        let second = LogRecord::new("beta", "two", RecordOp::Set).unwrap();
        let third = LogRecord::new("gamma", "three", RecordOp::Set).unwrap();

        manager
            .append(&first)
            .expect("Failed to append first record");
        manager
            .append(&second)
            .expect("Failed to append second record");
        manager
            .append(&third)
            .expect("Failed to append record that triggers rotation");

        let hint_index = wait_for_hint_index(&manager.inactive_logs[0], 2);

        assert_index_entry(&hint_index, &first.key, 0, LOG_FILE_HEADER_LENGTH as u64);
        assert_index_entry(
            &hint_index,
            &second.key,
            0,
            LOG_FILE_HEADER_LENGTH as u64 + first.encoded_size(),
        );
    }

    #[test]
    fn it_reads_hint_file_when_generating_index_after_reopen() {
        let dir = get_dir();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

        let first = LogRecord::new("alpha", "one", RecordOp::Set).unwrap();
        let second = LogRecord::new("beta", "two", RecordOp::Set).unwrap();
        let third = LogRecord::new("gamma", "three", RecordOp::Set).unwrap();

        manager
            .append(&first)
            .expect("Failed to append first record");
        manager
            .append(&second)
            .expect("Failed to append second record");
        manager
            .append(&third)
            .expect("Failed to append record that triggers rotation");

        let hint_index = wait_for_hint_index(&manager.inactive_logs[0], 2);
        assert_index_entry(&hint_index, &first.key, 0, LOG_FILE_HEADER_LENGTH as u64);
        assert_index_entry(
            &hint_index,
            &second.key,
            0,
            LOG_FILE_HEADER_LENGTH as u64 + first.encoded_size(),
        );
        drop(manager);

        // Corrupt the first log record so a full log scan would fail. The index
        // can only be generated after reopening if it comes from the hint file.
        let log_path = dir.path().join("logs").join("000000.log");
        flip_byte(
            &log_path,
            LOG_FILE_HEADER_LENGTH as u64 + first.encoded_size() - 1,
        );

        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);
        let index = manager
            .generate_index()
            .expect("Failed to generate index from hint file after reopening");

        assert_index_entry(&index, &first.key, 0, LOG_FILE_HEADER_LENGTH as u64);
        assert_index_entry(
            &index,
            &second.key,
            0,
            LOG_FILE_HEADER_LENGTH as u64 + first.encoded_size(),
        );
        assert_index_entry(&index, "gamma", 1, LOG_FILE_HEADER_LENGTH as u64);
    }

    #[test]
    fn it_removes_stale_pending_hint_file_when_reopening() {
        let dir = get_dir();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

        let first = LogRecord::new("alpha", "one", RecordOp::Set).unwrap();
        let second = LogRecord::new("beta", "two", RecordOp::Set).unwrap();
        let third = LogRecord::new("gamma", "three", RecordOp::Set).unwrap();

        manager
            .append(&first)
            .expect("Failed to append first record");
        manager
            .append(&second)
            .expect("Failed to append second record");
        manager
            .append(&third)
            .expect("Failed to append record that triggers rotation");

        let hint_path = manager.inactive_logs[0]
            .get_hint_file_path()
            .expect("Failed to deduce hint file path");
        let pending_path = manager.inactive_logs[0]
            .get_pending_hint_file_path()
            .expect("Failed to deduce pending hint file path");

        wait_for_hint_index(&manager.inactive_logs[0], 2);
        drop(manager);

        // Simulate an interrupted hint file generation by leaving only a
        // partially written pending hint file behind.
        fs::remove_file(&hint_path).expect("Failed to remove finalized hint file");
        fs::write(&pending_path, b"partial hint file").expect("Failed to write pending hint file");

        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);
        assert!(
            !pending_path.exists(),
            "expected stale pending hint file to be removed during initialization"
        );

        let index = manager
            .generate_index()
            .expect("Failed to generate index after reopening");

        assert_index_entry(&index, &first.key, 0, LOG_FILE_HEADER_LENGTH as u64);
        assert_index_entry(
            &index,
            &second.key,
            0,
            LOG_FILE_HEADER_LENGTH as u64 + first.encoded_size(),
        );
        assert_index_entry(&index, "gamma", 1, LOG_FILE_HEADER_LENGTH as u64);
    }

    #[test]
    fn it_creates_new_log_files_when_appending_records() {
        let dir = get_dir();
        let records = create_records();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for record in &records {
            manager.append(record).expect("Failed to append record");
        }

        let hint_index = wait_for_hint_index(&manager.inactive_logs[0], 3);
        for (record, (_, pos)) in records.iter().zip(expected_locations(&records)).take(3) {
            assert_index_entry(&hint_index, &record.key, 0, pos);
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
        let first = LogRecord::new("first", "one", RecordOp::Set).unwrap();
        let second = LogRecord::new("second", "two", RecordOp::Set).unwrap();

        let first_result = manager
            .append(&first)
            .expect("Failed to append first record");
        let second_result = manager
            .append(&second)
            .expect("Failed to append second record");

        assert_eq!(first_result.index_entry.log_index, 1);
        assert_eq!(second_result.index_entry.log_index, 2);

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

        let hint_index = wait_for_hint_index(&manager.inactive_logs[0], 3);
        for (record, (_, pos)) in records.iter().zip(expected_locations(&records)).take(3) {
            assert_index_entry(&hint_index, &record.key, 0, pos);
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
        let record = LogRecord::new("after-reopen", "appended", RecordOp::Set).unwrap();

        let entry = manager
            .append(&record)
            .expect("Failed to append record after reopening")
            .index_entry;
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

        let first = LogRecord::new("key", "first", RecordOp::Set).unwrap();
        let second = LogRecord::new("key", "second", RecordOp::Set).unwrap();

        manager
            .append(&first)
            .expect("Failed to append first record");
        let latest = manager
            .append(&second)
            .expect("Failed to append second record")
            .index_entry;

        let index = manager.generate_index().expect("Failed to generate index");
        assert_index_entry(&index, "key", latest.log_index, latest.pos);
    }

    #[test]
    fn it_omits_deleted_keys_from_generated_index() {
        let dir = get_dir();
        let mut manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        let set = LogRecord::new("key", "value", RecordOp::Set).unwrap();
        let del = LogRecord::new("key", "", RecordOp::Del).unwrap();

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

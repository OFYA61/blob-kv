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

    fn create_log_reader(dir: &TempDir) -> LogFileReader {
        LogFileReader::init(dir.path().join(LOG), LOG_INDEX)
            .expect("Failed to initialize log reader")
    }

    fn create_log_writer(dir: &TempDir) -> LogFileWriter {
        LogFileWriter::init(dir.path().join(LOG), LOG_INDEX)
            .expect("Failed to initalize log writer")
    }

    #[test]
    fn it_creates_new_log_when_initializing_writer() {
        let dir = get_dir();
        let path = dir.path().join(LOG);
        assert!(!path.exists());
        let writer = create_log_writer(&dir);
        assert!(path.exists());
        assert_eq!(writer.index, LOG_INDEX);
    }

    #[test]
    fn it_opens_existing_log_when_initializing_writer() {
        let dir = get_dir();
        create_empty_log(&dir);
        let writer = create_log_writer(&dir);
        assert_eq!(writer.index, LOG_INDEX);
    }

    #[test]
    fn it_opens_existing_log_when_initializing_reader() {
        let dir = get_dir();
        create_empty_log(&dir);
        let reader = create_log_reader(&dir);
        assert_eq!(reader.index, LOG_INDEX);
    }

    #[test]
    fn it_fails_opening_existing_log_with_invalid_magic() {
        let dir = get_dir();
        let mut file = File::create(dir.path().join(LOG)).expect("Failed to create empty log");
        let mut header = LOG_FILE_DEFAULT_HEADER;
        header[0] = 0xFF;
        file.write_all(&header)
            .expect("Failed to write header to log");

        let result = LogFileReader::init(dir.path().join(LOG), LOG_INDEX);
        assert_matches!(
            result,
            Err(LogFileReaderInitError::Header(
                LogFileHeaderError::InvalidMagic
            ))
        );
        let result = LogFileWriter::init(dir.path().join(LOG), LOG_INDEX);
        assert_matches!(
            result,
            Err(LogFileWriterInitError::Header(
                LogFileHeaderError::InvalidMagic
            ))
        );
    }

    #[test]
    fn it_fails_opening_existing_log_with_invalid_version() {
        let dir = get_dir();
        let mut file = File::create(dir.path().join(LOG)).expect("Failed to create empty log");
        let mut header = LOG_FILE_DEFAULT_HEADER;
        header[LOG_FILE_VERSION_BYTES_START] = 0xFF;
        file.write_all(&header)
            .expect("Failed to write header to log");

        let result = LogFileReader::init(dir.path().join(LOG), LOG_INDEX);
        assert_matches!(
            result,
            Err(LogFileReaderInitError::Header(
                LogFileHeaderError::InvalidVersion(255)
            ))
        );
        let result = LogFileWriter::init(dir.path().join(LOG), LOG_INDEX);
        assert_matches!(
            result,
            Err(LogFileWriterInitError::Header(
                LogFileHeaderError::InvalidVersion(255)
            ))
        );
    }

    #[test]
    fn it_appends() {
        let dir = get_dir();
        let mut writer = create_log_writer(&dir);
        let reader = create_log_reader(&dir);

        let record = LogRecord::new("hello", "world", RecordOp::Set).unwrap();

        let pos1 = writer.append(&record).expect("Failed to append record");
        assert_eq!(pos1, LOG_FILE_HEADER_LENGTH as u64);

        let record_scan = reader.scan_record(pos1).expect("Failed to scan record");
        assert_eq!(record, record_scan);
    }

    #[test]
    fn it_appends_and_retrieves_multiple_records() {
        let dir = get_dir();
        let mut writer = create_log_writer(&dir);
        let reader = create_log_reader(&dir);

        let record1 = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = LogRecord::new("hello2", "world2", RecordOp::Set).unwrap();
        let record3 = LogRecord::new("hello3", "", RecordOp::Set).unwrap();

        let pos1 = writer.append(&record1).expect("Failed to append record1");
        let pos2 = writer.append(&record2).expect("Failed to append record2");
        let pos3 = writer.append(&record3).expect("Failed to append record3");

        assert_eq!(pos1, LOG_FILE_HEADER_LENGTH as u64);
        assert_eq!(
            pos2,
            (LOG_FILE_HEADER_LENGTH + record1.encode().len()) as u64
        );
        assert_eq!(
            pos3,
            (LOG_FILE_HEADER_LENGTH + record1.encode().len() + record2.encode().len()) as u64
        );

        let record1_scan = reader.scan_record(pos1).expect("Failed to scan record1");
        let record2_scan = reader.scan_record(pos2).expect("Failed to scan record2");
        let record3_scan = reader.scan_record(pos3).expect("Failed to scan record3");
        assert_eq!(record1, record1_scan);
        assert_eq!(record2, record2_scan);
        assert_eq!(record3, record3_scan);
    }

    #[test]
    fn it_populates_index_with_multiple_records() {
        let dir = get_dir();
        let mut writer = create_log_writer(&dir);
        let reader = create_log_reader(&dir);

        let record1 = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = LogRecord::new("hello2", "", RecordOp::Set).unwrap();
        let record3 = LogRecord::new("hello3", "world3", RecordOp::Set).unwrap();

        let pos1 = writer.append(&record1).expect("Failed to append record1");
        let pos2 = writer.append(&record2).expect("Failed to append record2");
        let pos3 = writer.append(&record3).expect("Failed to append record3");

        let mut index = IndexManager::new();
        reader
            .populate_index(&mut index, true)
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
        let mut writer = create_log_writer(&dir);
        let reader = create_log_reader(&dir);

        let first = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let second = LogRecord::new("hello", "mars", RecordOp::Set).unwrap();

        writer
            .append(&first)
            .expect("Failed to append first record");
        let second_pos = writer
            .append(&second)
            .expect("Failed to append second record");

        let mut index = IndexManager::new();
        reader
            .populate_index(&mut index, true)
            .expect("Failed to populate index");

        let entry = index.get("hello").expect("Failed to find record in index");
        assert_eq!(entry.log_index, LOG_INDEX);
        assert_eq!(entry.pos, second_pos);
    }

    #[test]
    fn it_removes_deleted_keys_when_populating_index() {
        let dir = get_dir();
        let mut writer = create_log_writer(&dir);
        let reader = create_log_reader(&dir);

        let set = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let del = LogRecord::new("hello", "", RecordOp::Del).unwrap();

        writer.append(&set).expect("Failed to append set record");
        writer.append(&del).expect("Failed to append delete record");

        let mut index = IndexManager::new();
        reader
            .populate_index(&mut index, true)
            .expect("Failed to populate index");

        assert!(index.get("hello").is_none());
    }

    #[test]
    fn it_rejects_invalid_record_positions() {
        let dir = get_dir();
        let mut writer = create_log_writer(&dir);
        let reader = create_log_reader(&dir);

        let record = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let pos = writer.append(&record).expect("Failed to append record");

        let result = reader.scan_record(pos + 1);
        assert_matches!(result, Err(_));
    }

    #[test]
    fn it_fails_populating_index_when_records_are_corrupt() {
        let dir = get_dir();
        let mut writer = create_log_writer(&dir);
        let reader =
            LogFileReader::init(dir.path().join(LOG), LOG_INDEX).expect("Failed to reopen log");

        let record1 = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let record2 = LogRecord::new("hello2", "", RecordOp::Set).unwrap();
        let record3 = LogRecord::new("hello3", "world3", RecordOp::Set).unwrap();

        let pos1 = writer.append(&record1).expect("Failed to append record1");
        let pos2 = writer.append(&record2).expect("Failed to append record2");
        let pos3 = writer.append(&record3).expect("Failed to append record3");

        // Close the log and modify the checksums of record1 and record3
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

        let mut index = IndexManager::new();
        let result = reader.populate_index(&mut index, true);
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
    use std::{
        path::Path,
        sync::Arc,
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

    fn inactive_log_reader(manager: &LogManager, index: usize) -> Arc<LogFileReader> {
        Arc::clone(
            &manager
                .catalog
                .read()
                .expect("Failed to get read lock on catalog")
                .inactive_log_readers[index],
        )
    }

    fn wait_for_hint_records(log_file: &LogFileReader, expected_entries: usize) -> HintRecords {
        let deadline = Instant::now() + Duration::from_secs(5);

        loop {
            if let Ok(Some(hint_file)) = HintFileReader::open_for_log(log_file)
                && let Ok(records) = hint_file.get_records()
                && records.set_records.len() + records.del_records.len() == expected_entries
            {
                return records;
            }

            assert!(
                Instant::now() < deadline,
                "Timed out waiting for hint file records"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for_hint_index(log_file: &LogFileReader, expected_entries: usize) -> IndexManager {
        let records = wait_for_hint_records(log_file, expected_entries);
        let mut index = IndexManager::new();
        records.merge_into(&mut index);
        index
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
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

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

        let log_file = inactive_log_reader(&manager, 0);
        let hint_index = wait_for_hint_index(&log_file, 2);

        assert_index_entry(&hint_index, &first.key, 0, LOG_FILE_HEADER_LENGTH as u64);
        assert_index_entry(
            &hint_index,
            &second.key,
            0,
            LOG_FILE_HEADER_LENGTH as u64 + first.encoded_size(),
        );
    }

    #[test]
    fn it_keeps_latest_set_record_for_duplicate_keys_in_hint_file() {
        let dir = get_dir();
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

        let first = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let second = LogRecord::new("hello", "mars", RecordOp::Set).unwrap();
        let trigger = LogRecord::new("trigger", "value", RecordOp::Set).unwrap();

        manager
            .append(&first)
            .expect("Failed to append first record");
        manager
            .append(&second)
            .expect("Failed to append second record");
        manager
            .append(&trigger)
            .expect("Failed to append trigger record");

        let log_file = inactive_log_reader(&manager, 0);
        let records = wait_for_hint_records(&log_file, 1);

        assert!(records.del_records.is_empty());
        let entry = records
            .set_records
            .get("hello")
            .expect("Failed to find SET record in hint file");
        assert_eq!(entry.log_index, 0);
        assert_eq!(
            entry.pos,
            LOG_FILE_HEADER_LENGTH as u64 + first.encoded_size()
        );
    }

    #[test]
    fn it_stores_del_record_for_deleted_key_in_hint_file() {
        let dir = get_dir();
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

        let set = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let del = LogRecord::new("hello", "", RecordOp::Del).unwrap();
        let trigger = LogRecord::new("trigger", "value", RecordOp::Set).unwrap();

        manager.append(&set).expect("Failed to append SET record");
        manager.append(&del).expect("Failed to append DEL record");
        manager
            .append(&trigger)
            .expect("Failed to append trigger record");

        let log_file = inactive_log_reader(&manager, 0);
        let records = wait_for_hint_records(&log_file, 1);

        assert!(records.set_records.is_empty());
        let entry = records
            .del_records
            .get("hello")
            .expect("Failed to find DEL record in hint file");
        assert_eq!(entry.log_index, 0);
        assert_eq!(
            entry.pos,
            LOG_FILE_HEADER_LENGTH as u64 + set.encoded_size()
        );
    }

    #[test]
    fn it_stores_set_record_when_key_is_set_after_delete_in_hint_file() {
        let dir = get_dir();
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

        let del = LogRecord::new("hello", "", RecordOp::Del).unwrap();
        let set = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let trigger = LogRecord::new("trigger", "value", RecordOp::Set).unwrap();

        manager.append(&del).expect("Failed to append DEL record");
        manager.append(&set).expect("Failed to append SET record");
        manager
            .append(&trigger)
            .expect("Failed to append trigger record");

        let log_file = inactive_log_reader(&manager, 0);
        let records = wait_for_hint_records(&log_file, 1);

        assert!(records.del_records.is_empty());
        let entry = records
            .set_records
            .get("hello")
            .expect("Failed to find SET record in hint file");
        assert_eq!(entry.log_index, 0);
        assert_eq!(
            entry.pos,
            LOG_FILE_HEADER_LENGTH as u64 + del.encoded_size()
        );
    }

    #[test]
    fn it_removes_key_deleted_in_later_hint_file_when_generating_index() {
        let dir = get_dir();
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

        let hello = LogRecord::new("hello", "world", RecordOp::Set).unwrap();
        let other = LogRecord::new("other", "thing", RecordOp::Set).unwrap();
        let gamma = LogRecord::new("gamma", "three", RecordOp::Set).unwrap();
        let del = LogRecord::new("hello", "", RecordOp::Del).unwrap();
        let delta = LogRecord::new("delta", "four", RecordOp::Set).unwrap();

        for record in [&hello, &other, &gamma, &del, &delta] {
            manager.append(record).expect("Failed to append record");
        }

        let first_log = inactive_log_reader(&manager, 0);
        wait_for_hint_records(&first_log, 2);
        let second_log = inactive_log_reader(&manager, 1);
        let second_records = wait_for_hint_records(&second_log, 2);
        assert!(second_records.del_records.contains_key("hello"));
        drop(manager);

        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);
        let index = manager.generate_index().expect("Failed to generate index");

        assert!(index.get("hello").is_none());
        assert_index_entry(
            &index,
            "other",
            0,
            LOG_FILE_HEADER_LENGTH as u64 + hello.encoded_size(),
        );
        assert_index_entry(&index, "gamma", 1, LOG_FILE_HEADER_LENGTH as u64);
        assert_index_entry(&index, "delta", 2, LOG_FILE_HEADER_LENGTH as u64);
    }

    #[test]
    fn it_reads_hint_file_when_generating_index_after_reopen() {
        let dir = get_dir();
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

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

        let log_file = inactive_log_reader(&manager, 0);
        let hint_index = wait_for_hint_index(&log_file, 2);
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
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE_FOR_HINT);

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

        let log_file = inactive_log_reader(&manager, 0);
        let hint_path = log_file
            .get_hint_file_path()
            .expect("Failed to deduce hint file path");
        let pending_path = log_file
            .get_pending_hint_file_path()
            .expect("Failed to deduce pending hint file path");

        wait_for_hint_index(&log_file, 2);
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
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for record in &records {
            manager.append(record).expect("Failed to append record");
        }

        let log_file = inactive_log_reader(&manager, 0);
        let hint_index = wait_for_hint_index(&log_file, 3);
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

        let manager = create_manager(&dir, 40);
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
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for record in &records {
            manager.append(record).expect("Failed to append record");
        }

        let log_file = inactive_log_reader(&manager, 0);
        let hint_index = wait_for_hint_index(&log_file, 3);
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
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

        for record in &create_records() {
            manager.append(record).expect("Failed to append record");
        }
        drop(manager);

        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);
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
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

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
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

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
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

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
        let manager = create_manager(&dir, MAX_LOG_FILE_SIZE);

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

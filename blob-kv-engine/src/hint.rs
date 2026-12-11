use crate::{
    index::IndexManager,
    log::{LogFile, RotatedLog},
};

pub fn generate_hint_file(rotated_log: RotatedLog) {
    let log_file =
        LogFile::init(rotated_log.path, true, rotated_log.index).expect("Failed to open log file");

    let mut index = IndexManager::new();
    log_file
        .populate_index(&mut index)
        .expect("Failed to populate index");
}

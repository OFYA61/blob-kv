use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::Path,
};

pub struct Lock {
    _file: File,
}

impl Lock {
    pub fn acquire(data_dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(data_dir)?;

        let lock_file_path = data_dir.join("LOCK");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_file_path)?;

        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(err) => {
                let err = match err {
                    TryLockError::WouldBlock => io::Error::new(
                        io::ErrorKind::WouldBlock,
                        format!("data directory is already locked: {}", data_dir.display()),
                    ),
                    TryLockError::Error(err) => err,
                };

                tracing::error!(
                    file = lock_file_path.to_str(),
                    ?err,
                    "Failed to acquire lock file"
                );

                Err(err)
            }
        }
    }
}

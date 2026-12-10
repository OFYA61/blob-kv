use std::path::PathBuf;

use blob_kv_engine::DEFAULT_MAX_LOG_FILE_SIZE;
use clap::Parser;

#[derive(Debug, Parser)]
pub struct ServerConfig {
    #[arg(long, env = "BLOB_KV_SERVER_HOST", default_value = "0.0.0.0")]
    pub host: String,

    /// Port to listen on. Use 0 to let the OS choose an available port.
    #[arg(long, env = "BLOB_KV_SERVER_PORT", default_value_t = 9999)]
    pub port: u16,

    #[arg(long, env = "BLOB_KV_SERVER_DATA_DIR", default_value = "test-data")]
    pub data_dir: PathBuf,

    /// Directory for runtime files such as the port.
    #[arg(
        long,
        env = "BLOB_KV_SERVER_RUNTIME_DIR",
        default_value = "/run/blob-kv"
    )]
    pub runtime_dir: PathBuf,

    /// Maximum size of a log file in bytes.
    #[arg(
        long,
        env = "BLOB_KV_SERVER_MAX_LOG_FILE_SIZE",
        default_value_t = DEFAULT_MAX_LOG_FILE_SIZE
    )]
    pub max_log_file_size: u64,
}

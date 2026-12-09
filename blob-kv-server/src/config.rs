use std::path::PathBuf;

use blob_kv_engine::DEFAULT_MAX_LOG_FILE_SIZE;
use clap::Parser;

const DEFAULT_HOST: &str = "0.0.0.0";
const DEFAULT_PORT: u16 = 9999;
const DEFAULT_DATA_DIR: &str = "test-data";

#[derive(Debug, Parser)]
pub struct ServerConfig {
    #[arg(long, env = "BLOB_KV_SERVER_HOST", default_value = DEFAULT_HOST)]
    pub host: String,

    /// Port to listen on. Use 0 to let the OS choose an available port.
    #[arg(long, env = "BLOB_KV_SERVER_PORT", default_value_t = DEFAULT_PORT)]
    pub port: u16,

    #[arg(long, env = "BLOB_KV_SERVER_DATA_DIR", default_value = DEFAULT_DATA_DIR)]
    pub data_dir: PathBuf,

    /// Maximum size of a log file in bytes.
    #[arg(
        long,
        env = "BLOB_KV_SERVER_MAX_LOG_FILE_SIZE",
        default_value_t = DEFAULT_MAX_LOG_FILE_SIZE
    )]
    pub max_log_file_size: u64,
}

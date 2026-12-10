mod config;
mod error;
mod server;

use blob_kv_engine::{Engine, EngineConfig, LogConfig};
use clap::Parser;
use config::ServerConfig;

#[tokio::main]
async fn main() -> Result<(), ()> {
    let config = ServerConfig::parse();

    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let log_config = LogConfig::builder()
        .data_dir(String::from(
            config
                .data_dir
                .to_str()
                .expect("Failed to stringify data dir argument"),
        ))
        .max_log_file_size(config.max_log_file_size)
        .build();

    let engine = match Engine::init(EngineConfig::builder().log_config(log_config).build()) {
        Ok(engine) => engine,
        Err(err) => {
            tracing::error!("Failed to initialize engine: {:?}", err);
            return Err(());
        }
    };

    server::run(engine, &config.host, config.port, &config.runtime_dir).await
}

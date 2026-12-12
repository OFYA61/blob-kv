mod config;
mod error;
mod server;

use blob_kv_engine::{Engine, EngineConfig};
use clap::Parser;
use config::ServerConfig;

#[tokio::main]
async fn main() -> Result<(), ()> {
    let config = ServerConfig::parse();

    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let engine_config = EngineConfig::builder()
        .data_dir(config.data_dir.clone())
        .max_log_file_size(config.max_log_file_size)
        .build();

    let engine = match Engine::init(engine_config) {
        Ok(engine) => engine,
        Err(err) => {
            tracing::error!("Failed to initialize engine: {:?}", err);
            return Err(());
        }
    };

    server::run(engine, &config.host, config.port, &config.runtime_dir).await
}

use clap::Parser;

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 9999;

#[derive(Debug, Parser)]
pub struct CliConfig {
    #[arg(long, env = "BLOB_KV_CLI_HOST", default_value = DEFAULT_HOST)]
    pub host: String,

    #[arg(long, env = "BLOB_KV_CLI_PORT", default_value_t = DEFAULT_PORT)]
    pub port: u16,
}

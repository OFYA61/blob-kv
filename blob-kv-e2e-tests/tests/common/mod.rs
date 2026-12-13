//! Shared end-to-end test harness for the `blob-kv` server.

#![allow(dead_code)]

use std::{
    fmt,
    fs::{self, File},
    io,
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

use assert_cmd::cargo::cargo_bin;
use blob_kv_client::Client;
use tempfile::TempDir;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

pub struct TestServer {
    child: Option<Child>,
    address: SocketAddr,
    temp_dir: TempDir,
    data_dir: PathBuf,
    runtime_dir: PathBuf,
    stdout_path: PathBuf,
    stderr_path: PathBuf,
}

impl TestServer {
    pub fn start() -> Self {
        let temp_dir =
            TempDir::with_prefix("blob-kv-e2e-tests-").expect("failed to create temp dir");
        let data_dir = temp_dir.path().join("data");
        Self::start_with_dir(temp_dir, data_dir)
    }

    pub fn start_with_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        let temp_dir =
            TempDir::with_prefix("blob-kv-e2e-tests-").expect("failed to create temp dir");
        Self::start_with_dir(temp_dir, data_dir.into())
    }

    pub fn try_start_with_data_dir(data_dir: impl Into<PathBuf>) -> Result<Self, ServerStartError> {
        let temp_dir = TempDir::with_prefix("blob-kv-e2e-tests-").map_err(ServerStartError::Io)?;
        let mut server = Self::new(temp_dir, data_dir.into());
        server.launch()?;
        Ok(server)
    }

    fn start_with_dir(temp_dir: TempDir, data_dir: PathBuf) -> Self {
        let mut server = Self::new(temp_dir, data_dir);
        if let Err(err) = server.launch() {
            panic!("failed to start blob-kv-server: {err}");
        }
        server
    }

    fn new(temp_dir: TempDir, data_dir: PathBuf) -> Self {
        let runtime_dir = temp_dir.path().join("runtime");
        let stdout_path = temp_dir.path().join("server.stdout.log");
        let stderr_path = temp_dir.path().join("server.stderr.log");

        Self {
            child: None,
            address: SocketAddr::from(([127, 0, 0, 1], 0)),
            temp_dir,
            data_dir,
            runtime_dir,
            stdout_path,
            stderr_path,
        }
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn runtime_dir(&self) -> &Path {
        &self.runtime_dir
    }

    pub fn client(&self) -> Client {
        Client::connect(&self.address.to_string()).unwrap_or_else(|err| {
            panic!(
                "failed to connect to blob-kv-server at {}: {err}\n--- server stdout ---\n{}\n--- server stderr ---\n{}",
                self.address,
                self.stdout(),
                self.stderr()
            )
        })
    }

    pub fn stdout(&self) -> String {
        fs::read_to_string(&self.stdout_path).unwrap_or_default()
    }

    pub fn stderr(&self) -> String {
        fs::read_to_string(&self.stderr_path).unwrap_or_default()
    }

    pub fn stop(&mut self) {
        self.terminate();
    }

    pub fn restart(&mut self) {
        self.stop();
        if let Err(err) = self.launch() {
            panic!("failed to restart blob-kv-server: {err}");
        }
    }

    fn launch(&mut self) -> Result<(), ServerStartError> {
        self.stop();

        let previous_address = self.address;
        let previous_port = read_port_file(&port_path(self.runtime_dir())).ok();

        // Ask the OS for a port so there is no gap between choosing a free
        // port and the server binding it.
        self.address = SocketAddr::from(([127, 0, 0, 1], 0));

        let stdout = File::create(&self.stdout_path).map_err(ServerStartError::Io)?;
        let stderr = File::create(&self.stderr_path).map_err(ServerStartError::Io)?;

        let child = Command::new(server_binary())
            .arg("--host")
            .arg(self.address.ip().to_string())
            .arg("--port")
            .arg(self.address.port().to_string())
            .arg("--data-dir")
            .arg(&self.data_dir)
            .arg("--runtime-dir")
            .arg(self.runtime_dir())
            .env("RUST_LOG", "debug")
            .current_dir(self.temp_dir.path())
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .spawn()
            .map_err(ServerStartError::Spawn)?;

        self.child = Some(child);

        if let Err(err) = self.wait_until_ready(previous_address, previous_port) {
            self.stop();
            return Err(err);
        }

        Ok(())
    }

    fn wait_until_ready(
        &mut self,
        previous_address: SocketAddr,
        previous_port: Option<(u16, Option<SystemTime>)>,
    ) -> Result<(), ServerStartError> {
        let port_path = port_path(self.runtime_dir());
        let deadline = Instant::now() + STARTUP_TIMEOUT;

        loop {
            if let Some(child) = self.child.as_mut() {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        let (stdout, stderr) = (self.stdout(), self.stderr());
                        return Err(ServerStartError::Exited {
                            status,
                            stdout,
                            stderr,
                        });
                    }
                    Ok(None) => {}
                    Err(err) => return Err(ServerStartError::Io(err)),
                }
            }

            // The server writes its OS-assigned port to the runtime directory
            // once it is listening. Ignore a stale file left by an earlier
            // server, unless it was rewritten for this launch.
            if let Ok((port, modified)) = read_port_file(&port_path) {
                let is_current = match &previous_port {
                    None => true,
                    Some((stale_port, stale_modified)) => {
                        port != *stale_port
                            || (previous_address.port() != 0 && port == previous_address.port())
                            || modified != *stale_modified
                    }
                };

                if is_current {
                    self.address = SocketAddr::from(([127, 0, 0, 1], port));
                }
            }

            // The server has no explicit ready message, so poll the address
            // with a bounded timeout instead of sleeping for a fixed period.
            if self.address.port() != 0
                && TcpStream::connect_timeout(&self.address, Duration::from_millis(100)).is_ok()
            {
                return Ok(());
            }

            if Instant::now() >= deadline {
                let (stdout, stderr) = (self.stdout(), self.stderr());
                return Err(ServerStartError::Timeout {
                    timeout: STARTUP_TIMEOUT,
                    address: self.address,
                    stdout,
                    stderr,
                });
            }

            thread::sleep(Duration::from_millis(10));
        }
    }

    fn terminate(&mut self) -> Option<ExitStatus> {
        let mut child = self.child.take()?;

        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => {}
        }

        // The server does not install a signal handler, so SIGTERM makes it
        // exit promptly and lets the OS flush its append-only log writes.
        unsafe {
            libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
        }

        let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        return child.wait().ok();
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => {
                    let _ = child.kill();
                    return child.wait().ok();
                }
            }
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug)]
pub enum ServerStartError {
    Io(io::Error),
    Spawn(io::Error),
    Exited {
        status: ExitStatus,
        stdout: String,
        stderr: String,
    },
    Timeout {
        timeout: Duration,
        address: SocketAddr,
        stdout: String,
        stderr: String,
    },
}

impl ServerStartError {
    pub fn status(&self) -> Option<ExitStatus> {
        match self {
            Self::Exited { status, .. } => Some(*status),
            _ => None,
        }
    }

    pub fn stdout(&self) -> &str {
        match self {
            Self::Exited { stdout, .. } | Self::Timeout { stdout, .. } => stdout,
            _ => "",
        }
    }

    pub fn stderr(&self) -> &str {
        match self {
            Self::Exited { stderr, .. } | Self::Timeout { stderr, .. } => stderr,
            _ => "",
        }
    }
}

impl fmt::Display for ServerStartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) | Self::Spawn(err) => write!(f, "{err}"),
            Self::Exited {
                status,
                stdout,
                stderr,
            } => write!(
                f,
                "server exited before becoming ready with {status}\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}"
            ),
            Self::Timeout {
                timeout,
                address,
                stdout,
                stderr,
            } => write!(
                f,
                "server did not become ready at {address} within {timeout:?}\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}"
            ),
        }
    }
}

impl std::error::Error for ServerStartError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) | Self::Spawn(err) => Some(err),
            _ => None,
        }
    }
}

fn port_path(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("port")
}

fn read_port_file(path: &Path) -> io::Result<(u16, Option<SystemTime>)> {
    let modified = fs::metadata(path)?.modified().ok();
    let contents = fs::read_to_string(path)?;
    let port = contents.trim().parse().map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid port in {}: {err}", path.display()),
        )
    })?;

    Ok((port, modified))
}

fn server_binary() -> PathBuf {
    binary_path("blob-kv-server-e2e")
}

// Resolve a binary built from this package. Cargo sets CARGO_BIN_EXE_<name>
// for integration tests; the fallbacks cover custom target directories.
fn binary_path(name: &str) -> PathBuf {
    let env_name = format!("CARGO_BIN_EXE_{name}");
    if let Some(path) = std::env::var_os(&env_name) {
        return PathBuf::from(path);
    }

    let file_name = format!("{name}{}", std::env::consts::EXE_SUFFIX);

    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let candidate = PathBuf::from(target_dir).join(&file_name);
        if candidate.exists() {
            return candidate;
        }
    }

    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let candidate = manifest_dir
        .join("..")
        .join("target")
        .join(profile)
        .join(&file_name);
    if candidate.exists() {
        return candidate;
    }

    cargo_bin(name)
}

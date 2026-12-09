mod common;

use std::{fs, net::TcpStream, time::Duration};

use common::{TestClient, TestServer};
use predicates::prelude::*;

#[test]
fn server_can_bind_to_an_os_assigned_port_and_writes_socket_file() {
    let server = TestServer::start();
    let address = server.address();

    assert_ne!(address.port(), 0);

    let socket_path = server.data_dir().join("server").join("socket");
    let socket = fs::read_to_string(&socket_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", socket_path.display()));
    assert_eq!(socket.trim(), address.to_string());

    let client = TestClient::new(server.data_dir());
    client.set("port-zero", "works").assert_success();
    client
        .get("port-zero")
        .assert_success()
        .assert_stdout(predicate::str::contains("works"));
}

#[test]
fn server_starts_and_serves_requests() {
    let server = TestServer::start();
    let client = TestClient::new(server.data_dir());

    assert_ne!(server.address().port(), 0);

    client.set("lifecycle", "running").assert_success();
    client
        .get("lifecycle")
        .assert_success()
        .assert_stdout(predicate::str::contains("running"));
}

#[test]
fn server_does_not_serve_requests_after_shutdown() {
    let mut server = TestServer::start();
    let address = server.address();
    let client = TestClient::new(server.data_dir());

    client.set("before-shutdown", "value").assert_success();
    server.stop();

    let result = client.get("before-shutdown");
    result
        .assert_failure()
        .assert_code(1)
        .assert_stderr(predicate::str::contains("failed to connect"));

    assert!(
        TcpStream::connect_timeout(&address, Duration::from_millis(250)).is_err(),
        "server still accepted a connection after shutdown"
    );
}

#[test]
fn server_can_restart_with_previous_data() {
    let mut server = TestServer::start();
    let client = TestClient::new(server.data_dir());

    client.set("persisted", "yes").assert_success();

    server.restart();

    let client = TestClient::new(server.data_dir());
    let result = client.get("persisted");
    result
        .assert_success()
        .assert_stdout(predicate::str::contains("yes"));
    assert_eq!(result.stdout(), "yes");
}

#[test]
fn a_second_server_cannot_acquire_the_locked_log_file() {
    let mut server = TestServer::start();
    let client = TestClient::new(server.data_dir());

    client.set("locked", "yes").assert_success();

    let err = match TestServer::try_start_with_data_dir(server.data_dir()) {
        Ok(second) => panic!("second server unexpectedly started on {}", second.address()),
        Err(err) => err,
    };

    assert_eq!(
        err.status().and_then(|status| status.code()),
        Some(1),
        "unexpected second-server status: {err}"
    );
    assert!(
        err.stdout().contains("Failed to initialize engine"),
        "missing engine initialization error in server stdout: {}",
        err.stdout()
    );
    assert!(
        err.stdout().contains("Lock") || err.stdout().contains("WouldBlock"),
        "missing log lock error in server stdout: {}",
        err.stdout()
    );

    // The failed second server must not affect the running one.
    client
        .get("locked")
        .assert_success()
        .assert_stdout(predicate::str::contains("yes"));

    // Once the first server stops, the lock is released and the log can be
    // opened by a new server.
    server.stop();
    let reopened = TestServer::start_with_data_dir(server.data_dir());
    let client = TestClient::new(reopened.data_dir());
    client
        .get("locked")
        .assert_success()
        .assert_stdout(predicate::str::contains("yes"));
}

mod common;

use std::{fs, net::TcpStream, time::Duration};

use blob_kv_client::{Client, Error as ClientError};
use blob_kv_protocol::Status;
use common::TestServer;

#[test]
fn server_can_bind_to_an_os_assigned_port_and_writes_port_file() {
    let server = TestServer::start();
    let address = server.address();

    assert_ne!(address.port(), 0);

    let port_path = server.runtime_dir().join("port");
    let port = fs::read_to_string(&port_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", port_path.display()));
    assert_eq!(port, address.port().to_string());
    assert!(
        !server.data_dir().join("port").exists(),
        "runtime port file was written to the data directory"
    );

    let mut client = server.client();
    let set = client.set("port-zero", "works").expect("failed to set key");
    assert_eq!(set.status, Status::Stored);

    let get = client.get("port-zero").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("works"));
}

#[test]
fn server_starts_and_serves_requests() {
    let server = TestServer::start();
    let mut client = server.client();

    assert_ne!(server.address().port(), 0);

    let set = client
        .set("lifecycle", "running")
        .expect("failed to set key");
    assert_eq!(set.status, Status::Stored);

    let get = client.get("lifecycle").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("running"));
}

#[test]
fn server_does_not_serve_requests_after_shutdown() {
    let mut server = TestServer::start();
    let address = server.address();

    {
        let mut client = server.client();
        let set = client
            .set("before-shutdown", "value")
            .expect("failed to set key");
        assert_eq!(set.status, Status::Stored);
    }

    server.stop();

    assert!(matches!(
        Client::connect(&address.to_string()),
        Err(ClientError::Connect { .. })
    ));
    assert!(
        TcpStream::connect_timeout(&address, Duration::from_millis(250)).is_err(),
        "server still accepted a connection after shutdown"
    );
}

#[test]
fn server_can_restart_with_previous_data() {
    let mut server = TestServer::start();

    {
        let mut client = server.client();
        let set = client.set("persisted", "yes").expect("failed to set key");
        assert_eq!(set.status, Status::Stored);
    }

    server.restart();

    let mut client = server.client();
    let get = client.get("persisted").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("yes"));
}

#[test]
fn a_second_server_cannot_acquire_the_locked_log_file() {
    let mut server = TestServer::start();
    let mut client = server.client();

    let set = client.set("locked", "yes").expect("failed to set key");
    assert_eq!(set.status, Status::Stored);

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
    let get = client.get("locked").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("yes"));

    // Once the first server stops, the lock is released and the log can be
    // opened by a new server.
    server.stop();
    let reopened = TestServer::start_with_data_dir(server.data_dir());
    let mut client = reopened.client();

    let get = client.get("locked").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("yes"));
}

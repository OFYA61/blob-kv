mod common;

use blob_kv_protocol::Status;
use common::TestServer;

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

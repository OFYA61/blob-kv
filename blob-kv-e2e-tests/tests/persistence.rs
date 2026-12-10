mod common;

use std::fs;

use blob_kv_protocol::Status;
use common::TestServer;

#[test]
fn values_survive_restart_with_same_data_dir() {
    let mut server = TestServer::start();
    let data_dir = server.data_dir().to_path_buf();

    {
        let mut client = server.client();

        assert_eq!(
            client
                .set("alpha", "one")
                .expect("failed to set alpha")
                .status,
            Status::Stored
        );
        assert_eq!(
            client
                .set("beta", "two")
                .expect("failed to set beta")
                .status,
            Status::Stored
        );
        assert_eq!(
            client
                .set("gamma", "three")
                .expect("failed to set gamma")
                .status,
            Status::Stored
        );
        assert_eq!(
            client
                .set("overwritten", "old")
                .expect("failed to set old value")
                .status,
            Status::Stored
        );
        assert_eq!(
            client
                .set("overwritten", "new")
                .expect("failed to overwrite value")
                .status,
            Status::Stored
        );
        assert_eq!(
            client.del("gamma").expect("failed to delete gamma").status,
            Status::Deleted
        );
    }

    server.stop();
    let log_dir = data_dir.join("logs");
    assert!(log_dir.is_dir(), "log directory was removed unexpectedly");

    let log_file = fs::read_dir(&log_dir)
        .expect("failed to read log directory")
        .next()
        .expect("log directory is empty")
        .expect("failed to read log entry")
        .path();
    assert!(
        log_file.metadata().expect("log metadata").len() > 0,
        "log file is empty"
    );

    // Keep the first server (and therefore its temporary directory) alive
    // while the new server opens the same data directory.
    let restarted = TestServer::start_with_data_dir(&data_dir);
    let mut client = restarted.client();

    let alpha = client.get("alpha").expect("failed to get alpha");
    assert_eq!(alpha.status, Status::Ok);
    assert_eq!(alpha.payload.as_deref(), Some("one"));

    let beta = client.get("beta").expect("failed to get beta");
    assert_eq!(beta.status, Status::Ok);
    assert_eq!(beta.payload.as_deref(), Some("two"));

    let overwritten = client
        .get("overwritten")
        .expect("failed to get overwritten key");
    assert_eq!(overwritten.status, Status::Ok);
    assert_eq!(overwritten.payload.as_deref(), Some("new"));

    let deleted = client.get("gamma").expect("failed to get deleted key");
    assert_eq!(deleted.status, Status::KeyNotFound);
    assert_eq!(deleted.payload, None);
}

#[test]
fn newly_written_values_survive_a_restart() {
    let mut server = TestServer::start();

    {
        let mut client = server.client();
        let set = client.set("first", "before").expect("failed to set key");
        assert_eq!(set.status, Status::Stored);
    }

    server.restart();

    {
        let mut client = server.client();

        let first = client.get("first").expect("failed to get first key");
        assert_eq!(first.status, Status::Ok);
        assert_eq!(first.payload.as_deref(), Some("before"));

        let set = client.set("second", "after").expect("failed to set key");
        assert_eq!(set.status, Status::Stored);
    }

    server.restart();

    let mut client = server.client();

    let first = client.get("first").expect("failed to get first key");
    assert_eq!(first.status, Status::Ok);
    assert_eq!(first.payload.as_deref(), Some("before"));

    let second = client.get("second").expect("failed to get second key");
    assert_eq!(second.status, Status::Ok);
    assert_eq!(second.payload.as_deref(), Some("after"));
}

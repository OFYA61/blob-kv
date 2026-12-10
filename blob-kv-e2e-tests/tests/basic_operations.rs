mod common;

use blob_kv_protocol::Status;
use common::TestServer;

#[test]
fn set_get_and_delete_round_trip() {
    let server = TestServer::start();
    let mut client = server.client();

    let set = client.set("username", "alice").expect("failed to set key");
    assert_eq!(set.status, Status::Stored);
    assert_eq!(set.payload, None);

    let get = client.get("username").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("alice"));

    let deleted = client.del("username").expect("failed to delete key");
    assert_eq!(deleted.status, Status::Deleted);
    assert_eq!(deleted.payload, None);

    let missing = client.get("username").expect("failed to get deleted key");
    assert_eq!(missing.status, Status::KeyNotFound);
    assert_eq!(missing.payload, None);
}

#[test]
fn empty_values_are_distinct_from_missing_keys() {
    let server = TestServer::start();
    let mut client = server.client();

    let set = client.set("empty", "").expect("failed to set empty value");
    assert_eq!(set.status, Status::Stored);
    assert_eq!(set.payload, None);

    let get = client.get("empty").expect("failed to get empty value");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload, None);

    let deleted = client.del("empty").expect("failed to delete empty value");
    assert_eq!(deleted.status, Status::Deleted);

    let missing = client.get("empty").expect("failed to get deleted key");
    assert_eq!(missing.status, Status::KeyNotFound);
    assert_eq!(missing.payload, None);
}

mod common;

use blob_kv_protocol::Status;
use common::TestServer;

#[test]
fn getting_a_missing_key_reports_key_not_found() {
    let server = TestServer::start();
    let mut client = server.client();

    let response = client.get("does-not-exist").expect("failed to get key");
    assert_eq!(response.status, Status::KeyNotFound);
    assert_eq!(response.payload, None);
}

#[test]
fn deleting_a_missing_key_reports_key_not_found() {
    let server = TestServer::start();
    let mut client = server.client();

    let first_delete = client
        .del("does-not-exist")
        .expect("failed to delete missing key");
    assert_eq!(first_delete.status, Status::KeyNotFound);
    assert_eq!(first_delete.payload, None);

    let second_delete = client
        .del("does-not-exist")
        .expect("failed to delete missing key again");
    assert_eq!(second_delete.status, Status::KeyNotFound);
    assert_eq!(second_delete.payload, None);

    let get = client.get("does-not-exist").expect("failed to get key");
    assert_eq!(get.status, Status::KeyNotFound);
    assert_eq!(get.payload, None);
}

#[test]
fn deleting_an_existing_key_twice_reports_missing_on_second_delete() {
    let server = TestServer::start();
    let mut client = server.client();

    let set = client.set("temporary", "value").expect("failed to set key");
    assert_eq!(set.status, Status::Stored);

    let first_delete = client.del("temporary").expect("failed to delete key");
    assert_eq!(first_delete.status, Status::Deleted);
    assert_eq!(first_delete.payload, None);

    let second_delete = client.del("temporary").expect("failed to delete key again");
    assert_eq!(second_delete.status, Status::KeyNotFound);
    assert_eq!(second_delete.payload, None);

    let get = client.get("temporary").expect("failed to get deleted key");
    assert_eq!(get.status, Status::KeyNotFound);
    assert_eq!(get.payload, None);
}

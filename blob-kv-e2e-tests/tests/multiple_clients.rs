mod common;

use blob_kv_protocol::Status;
use common::TestServer;

#[test]
fn two_clients_can_read_write_and_delete_interleaved() {
    let server = TestServer::start();
    let mut first = server.client();
    let mut second = server.client();

    // Both connections can write without affecting each other.
    let set = first.set("first-client", "one").expect("failed to set key");
    assert_eq!(set.status, Status::Stored);

    let set = second
        .set("second-client", "two")
        .expect("failed to set key");
    assert_eq!(set.status, Status::Stored);

    // Each client can read keys written by the other.
    let get = first.get("second-client").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("two"));

    let get = second.get("first-client").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("one"));

    // A write from one client is visible to the other.
    let set = second
        .set("first-client", "updated")
        .expect("failed to overwrite key");
    assert_eq!(set.status, Status::Stored);

    let get = first.get("first-client").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("updated"));

    // A delete from one client is visible to the other.
    let deleted = first.del("second-client").expect("failed to delete key");
    assert_eq!(deleted.status, Status::Deleted);

    let get = second.get("second-client").expect("failed to get key");
    assert_eq!(get.status, Status::KeyNotFound);
    assert_eq!(get.payload, None);

    // Both connections remain usable after the delete.
    let set = first
        .set("after-delete", "works")
        .expect("failed to set key");
    assert_eq!(set.status, Status::Stored);

    let get = second.get("after-delete").expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("works"));
}

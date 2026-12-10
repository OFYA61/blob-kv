mod common;

use blob_kv_protocol::Status;
use common::TestServer;

#[test]
fn sequence_of_operations_returns_most_recent_values() {
    let server = TestServer::start();
    let mut client = server.client();

    assert_eq!(
        client
            .set("alpha", "1")
            .expect("failed to set alpha")
            .status,
        Status::Stored
    );
    assert_eq!(
        client.set("beta", "2").expect("failed to set beta").status,
        Status::Stored
    );
    assert_eq!(
        client
            .set("gamma", "3")
            .expect("failed to set gamma")
            .status,
        Status::Stored
    );

    let alpha = client.get("alpha").expect("failed to get alpha");
    assert_eq!(alpha.status, Status::Ok);
    assert_eq!(alpha.payload.as_deref(), Some("1"));

    let beta = client.get("beta").expect("failed to get beta");
    assert_eq!(beta.status, Status::Ok);
    assert_eq!(beta.payload.as_deref(), Some("2"));

    let gamma = client.get("gamma").expect("failed to get gamma");
    assert_eq!(gamma.status, Status::Ok);
    assert_eq!(gamma.payload.as_deref(), Some("3"));

    // Overwriting a key must return the newest value.
    let overwrite = client
        .set("alpha", "10")
        .expect("failed to overwrite alpha");
    assert_eq!(overwrite.status, Status::Stored);

    let overwritten = client.get("alpha").expect("failed to get overwritten key");
    assert_eq!(overwritten.status, Status::Ok);
    assert_eq!(overwritten.payload.as_deref(), Some("10"));

    // Deleting one key leaves the others untouched.
    let deleted = client.del("beta").expect("failed to delete beta");
    assert_eq!(deleted.status, Status::Deleted);

    let missing = client.get("beta").expect("failed to get deleted key");
    assert_eq!(missing.status, Status::KeyNotFound);
    assert_eq!(missing.payload, None);

    let gamma = client.get("gamma").expect("failed to get gamma");
    assert_eq!(gamma.status, Status::Ok);
    assert_eq!(gamma.payload.as_deref(), Some("3"));

    // A key can be recreated after deletion.
    let recreated = client.set("beta", "20").expect("failed to recreate beta");
    assert_eq!(recreated.status, Status::Stored);

    let beta = client.get("beta").expect("failed to get recreated key");
    assert_eq!(beta.status, Status::Ok);
    assert_eq!(beta.payload.as_deref(), Some("20"));
}

#[test]
fn keys_and_values_with_spaces_and_unicode_round_trip() {
    let server = TestServer::start();
    let mut client = server.client();

    let set = client
        .set("hello world", "first value")
        .expect("failed to set key with spaces");
    assert_eq!(set.status, Status::Stored);

    let get = client
        .get("hello world")
        .expect("failed to get key with spaces");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("first value"));

    let unicode = client
        .set("clé-日本語-🔑", "héllo 🌍 — Ω")
        .expect("failed to set unicode key");
    assert_eq!(unicode.status, Status::Stored);

    let get = client
        .get("clé-日本語-🔑")
        .expect("failed to get unicode key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("héllo 🌍 — Ω"));

    // Overwrite the spaced key and verify the old value is gone.
    let overwrite = client
        .set("hello world", "second value")
        .expect("failed to overwrite key with spaces");
    assert_eq!(overwrite.status, Status::Stored);

    let updated = client
        .get("hello world")
        .expect("failed to get updated key");
    assert_eq!(updated.status, Status::Ok);
    assert_eq!(updated.payload.as_deref(), Some("second value"));
}

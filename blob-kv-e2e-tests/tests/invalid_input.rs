mod common;

use std::{
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

use blob_kv_protocol::Status;
use common::TestServer;

#[test]
fn server_rejects_a_malformed_protocol_request() {
    let server = TestServer::start();
    let mut stream = TcpStream::connect(server.address()).expect("failed to connect to server");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("failed to set read timeout");

    // A 16-byte request header with an invalid protocol version and no payload.
    stream
        .write_all(&[0u8; 16])
        .expect("failed to write malformed request");

    let mut header = [0u8; 16];
    stream
        .read_exact(&mut header)
        .expect("failed to read invalid-request response");

    assert_eq!(header[0], 1, "unexpected response version");
    assert_eq!(
        header[1],
        Status::InvalidRequest.encode(),
        "expected the InvalidRequest status"
    );

    // The server must remain usable after rejecting the malformed request.
    let mut client = server.client();

    let set = client
        .set("after-invalid-request", "still alive")
        .expect("failed to set key");
    assert_eq!(set.status, Status::Stored);

    let get = client
        .get("after-invalid-request")
        .expect("failed to get key");
    assert_eq!(get.status, Status::Ok);
    assert_eq!(get.payload.as_deref(), Some("still alive"));
}

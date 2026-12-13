mod common;

use std::{
    io::{Read, Write},
    net::{Shutdown, TcpStream},
    thread,
    time::Duration,
};

use blob_kv_protocol::{
    OpCode, REQUEST_HEADER_LENGTH, RESPONSE_HEADER_LENGTH, Request, Response, Status,
};
use common::TestServer;

#[test]
fn server_handles_a_request_split_across_writes() {
    let server = TestServer::start();
    let mut stream = TcpStream::connect(server.address()).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stream.set_nodelay(true).unwrap();

    let request = Request::new(OpCode::Set, "split", Some("value"))
        .expect("create request")
        .encode();
    // Header (16) + opcode (1) + key length (4) + 2 bytes of the key.
    let split = REQUEST_HEADER_LENGTH as usize + 1 + 4 + 2;

    stream
        .write_all(&request[..split])
        .expect("write first part");
    stream.flush().unwrap();
    thread::sleep(Duration::from_millis(50));
    stream
        .write_all(&request[split..])
        .expect("write second part");

    assert_eq!(read_response(&mut stream).status, Status::Stored);

    // The connection is still usable afterwards.
    let get = Request::new(OpCode::Get, "split", None).unwrap().encode();
    stream.write_all(&get).unwrap();
    let response = read_response(&mut stream);
    assert_eq!(response.status, Status::Ok);
    assert_eq!(response.payload.as_deref(), Some("value"));
}

#[test]
fn server_handles_two_requests_in_one_write() {
    let server = TestServer::start();
    let mut stream = TcpStream::connect(server.address()).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();

    let mut batch = Request::new(OpCode::Set, "a", Some("1")).unwrap().encode();
    batch.extend(Request::new(OpCode::Set, "b", Some("2")).unwrap().encode());
    stream.write_all(&batch).expect("write two requests");

    assert_eq!(read_response(&mut stream).status, Status::Stored);
    assert_eq!(read_response(&mut stream).status, Status::Stored);
}

#[test]
fn server_survives_a_disconnect_mid_request() {
    let server = TestServer::start();

    let mut stream = TcpStream::connect(server.address()).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();

    let request = Request::new(OpCode::Set, "cut-off", Some("value"))
        .unwrap()
        .encode();
    stream
        .write_all(&request[..request.len() - 1])
        .expect("write partial request");
    stream.shutdown(Shutdown::Write).expect("half-close");

    // The server reports the incomplete request, then closes the connection.
    assert_eq!(read_response(&mut stream).status, Status::InvalidRequest);

    // The partial SET had no effect, and the server still serves other clients.
    let mut client = server.client();
    assert_eq!(client.get("cut-off").unwrap().status, Status::KeyNotFound);
    assert_eq!(
        client.set("after", "disconnect").unwrap().status,
        Status::Stored
    );
}

fn read_response(stream: &mut TcpStream) -> Response {
    let header_len = RESPONSE_HEADER_LENGTH as usize;
    let mut header = [0u8; RESPONSE_HEADER_LENGTH as usize];
    stream
        .read_exact(&mut header)
        .expect("read response header");

    let payload_len =
        u32::from_be_bytes(header[2..6].try_into().expect("response payload length")) as usize;
    let mut frame = vec![0u8; header_len + payload_len];
    frame[..header_len].copy_from_slice(&header);
    stream
        .read_exact(&mut frame[header_len..])
        .expect("read response payload");

    Response::decode(&frame).expect("decode response")
}

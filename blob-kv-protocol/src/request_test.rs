use super::*;

#[cfg(test)]
mod test {
    use std::assert_matches;

    use super::*;

    /// Encoding for
    /// ```
    /// Request::new(OpCode::Set, "Hello", Some("World"));
    /// ```
    const SET_ENCODING: [u8; 35] = [
        1, // version
        0, 0, 0, 19, // payload length
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // reserved header bytes
        1, // opcode SET
        0, 0, 0, 5, // key length
        72, 101, 108, 108, 111, // "Hello"
        0, 0, 0, 5, // value length
        87, 111, 114, 108, 100, // "World"
    ];

    /// Encoding for
    /// ```
    /// Request::new(OpCode::Get, "Hello", None);
    /// ```
    const GET_ENCODING: [u8; 26] = [
        1, // version
        0, 0, 0, 10, // payload length
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // reserved header bytes
        2, // opcode GET
        0, 0, 0, 5, // key length
        72, 101, 108, 108, 111, // "Hello"
    ];

    const INVALID_UTF8: [u8; 2] = [0xFF, 0xFE];

    #[test]
    fn it_does_not_create_request_with_empty_key() {
        assert_eq!(
            Request::new(OpCode::Set, "", Some("World")),
            Err(RequestCreateError::InvalidKey("".to_string()))
        );
        assert_eq!(
            Request::new(OpCode::Get, "", None),
            Err(RequestCreateError::InvalidKey("".to_string()))
        );
    }

    #[test]
    fn it_does_not_create_set_request_without_value() {
        assert_eq!(
            Request::new(OpCode::Set, "Hello", None),
            Err(RequestCreateError::MissingValue)
        );
    }

    #[test]
    fn it_does_not_create_request_with_unexpected_value() {
        assert_eq!(
            Request::new(OpCode::Get, "Hello", Some("World")),
            Err(RequestCreateError::UnexpectedValue)
        );
        assert_eq!(
            Request::new(OpCode::Delete, "Hello", Some("World")),
            Err(RequestCreateError::UnexpectedValue)
        );
    }

    #[test]
    fn it_encodes_set() {
        let request = Request::new(OpCode::Set, "Hello", Some("World")).unwrap();
        assert_eq!(request.encode().as_slice(), SET_ENCODING);
    }

    #[test]
    fn it_encodes_get() {
        let request = Request::new(OpCode::Get, "Hello", None).unwrap();
        assert_eq!(request.encode().as_slice(), GET_ENCODING);
    }

    #[test]
    fn it_encodes_and_decodes_set() {
        let request = Request::new(OpCode::Set, "Hello", Some("World")).unwrap();
        let decoded_request = Request::decode(&request.encode()).unwrap();
        assert_eq!(decoded_request, request);
    }

    #[test]
    fn it_encodes_and_decodes_get() {
        let request = Request::new(OpCode::Get, "Hello", None).unwrap();
        let decoded_request = Request::decode(&request.encode()).unwrap();
        assert_eq!(decoded_request, request);
    }

    #[test]
    fn it_encodes_and_decodes_delete() {
        let request = Request::new(OpCode::Delete, "Hello", None).unwrap();
        let decoded_request = Request::decode(&request.encode()).unwrap();
        assert_eq!(decoded_request, request);
    }

    #[test]
    fn it_encodes_and_decodes_empty_value() {
        let request = Request::new(OpCode::Set, "Hello", Some("")).unwrap();
        let encoding = request.encode();
        let decoded_request = Request::decode(&encoding);
        assert_eq!(decoded_request, Ok(request));
    }

    #[test]
    fn it_decodes_set() {
        let decoded_request = Request::decode(&SET_ENCODING).unwrap();
        let expected_request = Request::new(OpCode::Set, "Hello", Some("World")).unwrap();
        assert_eq!(decoded_request, expected_request);
    }

    #[test]
    fn it_decodes_with_non_zero_reserved_header_bytes() {
        let mut encoding = SET_ENCODING;
        encoding[5..16].fill(0xFF);
        let decoded_request = Request::decode(&encoding).unwrap();
        let expected_request = Request::new(OpCode::Set, "Hello", Some("World")).unwrap();
        assert_eq!(decoded_request, expected_request);
    }

    #[test]
    fn it_decodes_get() {
        let decoded_request = Request::decode(&GET_ENCODING).unwrap();
        let expected_request = Request::new(OpCode::Get, "Hello", None).unwrap();
        assert_eq!(decoded_request, expected_request);
    }

    #[test]
    fn it_does_not_decode_when_length_is_less_than_min() {
        assert_eq!(
            Request::decode(&[1, 2, 3, 4, 5]),
            Err(RequestDecodeError::RequestSizeTooLow(5))
        );
        assert_eq!(
            Request::decode(&[0; 21]),
            Err(RequestDecodeError::RequestSizeTooLow(21))
        );
    }

    #[test]
    fn it_does_not_decode_when_payload_length_is_wrong() {
        let mut encoding = SET_ENCODING;
        encoding[1..5].copy_from_slice(&24u32.to_be_bytes()); // Modify payload length to something else
        assert_eq!(
            Request::decode(&encoding),
            Err(RequestDecodeError::PayloadLengthMismatch {
                payload_len: 24,
                expected: SET_ENCODING.len() as u32 - REQUEST_HEADER_LENGTH,
            })
        );
    }

    #[test]
    fn it_does_not_decode_when_version_is_invalid() {
        let mut encoding = SET_ENCODING;
        encoding[0] = 99; // Set invalid version
        assert_eq!(
            Request::decode(&encoding),
            Err(RequestDecodeError::InvalidVersion(99))
        );
    }

    #[test]
    fn it_does_not_decode_when_opcode_is_invalid() {
        let mut encoding = SET_ENCODING;
        encoding[16] = 99; // Set invalid opcode
        assert_eq!(
            Request::decode(&encoding),
            Err(RequestDecodeError::InvalidOp(OpCodeError::InvalidOpCode(
                99
            )))
        );
    }

    #[test]
    fn it_does_not_decode_when_key_is_empty() {
        let mut encoding = SET_ENCODING;
        encoding[17..21].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(
            Request::decode(&encoding),
            Err(RequestDecodeError::InvalidKey)
        );
    }

    #[test]
    fn it_does_not_decode_when_value_length_is_missing() {
        // A SET request without room for the value length field.
        let encoding: [u8; 22] = [
            1, // version
            0, 0, 0, 6, // payload length
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // reserved header bytes
            1, // opcode SET
            0, 0, 0, 1,  // key length
            65, // "A"
        ];
        assert_eq!(
            Request::decode(&encoding),
            Err(RequestDecodeError::UnexpectedEnd {
                needed: 26,
                available: encoding.len(),
            })
        );
    }

    #[test]
    fn it_does_not_decode_when_key_is_truncated() {
        let mut encoding = GET_ENCODING;
        encoding[17..21].copy_from_slice(&6u32.to_be_bytes());
        assert_eq!(
            Request::decode(&encoding),
            Err(RequestDecodeError::UnexpectedEnd {
                needed: 27,
                available: GET_ENCODING.len(),
            })
        );
    }

    #[test]
    fn it_does_not_decode_when_value_is_truncated() {
        let mut encoding = SET_ENCODING;
        encoding[26..30].copy_from_slice(&6u32.to_be_bytes());
        assert_eq!(
            Request::decode(&encoding),
            Err(RequestDecodeError::UnexpectedEnd {
                needed: 36,
                available: SET_ENCODING.len(),
            })
        );
    }

    #[test]
    fn it_does_not_decode_set_when_there_are_trailing_bytes() {
        let mut encoding = SET_ENCODING;
        encoding[26..30].copy_from_slice(&4u32.to_be_bytes());
        assert_eq!(
            Request::decode(&encoding),
            Err(RequestDecodeError::TrailingBytes { extra: 1 })
        );
    }

    #[test]
    fn it_does_not_decode_get_when_there_are_trailing_bytes() {
        let mut encoding = GET_ENCODING;
        encoding[17..21].copy_from_slice(&4u32.to_be_bytes());
        assert_eq!(
            Request::decode(&encoding),
            Err(RequestDecodeError::TrailingBytes { extra: 1 })
        );
    }

    #[test]
    fn it_does_not_decode_when_key_is_invalid_utf8_bytes() {
        let mut encoding = SET_ENCODING;
        encoding[21] = INVALID_UTF8[0];
        encoding[22] = INVALID_UTF8[1];
        assert_matches!(
            Request::decode(&encoding),
            Err(RequestDecodeError::InvalidUtf8(_))
        );
    }

    #[test]
    fn it_does_not_decode_when_value_is_invalid_utf8_bytes() {
        let mut encoding = SET_ENCODING;
        encoding[30] = INVALID_UTF8[0];
        encoding[31] = INVALID_UTF8[1];
        assert_matches!(
            Request::decode(&encoding),
            Err(RequestDecodeError::InvalidUtf8(_))
        );
    }
}

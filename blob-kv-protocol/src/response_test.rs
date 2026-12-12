use super::*;

#[cfg(test)]
mod test {
    use std::assert_matches;

    use super::*;

    /// Encoding for
    /// ```
    /// Response::new(Status::Ok, Some("World"));
    /// ```
    const ENCODING: [u8; 21] = [
        1, // version
        0, // status OK
        0, 0, 0, 5, // payload length
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // reserved header bytes
        87, 111, 114, 108, 100, // "World"
    ];

    const INVALID_UTF8: [u8; 2] = [0xFF, 0xFE];

    #[test]
    fn it_encodes() {
        let response = Response::new(Status::Ok, Some("World")).unwrap();
        assert_eq!(response.encode().as_slice(), ENCODING);
    }

    #[test]
    fn it_encodes_and_decodes() {
        let response = Response::new(Status::Ok, Some("World")).unwrap();
        let decoded_response = Response::decode(&response.encode()).unwrap();
        assert_eq!(decoded_response, response);
    }

    #[test]
    fn it_decodes() {
        let decoded_response = Response::decode(&ENCODING).unwrap();
        let expected_response = Response::new(Status::Ok, Some("World")).unwrap();
        assert_eq!(decoded_response, expected_response);
    }

    #[test]
    fn it_decodes_with_non_zero_reserved_header_bytes() {
        let mut encoding = ENCODING;
        encoding[6..16].fill(0xFF);
        let decoded_response = Response::decode(&encoding).unwrap();
        let expected_response = Response::new(Status::Ok, Some("World")).unwrap();
        assert_eq!(decoded_response, expected_response);
    }

    #[test]
    fn it_encodes_and_decodes_absent_payload() {
        let response = Response::new(Status::Ok, None).unwrap();
        let encoding = response.encode();
        assert_eq!(encoding, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(Response::decode(&encoding), Ok(response));
    }

    #[test]
    fn it_treats_empty_payload_as_absent() {
        let response = Response::new(Status::Ok, Some("")).unwrap();
        assert_eq!(response, Response::new(Status::Ok, None).unwrap());
    }

    #[test]
    fn it_encodes_and_decodes_error_status_with_payload() {
        let response = Response::new(Status::InternalServerError, Some("boom")).unwrap();
        let decoded_response = Response::decode(&response.encode()).unwrap();
        assert_eq!(decoded_response, response);
    }

    #[test]
    fn it_encodes_and_decodes_stored_status() {
        let response = Response::new(Status::Stored, None).unwrap();
        let decoded_response = Response::decode(&response.encode()).unwrap();
        assert_eq!(decoded_response, response);
    }

    #[test]
    fn it_encodes_and_decodes_deleted_status() {
        let response = Response::new(Status::Deleted, None).unwrap();
        let decoded_response = Response::decode(&response.encode()).unwrap();
        assert_eq!(decoded_response, response);
    }

    #[test]
    fn it_does_not_decode_when_length_is_less_than_min() {
        assert_eq!(
            Response::decode(&[1, 2, 3, 4, 5]),
            Err(ResponseDecodeError::ResponseSizeTooLow(5))
        );
        assert_eq!(
            Response::decode(&[0; 15]),
            Err(ResponseDecodeError::ResponseSizeTooLow(15))
        );
    }

    #[test]
    fn it_does_not_decode_when_payload_is_truncated() {
        let mut encoding = ENCODING;
        encoding[2..6].copy_from_slice(&6u32.to_be_bytes());
        assert_eq!(
            Response::decode(&encoding),
            Err(ResponseDecodeError::UnexpectedEnd {
                needed: 22,
                available: ENCODING.len(),
            })
        );
    }

    #[test]
    fn it_does_not_decode_when_there_are_trailing_bytes() {
        let mut encoding = ENCODING;
        encoding[2..6].copy_from_slice(&4u32.to_be_bytes());
        assert_eq!(
            Response::decode(&encoding),
            Err(ResponseDecodeError::TrailingBytes { extra: 1 })
        );
    }

    #[test]
    fn it_does_not_decode_when_version_is_invalid() {
        let mut encoding = ENCODING;
        encoding[0] = 99; // Set invalid version
        assert_eq!(
            Response::decode(&encoding),
            Err(ResponseDecodeError::InvalidVersion(99))
        );
    }

    #[test]
    fn it_does_not_decode_when_status_is_invalid() {
        let mut encoding = ENCODING;
        encoding[1] = 99; // Set invalid status
        assert_eq!(
            Response::decode(&encoding),
            Err(ResponseDecodeError::InvalidStatus(
                StatusError::InvalidStatus(99)
            ))
        );
    }

    #[test]
    fn it_does_not_decode_when_payload_is_invalid_utf8_bytes() {
        let mut encoding = ENCODING;
        encoding[16] = INVALID_UTF8[0];
        encoding[17] = INVALID_UTF8[1];
        assert_matches!(
            Response::decode(&encoding),
            Err(ResponseDecodeError::InvalidPayloadBytes(_))
        );
    }
}

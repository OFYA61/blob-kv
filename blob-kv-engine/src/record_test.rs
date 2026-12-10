#[cfg(test)]
mod test {
    use std::assert_matches;

    use super::super::*;

    /// Encoding for
    /// ```
    /// Record::new("Hello, "World", RecordOp::Set);
    /// ```
    const ENCODING: [u8; 28] = [
        28, 0, 0, 0, 1, 0, 5, 0, 0, 0, 5, 0, 0, 0, 72, 101, 108, 108, 111, 87, 111, 114, 108, 100,
        63, 71, 98, 246,
    ];
    const INVALID_UTF8: [u8; 2] = [0xFF, 0xFE];

    #[test]
    fn it_does_not_create_record_with_empty_key() {
        assert_eq!(
            Record::new("", "World", RecordOp::Set),
            Err(RecordCreateError::InvalidKey("".to_string()))
        );
    }

    #[test]
    fn it_encodes() {
        let record = Record::new("Hello", "World", RecordOp::Set).unwrap();
        assert_eq!(record.encode().as_slice(), ENCODING);
    }

    #[test]
    fn it_encodes_and_decodes() {
        let record = Record::new("Hello", "World", RecordOp::Set).unwrap();
        let decoded_record = Record::decode(&record.encode()).unwrap();
        assert_eq!(decoded_record, record);
    }

    #[test]
    fn it_decodes() {
        let decoded_record = Record::decode(&ENCODING).unwrap();
        let expected_record = Record::new("Hello", "World", RecordOp::Set).unwrap();
        assert_eq!(decoded_record, expected_record);
    }

    #[test]
    fn it_encodes_and_decodes_empty_value() {
        let record = Record::new("Hello", "", RecordOp::Del).unwrap();
        let encoding = record.encode();
        let decoded_record = Record::decode(&encoding);
        assert_eq!(decoded_record, Ok(record));
    }

    #[test]
    fn it_does_not_decode_when_length_is_less_then_min() {
        assert_eq!(
            Record::decode(&[1, 2, 3, 4, 5]),
            Err(RecordDecodeError::RecordSizeTooLow(5))
        );
        assert_eq!(
            Record::decode(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17]),
            Err(RecordDecodeError::RecordSizeTooLow(17))
        );
    }

    #[test]
    fn it_does_not_decode_when_length_is_wrong() {
        let mut encoding = ENCODING;
        encoding[0] = 32; // Modify length to something else
        assert_eq!(
            Record::decode(&encoding),
            Err(RecordDecodeError::LengthMismatch {
                len: 32,
                expected: ENCODING.len() as u32
            })
        );
    }

    #[test]
    fn it_does_not_decode_when_version_is_invalid() {
        let mut encoding = ENCODING;
        encoding[4] = 99; // Set invalid version
        assert_eq!(
            Record::decode(&encoding),
            Err(RecordDecodeError::InvalidVersion(99))
        );
    }

    #[test]
    fn it_does_not_decode_when_op_is_invalid() {
        let mut encoding = ENCODING;
        encoding[5] = 99; // Set invalid op
        assert_eq!(
            Record::decode(&encoding),
            Err(RecordDecodeError::InvalidOp(99))
        );
    }

    #[test]
    fn it_does_not_decode_when_key_is_empty() {
        let mut encoding = ENCODING;
        // Set key length to 0
        encoding[6] = 0;
        encoding[7] = 0;
        encoding[8] = 0;
        encoding[9] = 0;
        assert_eq!(
            Record::decode(&encoding),
            Err(RecordDecodeError::InvalidKey)
        );
    }

    #[test]
    fn it_does_not_decode_when_key_and_value_length_values_are_less_then_expected() {
        let mut encoding = ENCODING;
        encoding[6] -= 1;
        encoding[10] -= 1;
        assert_eq!(
            Record::decode(&encoding),
            Err(RecordDecodeError::InvalidKeyValueLength {
                key_len: 4,
                value_len: 4,
                expected: 10
            })
        );
    }

    #[test]
    fn it_does_not_decode_when_key_and_value_length_values_are_more_then_expected() {
        let mut encoding = ENCODING;
        // Set key length to
        encoding[6] += 1;
        encoding[10] += 1;
        assert_eq!(
            Record::decode(&encoding),
            Err(RecordDecodeError::InvalidKeyValueLength {
                key_len: 6,
                value_len: 6,
                expected: 10
            })
        );
    }

    #[test]
    fn it_does_not_decode_when_key_is_invalid_utf8_bytes() {
        let mut encoding = ENCODING;
        // Make first 2 bytes of the key invalid UTF8
        encoding[14] = INVALID_UTF8[0];
        encoding[15] = INVALID_UTF8[1];
        assert_matches!(
            Record::decode(&encoding),
            Err(RecordDecodeError::InvalidKeyBytes(_))
        );
    }

    #[test]
    fn it_does_not_decode_when_value_is_invalid_utf8_bytes() {
        let mut encoding = ENCODING;
        // Make first 2 bytes of the value invalid UTF8
        encoding[19] = INVALID_UTF8[0];
        encoding[20] = INVALID_UTF8[1];
        assert_matches!(
            Record::decode(&encoding),
            Err(RecordDecodeError::InvalidValueBytes(_))
        );
    }

    #[test]
    fn it_does_not_decode_when_checksum_is_wrong() {
        let mut encoding = ENCODING;
        // Modify checksum to something else
        encoding[27] = 0;
        assert_eq!(
            Record::decode(&encoding),
            Err(RecordDecodeError::ChecksumMismatch)
        );
    }
}

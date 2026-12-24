use std::string::FromUtf8Error;

use crc::CRC_32_ISO_HDLC;
use crc::Crc;

const CRC: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);

const RECORD_HEADER_LENGTH: u32 = 14;
const RECORD_CHECKSUM_LENGTH: u32 = 4;
const RECORD_MIN_LENGTH: u32 = RECORD_HEADER_LENGTH + RECORD_CHECKSUM_LENGTH; // Considering empty key and value bytes
const RECORD_ENCODING_VERSION: u8 = 1;
const RECORD_MAX_LENGTH: u32 = u32::MAX;

/// Byte encode format:
/// * record length (4 bytes)
/// * format version (1 byte)
/// * op type (1 byte)
/// * key length (4 bytes)
/// * value length (4 bytes)
/// * key bytes (variable)
/// * value bytes (variable)
/// * checksum
///
/// The numbers are stored in little-endian format
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRecord {
    pub key: String,
    pub value: String,
    pub op: RecordOp,
}

impl LogRecord {
    pub fn new(key: &str, value: &str, op: RecordOp) -> Result<Self, RecordCreateError> {
        tracing::debug!(operation=?op, key, "Record create initiated");

        if key.is_empty() {
            return Err(RecordCreateError::InvalidKey(key.to_string()));
        }

        let len =
            RECORD_HEADER_LENGTH + key.len() as u32 + value.len() as u32 + RECORD_CHECKSUM_LENGTH;

        if len == RECORD_MAX_LENGTH {
            return Err(RecordCreateError::SizeLimitExceeded {
                len,
                max_len: RECORD_MAX_LENGTH,
            });
        }

        tracing::debug!(operation=?op, key, "Record create finished");
        Ok(Self {
            key: key.to_owned(),
            value: value.to_owned(),
            op,
        })
    }

    pub fn encoded_size(&self) -> u64 {
        RECORD_HEADER_LENGTH as u64
            + self.key.len() as u64
            + self.value.len() as u64
            + RECORD_CHECKSUM_LENGTH as u64
    }

    pub fn encode(&self) -> Vec<u8> {
        let key_bytes = self.key.as_bytes();
        let key_len = key_bytes.len() as u32;

        let value_bytes = self.value.as_bytes();
        let value_len = value_bytes.len() as u32;

        let encoding_len = self.encoded_size() as u32;
        let mut encoding = Vec::with_capacity(encoding_len as usize);

        encoding.extend_from_slice(&encoding_len.to_le_bytes());
        encoding.push(RECORD_ENCODING_VERSION);
        encoding.push(self.op as u8);
        encoding.extend_from_slice(&key_len.to_le_bytes());
        encoding.extend_from_slice(&value_len.to_le_bytes());
        encoding.extend_from_slice(key_bytes);
        encoding.extend_from_slice(value_bytes);

        let checksum = CRC.checksum(&encoding);
        encoding.extend_from_slice(&checksum.to_le_bytes());

        encoding
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, RecordDecodeError> {
        let record_len = bytes.len() as u32;
        if record_len < RECORD_MIN_LENGTH {
            return Err(RecordDecodeError::RecordSizeTooLow(record_len));
        }

        if record_len == RECORD_MAX_LENGTH {
            return Err(RecordDecodeError::RecordSizeTooHigh(record_len));
        }

        // SAFETY: the minimum record length check above guarantees that every
        // fixed-size header field can be read. Variable-length fields are
        // bounds-checked before they are sliced.
        unsafe {
            let mut offset = 0;

            // Read the header
            let len = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_unchecked());
            offset += 4;
            let actual_len = bytes.len() as u32;
            if actual_len != len {
                return Err(RecordDecodeError::LengthMismatch {
                    len,
                    expected: actual_len,
                });
            }

            let version =
                u8::from_le_bytes(bytes[offset..offset + 1].try_into().unwrap_unchecked());
            offset += 1;
            if version != RECORD_ENCODING_VERSION {
                return Err(RecordDecodeError::InvalidVersion(version));
            }

            let op_byte =
                u8::from_le_bytes(bytes[offset..offset + 1].try_into().unwrap_unchecked());
            offset += 1;
            let op = RecordOp::from(op_byte).map_err(|_| RecordDecodeError::InvalidOp(op_byte))?;

            let key_len =
                u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_unchecked());
            offset += 4;
            let value_len =
                u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_unchecked());
            offset += 4;

            if key_len == 0 {
                return Err(RecordDecodeError::InvalidKey);
            }

            let expected_key_value_len = len - RECORD_HEADER_LENGTH - RECORD_CHECKSUM_LENGTH;
            if key_len + value_len != expected_key_value_len {
                return Err(RecordDecodeError::InvalidKeyValueLength {
                    key_len,
                    value_len,
                    expected: expected_key_value_len,
                });
            }

            // Read the key and value
            let key = String::from_utf8(bytes[offset..offset + key_len as usize].to_vec())
                .map_err(RecordDecodeError::InvalidKeyBytes)?;
            offset += key_len as usize;
            let value = String::from_utf8(bytes[offset..offset + value_len as usize].to_vec())
                .map_err(RecordDecodeError::InvalidValueBytes)?;
            offset += value_len as usize;

            let checksum =
                u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_unchecked());
            let checksum_expected = CRC.checksum(&bytes[0..offset]);
            if checksum != checksum_expected {
                return Err(RecordDecodeError::ChecksumMismatch);
            }

            tracing::debug!(operation=?op, key, "Record decode finished");

            Ok(LogRecord::new(&key, &value, op).unwrap_unchecked())
        }
    }
}

const HINT_RECORD_HEADER_LENGTH: u32 = 17; // record length, operation, file offset, and key length bytes
const HINT_RECORD_CHECKSUM_LENGTH: u32 = 4;
const HINT_RECORD_MIN_LENGTH: u32 = HINT_RECORD_HEADER_LENGTH + HINT_RECORD_CHECKSUM_LENGTH;
const HINT_RECORD_MAX_LENGTH: u32 = u32::MAX;

/// Byte encode format:
/// * record length (4 bytes)
/// * operation (1 byte)
/// * file offset (8 bytes)
/// * key length (4 bytes)
/// * key bytes (variable)
/// * checksum (4 bytes)
///
/// The numbers are stored in little-endian format
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HintRecord {
    pub key: String,
    pub op: RecordOp,
    pub pos: u64,
}

impl HintRecord {
    pub fn new(key: &str, op: RecordOp, pos: u64) -> Result<Self, RecordCreateError> {
        tracing::debug!(key, ?op, pos, "Hint record create initiated");

        if key.is_empty() {
            return Err(RecordCreateError::InvalidKey(key.to_string()));
        }

        let len = HINT_RECORD_HEADER_LENGTH + key.len() as u32 + HINT_RECORD_CHECKSUM_LENGTH;
        if len == HINT_RECORD_MAX_LENGTH {
            return Err(RecordCreateError::SizeLimitExceeded {
                len,
                max_len: HINT_RECORD_MAX_LENGTH,
            });
        }

        tracing::debug!(key, ?op, pos, "Hint record create finished");
        Ok(Self {
            key: key.to_owned(),
            op,
            pos,
        })
    }

    pub fn encoded_size(&self) -> u64 {
        HINT_RECORD_HEADER_LENGTH as u64
            + self.key.len() as u64
            + HINT_RECORD_CHECKSUM_LENGTH as u64
    }

    pub fn encode(&self) -> Vec<u8> {
        let key_bytes = self.key.as_bytes();
        let key_len = key_bytes.len() as u32;

        let encoding_len = self.encoded_size() as u32;
        let mut encoding = Vec::with_capacity(encoding_len as usize);

        encoding.extend_from_slice(&encoding_len.to_le_bytes());
        encoding.push(self.op as u8);
        encoding.extend_from_slice(&self.pos.to_le_bytes());
        encoding.extend_from_slice(&key_len.to_le_bytes());
        encoding.extend_from_slice(key_bytes);

        let checksum = CRC.checksum(&encoding);
        encoding.extend_from_slice(&checksum.to_le_bytes());

        encoding
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, RecordDecodeError> {
        let record_len = bytes.len() as u32;
        if record_len < HINT_RECORD_MIN_LENGTH {
            return Err(RecordDecodeError::RecordSizeTooLow(record_len));
        }

        if record_len == HINT_RECORD_MAX_LENGTH {
            return Err(RecordDecodeError::RecordSizeTooHigh(record_len));
        }

        // SAFETY: the minimum record length check above guarantees that the
        // fixed-size header fields can be read. The declared record length is
        // validated against the actual byte length before the remaining fields
        // are accessed, and the key length is validated against the space left
        // in the record before the key and checksum are sliced. The key is
        // guaranteed to be non-empty and the encoded size to be within limits,
        // so reconstructing the record at the end cannot fail.
        unsafe {
            let mut offset = 0;

            let len = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_unchecked());
            offset += 4;
            let actual_len = bytes.len() as u32;
            if actual_len != len {
                return Err(RecordDecodeError::LengthMismatch {
                    len,
                    expected: actual_len,
                });
            }

            let op_byte =
                u8::from_le_bytes(bytes[offset..offset + 1].try_into().unwrap_unchecked());
            offset += 1;
            let op = RecordOp::from(op_byte).map_err(|_| RecordDecodeError::InvalidOp(op_byte))?;

            let pos = u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap_unchecked());
            offset += 8;
            let key_len =
                u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_unchecked());
            offset += 4;

            if key_len == 0 {
                return Err(RecordDecodeError::InvalidKey);
            }

            let expected_key_len = len - HINT_RECORD_HEADER_LENGTH - HINT_RECORD_CHECKSUM_LENGTH;
            if key_len != expected_key_len {
                return Err(RecordDecodeError::LengthMismatch {
                    len: key_len,
                    expected: expected_key_len,
                });
            }

            let key = String::from_utf8(bytes[offset..offset + key_len as usize].to_vec())
                .map_err(RecordDecodeError::InvalidKeyBytes)?;
            offset += key_len as usize;

            let checksum =
                u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_unchecked());
            let checksum_expected = CRC.checksum(&bytes[0..offset]);
            if checksum != checksum_expected {
                return Err(RecordDecodeError::ChecksumMismatch);
            }

            tracing::debug!(key, ?op, pos, "Hint record decode finished");
            Ok(HintRecord::new(&key, op, pos).unwrap_unchecked())
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordOp {
    Set = 0,
    Del = 1,
}

impl RecordOp {
    fn from(byte: u8) -> Result<RecordOp, ()> {
        match byte {
            0 => Ok(RecordOp::Set),
            1 => Ok(RecordOp::Del),
            _ => Err(()),
        }
    }
}

impl std::fmt::Display for RecordOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum RecordCreateError {
    #[error("invalid key '{0}'")]
    InvalidKey(String),
    #[error("size limit exceeded, got '{len:?}' bytes, max allowed bytes '{max_len:?}'")]
    SizeLimitExceeded { len: u32, max_len: u32 },
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum RecordDecodeError {
    #[error("checksum mismatch")]
    ChecksumMismatch,
    #[error("length mismatch. Got '{len:?}', expected '{expected:?}' ")]
    LengthMismatch { len: u32, expected: u32 },
    #[error("")]
    InvalidKey,
    #[error(
        "invalid key value length, got key len '{key_len:?}' value len '{value_len:?}', expected total '{expected:?}'"
    )]
    InvalidKeyValueLength {
        key_len: u32,
        value_len: u32,
        expected: u32,
    },
    #[error("record size is below the allowed minimum, got '{0}'")]
    RecordSizeTooLow(u32),
    #[error("record size above allowed maximum of {RECORD_MAX_LENGTH}, got '{0}'")]
    RecordSizeTooHigh(u32),
    #[error("got invalid op '{0}'")]
    InvalidOp(u8),
    #[error("got invalid version '{0}'")]
    InvalidVersion(u8),
    #[error("invalid key bytes: '{0}'")]
    InvalidKeyBytes(FromUtf8Error),
    #[error("invalid value bytes: '{0}'")]
    InvalidValueBytes(FromUtf8Error),
}

#[cfg(test)]
#[path = "record_test.rs"]
mod record_test;

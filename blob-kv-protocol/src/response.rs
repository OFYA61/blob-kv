use std::string::FromUtf8Error;

use crate::status::{Status, StatusError};

/// Total size of a response header in bytes: version (1 byte), status
/// (1 byte), payload length (4 bytes), and reserved header bytes (10 bytes).
pub const RESPONSE_HEADER_LENGTH: u32 = 16;
/// Number of reserved header bytes in a response. They are encoded as zeroes
/// and ignored when decoding.
pub const RESPONSE_RESERVED_HEADER_LENGTH: u32 = 10;
const RESPONSE_ENCODING_VERSION: u8 = 1;
const RESPONSE_MAX_LENGTH: u32 = u32::MAX;

/// Byte encode format:
/// * format version (1 byte)
/// * status (1 byte)
/// * payload length (4 bytes)
/// * reserved header bytes (10 bytes)
/// * payload bytes (variable)
///
/// The numbers are stored in big-endian format. The header is always 16 bytes,
/// and the payload length covers the bytes that follow the header. The reserved
/// header bytes are encoded as zeroes and ignored when decoding. An absent
/// payload is encoded with a payload length of zero and no payload bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: Status,
    pub payload: Option<String>,
}

impl Response {
    pub fn new(status: Status, payload: Option<&str>) -> Result<Self, ResponseCreateError> {
        tracing::debug!(status=?status, payload=?payload, "Response create initiated");

        let payload = payload
            .filter(|payload| !payload.is_empty())
            .map(str::to_owned);

        let len =
            RESPONSE_HEADER_LENGTH + payload.as_ref().map_or(0, |payload| payload.len() as u32);
        if len == RESPONSE_MAX_LENGTH {
            return Err(ResponseCreateError::SizeLimitExceeded {
                len,
                max_len: RESPONSE_MAX_LENGTH,
            });
        }

        tracing::debug!(status=?status, "Response create finished");
        Ok(Self { status, payload })
    }

    pub fn encode(&self) -> Vec<u8> {
        let payload_bytes = self.payload.as_deref().unwrap_or_default().as_bytes();
        let payload_len = payload_bytes.len() as u32;

        let mut encoding = Vec::with_capacity((RESPONSE_HEADER_LENGTH + payload_len) as usize);

        encoding.push(RESPONSE_ENCODING_VERSION);
        encoding.push(self.status.encode());
        encoding.extend_from_slice(&payload_len.to_be_bytes());
        encoding.extend_from_slice(&[0u8; RESPONSE_RESERVED_HEADER_LENGTH as usize]);
        encoding.extend_from_slice(payload_bytes);

        encoding
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ResponseDecodeError> {
        let response_len = bytes.len() as u32;
        if response_len < RESPONSE_HEADER_LENGTH {
            return Err(ResponseDecodeError::ResponseSizeTooLow(response_len));
        }

        if response_len == RESPONSE_MAX_LENGTH {
            return Err(ResponseDecodeError::ResponseSizeTooHigh(response_len));
        }

        // SAFETY: the minimum response length check above guarantees that every
        // fixed-size header field can be read. The payload is bounds-checked
        // before it is sliced.
        unsafe {
            let mut offset = 0;

            // Read the header
            let version = bytes[offset];
            offset += 1;
            if version != RESPONSE_ENCODING_VERSION {
                return Err(ResponseDecodeError::InvalidVersion(version));
            }

            let status_byte = bytes[offset];
            offset += 1;
            let status = Status::new(status_byte)?;

            let payload_len =
                u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap_unchecked());
            offset += 4;

            // Skip the reserved header bytes
            offset += RESPONSE_RESERVED_HEADER_LENGTH as usize;

            // Read the payload
            let payload_end = offset + payload_len as usize;
            if payload_end > bytes.len() {
                return Err(ResponseDecodeError::UnexpectedEnd {
                    needed: payload_end,
                    available: bytes.len(),
                });
            }

            let payload = if payload_len == 0 {
                None
            } else {
                Some(String::from_utf8(bytes[offset..payload_end].to_vec())?)
            };

            if payload_end != bytes.len() {
                return Err(ResponseDecodeError::TrailingBytes {
                    extra: bytes.len() - payload_end,
                });
            }

            tracing::debug!(status=?status, "Response decode finished");

            Ok(Self { status, payload })
        }
    }
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum ResponseCreateError {
    #[error("size limit exceeded, got '{len:?}' bytes, max allowed bytes '{max_len:?}'")]
    SizeLimitExceeded { len: u32, max_len: u32 },
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum ResponseDecodeError {
    #[error("response size below required minimum of {RESPONSE_HEADER_LENGTH}, got '{0}'")]
    ResponseSizeTooLow(u32),
    #[error("response size above allowed maximum of {RESPONSE_MAX_LENGTH}, got '{0}'")]
    ResponseSizeTooHigh(u32),
    #[error("got invalid version '{0}'")]
    InvalidVersion(u8),
    #[error(transparent)]
    InvalidStatus(#[from] StatusError),
    #[error("unexpected end of response, needed at least '{needed}' bytes, got '{available}'")]
    UnexpectedEnd { needed: usize, available: usize },
    #[error("response has '{extra}' trailing bytes")]
    TrailingBytes { extra: usize },
    #[error("invalid payload bytes: '{0}'")]
    InvalidPayloadBytes(#[from] FromUtf8Error),
}

#[cfg(test)]
#[path = "response_test.rs"]
mod response_test;

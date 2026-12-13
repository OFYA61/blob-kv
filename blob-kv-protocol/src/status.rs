/// Indicates the outcome of a request.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok = 0x00,
    Stored = 0x01,
    Deleted = 0x02,
    KeyNotFound = 0x03,
    InvalidRequest = 0x04,
    UnsupportedOperation = 0x05,
    InternalServerError = 0x06,
    ValueTooLarge = 0x07,
    InvalidProtocolVersion = 0x08,
}

impl Status {
    pub fn new(byte: u8) -> Result<Self, StatusError> {
        match byte {
            0x00 => Ok(Self::Ok),
            0x01 => Ok(Self::Stored),
            0x02 => Ok(Self::Deleted),
            0x03 => Ok(Self::KeyNotFound),
            0x04 => Ok(Self::InvalidRequest),
            0x05 => Ok(Self::UnsupportedOperation),
            0x06 => Ok(Self::InternalServerError),
            0x07 => Ok(Self::ValueTooLarge),
            0x08 => Ok(Self::InvalidProtocolVersion),
            _ => Err(StatusError::InvalidStatus(byte)),
        }
    }

    pub fn encode(&self) -> u8 {
        *self as u8
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StatusError> {
        let byte = match bytes {
            [byte] => *byte,
            _ => return Err(StatusError::InvalidLength(bytes.len())),
        };

        Self::new(byte)
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok | Self::Stored | Self::Deleted)
    }
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum StatusError {
    #[error("got invalid status '{0}'")]
    InvalidStatus(u8),
    #[error("status must be exactly 1 byte, got '{0}' bytes")]
    InvalidLength(usize),
}

#[cfg(test)]
#[path = "status_test.rs"]
mod status_test;

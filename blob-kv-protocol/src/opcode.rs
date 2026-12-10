/// The operation that a request is performing.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpCode {
    Set = 1,
    Get = 2,
    Delete = 3,
}

impl OpCode {
    pub fn new(byte: u8) -> Result<Self, OpCodeError> {
        match byte {
            1 => Ok(Self::Set),
            2 => Ok(Self::Get),
            3 => Ok(Self::Delete),
            _ => Err(OpCodeError::InvalidOpCode(byte)),
        }
    }

    pub fn encode(&self) -> u8 {
        *self as u8
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, OpCodeError> {
        let byte = match bytes {
            [byte] => *byte,
            _ => return Err(OpCodeError::InvalidLength(bytes.len())),
        };

        Self::new(byte)
    }

    pub fn takes_value(&self) -> bool {
        matches!(self, Self::Set)
    }
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum OpCodeError {
    #[error("got invalid opcode '{0}'")]
    InvalidOpCode(u8),
    #[error("opcode must be exactly 1 byte, got '{0}' bytes")]
    InvalidLength(usize),
}

#[cfg(test)]
#[path = "opcode_test.rs"]
mod opcode_test;

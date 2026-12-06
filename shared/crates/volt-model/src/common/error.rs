use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub code: String,
    pub message: String,
}

impl Problem {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Error)]
#[error("{code}: {message}")]
pub struct VoltError {
    pub code: String,
    pub message: String,
}

impl From<Problem> for VoltError {
    fn from(value: Problem) -> Self {
        Self {
            code: value.code,
            message: value.message,
        }
    }
}

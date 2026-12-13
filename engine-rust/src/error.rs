//! Error type shared by every engine module.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// An i128 operation would have overflowed. Never wraps silently.
    Overflow(&'static str),
    DivisionByZero,
    /// Malformed number, date or other scalar text.
    Parse(String),
    /// Malformed JSON, including any non-integer number.
    Json(String),
    /// The execution plan violates a structural rule.
    Plan(String),
    /// Scenario / input data is inconsistent.
    Input(String),
    /// An internal accounting identity failed. Indicates an engine bug.
    Invariant(String),
}

pub type Result<T> = std::result::Result<T, EngineError>;

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Overflow(w) => write!(f, "arithmetic overflow in {w}"),
            EngineError::DivisionByZero => write!(f, "division by zero"),
            EngineError::Parse(m) => write!(f, "parse error: {m}"),
            EngineError::Json(m) => write!(f, "json error: {m}"),
            EngineError::Plan(m) => write!(f, "invalid execution plan: {m}"),
            EngineError::Input(m) => write!(f, "invalid input: {m}"),
            EngineError::Invariant(m) => write!(f, "accounting invariant violated: {m}"),
        }
    }
}

impl std::error::Error for EngineError {}

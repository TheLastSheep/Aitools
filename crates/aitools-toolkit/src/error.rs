//! Error type carrying the user-facing message of the TBox reference (`SPEC-018-R9`).

use std::fmt;

/// Tool failure with the user-facing (Chinese) message of the TBox reference tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolError {
    message: &'static str,
}

impl ToolError {
    pub(crate) const fn new(message: &'static str) -> Self {
        Self { message }
    }

    /// Returns the user-facing message, identical to the TBox TypeScript reference.
    #[must_use]
    pub const fn message(&self) -> &'static str {
        self.message
    }
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for ToolError {}

/// Result alias for toolkit operations.
pub type Result<T> = std::result::Result<T, ToolError>;

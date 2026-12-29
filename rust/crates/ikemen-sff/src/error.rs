use thiserror::Error;

/// Errors raised while reading an SFF file.
///
/// Messages mirror the Go engine's error strings wherever it has one.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SffError {
    #[error("Unrecognized SFF file, invalid header")]
    InvalidHeader,
    #[error("Unrecognized SFF version")]
    UnrecognizedVersion,
    #[error("Invalid PCX color depth: expected 8-bit, got {0}")]
    InvalidPcxDepth(u8),
    #[error("Unknown color depth")]
    UnknownColorDepth,
    #[error("Unknown format")]
    UnknownFormat,
    #[error("unexpected EOF")]
    UnexpectedEof,
    #[error("index out of range")]
    IndexOutOfRange,
    #[error("PNG decode failed: {0}")]
    Png(String),
}

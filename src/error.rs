//! Error types for header parsing, pattern matching, storage, and codecs.

use std::fmt;

/// Errors produced by this crate.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A Structured Field value could not be parsed.
    Parse(ParseError),
    /// `Use-As-Dictionary` is missing a usable `match` member.
    MissingMatch,
    /// `Use-As-Dictionary` contains an empty `match` string.
    EmptyMatch,
    /// The dictionary `type` is not `raw` and must be ignored.
    UnknownDictionaryType(String),
    /// `id` or `Dictionary-ID` exceeds 1024 characters.
    IdTooLong,
    /// `Available-Dictionary` did not decode to a 32-byte SHA-256 hash.
    InvalidDictionaryHash,
    /// The match pattern is not in the supported URLPattern subset.
    InvalidPattern(String),
    /// The match pattern resolves to a different origin than the dictionary.
    CrossOriginPattern,
    /// A dictionary could not be registered.
    InvalidDictionary(String),
    /// Codec framing, hash, or compression failed.
    Codec(CodecError),
}

/// Structured Field parse failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Short description of the failure.
    pub message: String,
}

/// Dictionary codec failure.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CodecError {
    /// Input is shorter than the encoding header.
    TruncatedHeader,
    /// Magic bytes do not match `dcz` or `dcb`.
    InvalidMagic,
    /// SHA-256 of the supplied dictionary does not match the header.
    HashMismatch,
    /// Compression or decompression failed.
    Compression(String),
}

impl Error {
    pub(crate) fn parse(message: impl Into<String>) -> Self {
        Self::Parse(ParseError {
            message: message.into(),
        })
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TruncatedHeader => f.write_str("truncated dictionary encoding header"),
            Self::InvalidMagic => f.write_str("invalid dictionary encoding magic"),
            Self::HashMismatch => f.write_str("dictionary hash mismatch"),
            Self::Compression(msg) => write!(f, "compression error: {msg}"),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(err) => write!(f, "structured field parse error: {err}"),
            Self::MissingMatch => f.write_str("Use-As-Dictionary is missing required match"),
            Self::EmptyMatch => f.write_str("Use-As-Dictionary match must not be empty"),
            Self::UnknownDictionaryType(ty) => {
                write!(
                    f,
                    "unknown dictionary type '{ty}'; dictionary must be ignored"
                )
            }
            Self::IdTooLong => f.write_str("dictionary id exceeds 1024 characters"),
            Self::InvalidDictionaryHash => {
                f.write_str("Available-Dictionary must be a 32-byte SHA-256 hash")
            }
            Self::InvalidPattern(msg) => write!(f, "invalid match pattern: {msg}"),
            Self::CrossOriginPattern => {
                f.write_str("match pattern must be same-origin with the dictionary URL")
            }
            Self::InvalidDictionary(msg) => write!(f, "invalid dictionary: {msg}"),
            Self::Codec(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for ParseError {}
impl std::error::Error for CodecError {}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Parse(err) => Some(err),
            Self::Codec(err) => Some(err),
            _ => None,
        }
    }
}

impl From<ParseError> for Error {
    fn from(value: ParseError) -> Self {
        Self::Parse(value)
    }
}

impl From<CodecError> for Error {
    fn from(value: CodecError) -> Self {
        Self::Codec(value)
    }
}

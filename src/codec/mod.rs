//! Dictionary codecs for RFC 9842 `dcz` and `dcb`.

#[cfg(feature = "dcb")]
pub mod dcb;
#[cfg(feature = "dcz")]
pub mod dcz;

use crate::error::CodecError;
use crate::hash::DictionaryHash;

/// Shared helpers for framed dictionary encodings.
pub(crate) fn split_header<'a>(
    input: &'a [u8],
    magic: &[u8],
) -> Result<(&'a [u8; 32], &'a [u8]), CodecError> {
    let header_len = magic.len() + 32;
    if input.len() < header_len {
        return Err(CodecError::TruncatedHeader);
    }
    if &input[..magic.len()] != magic {
        return Err(CodecError::InvalidMagic);
    }
    let hash = input[magic.len()..header_len]
        .try_into()
        .expect("hash slice is 32 bytes");
    Ok((hash, &input[header_len..]))
}

pub(crate) fn verify_dictionary(hash: &[u8; 32], dictionary: &[u8]) -> Result<(), CodecError> {
    if DictionaryHash::of(dictionary).as_bytes() != hash {
        Err(CodecError::HashMismatch)
    } else {
        Ok(())
    }
}

pub(crate) fn write_header(magic: &[u8], dictionary: &[u8], payload: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(magic.len() + 32 + payload.len());
    out.extend_from_slice(magic);
    out.extend_from_slice(DictionaryHash::of(dictionary).as_bytes());
    out.extend_from_slice(&payload);
    out
}

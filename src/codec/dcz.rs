//! Dictionary-Compressed Zstandard (`dcz`) as specified by RFC 9842 §5.

use super::{split_header, verify_dictionary, write_header};
use crate::error::CodecError;
use std::io::Read;

/// `dcz` magic: skippable zstd frame `0x184D2A5E` with length 32.
pub const MAGIC: [u8; 8] = [0x5e, 0x2a, 0x4d, 0x18, 0x20, 0x00, 0x00, 0x00];

/// Default zstd compression level used by [`encode`].
pub const DEFAULT_LEVEL: i32 = 3;

/// Compress `data` with `dictionary` and wrap it in the `dcz` framing.
///
/// ```
/// # #[cfg(feature = "dcz")]
/// # {
/// use sharedict::codec::dcz;
///
/// let dict = b"function hello(){return 1}";
/// let body = b"function hello(){return 2}";
/// let encoded = dcz::encode(body, dict).unwrap();
/// assert_eq!(&encoded[..8], &dcz::MAGIC);
/// assert_eq!(dcz::decode(&encoded, dict).unwrap(), body);
/// # }
/// ```
pub fn encode(data: &[u8], dictionary: &[u8]) -> Result<Vec<u8>, CodecError> {
    encode_with_level(data, dictionary, DEFAULT_LEVEL)
}

/// Compress with an explicit zstd level.
pub fn encode_with_level(
    data: &[u8],
    dictionary: &[u8],
    level: i32,
) -> Result<Vec<u8>, CodecError> {
    let mut compressor = zstd::bulk::Compressor::with_dictionary(level, dictionary)
        .map_err(|err| CodecError::Compression(err.to_string()))?;
    let payload = compressor
        .compress(data)
        .map_err(|err| CodecError::Compression(err.to_string()))?;
    Ok(write_header(&MAGIC, dictionary, payload))
}

/// Decode a `dcz` stream, verifying magic bytes and the dictionary hash.
pub fn decode(data: &[u8], dictionary: &[u8]) -> Result<Vec<u8>, CodecError> {
    let (hash, payload) = split_header(data, &MAGIC)?;
    verify_dictionary(hash, dictionary)?;
    let mut decoder = zstd::stream::read::Decoder::with_dictionary(payload, dictionary)
        .map_err(|err| CodecError::Compression(err.to_string()))?;
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|err| CodecError::Compression(err.to_string()))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dict = b"export const version = 1;\n".repeat(32);
        let data = b"export const version = 2;\n".repeat(32);
        let encoded = encode(&data, &dict).unwrap();
        assert_eq!(&encoded[..8], &MAGIC);
        assert_eq!(
            &encoded[8..40],
            crate::hash::DictionaryHash::of(&dict).as_bytes()
        );
        assert_eq!(decode(&encoded, &dict).unwrap(), data);
    }

    #[test]
    fn rejects_hash_mismatch_and_bad_magic() {
        let dict = b"dictionary-bytes-aaaa";
        let encoded = encode(b"payload-bytes-bbbb", dict).unwrap();
        assert_eq!(
            decode(&encoded, b"other-dictionary!!").unwrap_err(),
            CodecError::HashMismatch
        );
        let mut bad = encoded.clone();
        bad[0] ^= 0xff;
        assert_eq!(decode(&bad, dict).unwrap_err(), CodecError::InvalidMagic);
        assert_eq!(
            decode(&encoded[..10], dict).unwrap_err(),
            CodecError::TruncatedHeader
        );
    }
}

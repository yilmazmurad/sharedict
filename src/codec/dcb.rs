//! Dictionary-Compressed Brotli (`dcb`) as specified by RFC 9842 §4.

use super::{split_header, verify_dictionary, write_header};
use crate::error::CodecError;
use brotli::enc::{BrotliCompressCustomIoCustomDict, BrotliEncoderParams, StandardAlloc};
use brotli::{Allocator, Decompressor, IoReaderWrapper, IoWriterWrapper, SliceWrapperMut};
use std::io::{Cursor, Read};

/// `dcb` magic: `0xff 'D' 'C' 'B'`.
pub const MAGIC: [u8; 4] = [0xff, 0x44, 0x43, 0x42];

/// Default Brotli quality used by [`encode`].
pub const DEFAULT_QUALITY: i32 = 5;

/// Compress `data` with a raw prefix `dictionary` and wrap it in `dcb` framing.
///
/// The `brotli` crate's custom dictionary encoder was verified against the C
/// `brotli` 1.1 decoder (`-D` / raw LZ77 dictionary), which is the same family
/// of decoder used by browsers.
///
/// ```
/// # #[cfg(feature = "dcb")]
/// # {
/// use sharedict::codec::dcb;
///
/// let dict = b"function hello(){return 1}";
/// let body = b"function hello(){return 2}";
/// let encoded = dcb::encode(body, dict).unwrap();
/// assert_eq!(&encoded[..4], &dcb::MAGIC);
/// assert_eq!(dcb::decode(&encoded, dict).unwrap(), body);
/// # }
/// ```
pub fn encode(data: &[u8], dictionary: &[u8]) -> Result<Vec<u8>, CodecError> {
    encode_with_quality(data, dictionary, DEFAULT_QUALITY)
}

/// Compress with an explicit Brotli quality (`0..=11`).
pub fn encode_with_quality(
    data: &[u8],
    dictionary: &[u8],
    quality: i32,
) -> Result<Vec<u8>, CodecError> {
    let params = BrotliEncoderParams {
        quality,
        lgwin: 22,
        ..BrotliEncoderParams::default()
    };
    let mut input = Cursor::new(data);
    let mut output = Vec::new();
    let mut input_buffer = vec![0u8; 4096];
    let mut output_buffer = vec![0u8; 4096];
    BrotliCompressCustomIoCustomDict(
        &mut IoReaderWrapper(&mut input),
        &mut IoWriterWrapper(&mut output),
        &mut input_buffer,
        &mut output_buffer,
        &params,
        StandardAlloc::default(),
        &mut |_, _, _, _| {},
        dictionary,
        std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "unexpected eof"),
    )
    .map_err(|err| CodecError::Compression(err.to_string()))?;
    Ok(write_header(&MAGIC, dictionary, output))
}

/// Decode a `dcb` stream, verifying magic bytes and the dictionary hash.
pub fn decode(data: &[u8], dictionary: &[u8]) -> Result<Vec<u8>, CodecError> {
    let (hash, payload) = split_header(data, &MAGIC)?;
    verify_dictionary(hash, dictionary)?;

    let mut alloc = StandardAlloc::default();
    let mut dict_mem = <StandardAlloc as Allocator<u8>>::alloc_cell(&mut alloc, dictionary.len());
    dict_mem.slice_mut().clone_from_slice(dictionary);

    let mut input = Cursor::new(payload);
    let mut decoder = Decompressor::new(&mut input, 4096);
    if !decoder.attach_dictionary(dict_mem) {
        return Err(CodecError::Compression(
            "failed to attach brotli dictionary".into(),
        ));
    }
    let mut output = Vec::new();
    decoder
        .read_to_end(&mut output)
        .map_err(|err| CodecError::Compression(err.to_string()))?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dict = b"export const version = 1;\n".repeat(32);
        let data = b"export const version = 2;\n".repeat(32);
        let encoded = encode(&data, &dict).unwrap();
        assert_eq!(&encoded[..4], &MAGIC);
        assert_eq!(
            &encoded[4..36],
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
    }
}

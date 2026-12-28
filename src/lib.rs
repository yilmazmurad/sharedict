//! RFC 9842 Compression Dictionary Transport for Rust.
//!
//! This crate implements the server-side pieces of
//! [RFC 9842](https://www.rfc-editor.org/rfc/rfc9842.html):
//!
//! - `Use-As-Dictionary`, `Available-Dictionary`, and `Dictionary-ID` headers
//! - a documented URLPattern subset for dictionary matching
//! - a thread-safe [`DictionaryStore`]
//! - `dcz` and optional `dcb` codecs
//! - a Tower layer for Axum and other HTTP services
//!
//! ```
//! use sharedict::{Dictionary, DictionaryStore};
//!
//! let store = DictionaryStore::new();
//! store.insert(
//!     Dictionary::new(b"bundle-v1".as_slice(), "/static/app-*.js")
//!         .unwrap()
//!         .with_id("app-v1")
//!         .unwrap()
//!         .with_url("/static/app-v1.js")
//!         .unwrap(),
//! );
//! assert_eq!(store.len(), 1);
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "tower")]
mod accept;
mod error;
mod hash;
mod headers;
mod pattern;
mod sfv;
mod store;

#[cfg(any(feature = "dcz", feature = "dcb"))]
pub mod codec;

#[cfg(feature = "tower")]
mod layer;

pub use error::{CodecError, Error, ParseError};
pub use hash::DictionaryHash;
pub use headers::{
    AVAILABLE_DICTIONARY, AvailableDictionary, DICTIONARY_ID, DictionaryId, DictionaryType,
    MAX_DICTIONARY_ID_CHARS, USE_AS_DICTIONARY, UseAsDictionary,
};
pub use pattern::MatchPattern;
pub use store::{Dictionary, DictionaryStore};

#[cfg(feature = "tower")]
pub use layer::{
    BoxError, DEFAULT_MAX_BODY_SIZE, SharedDictionary, SharedDictionaryBody,
    SharedDictionaryFuture, SharedDictionaryLayer,
};

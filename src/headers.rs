//! RFC 9842 HTTP headers: `Use-As-Dictionary`, `Available-Dictionary`, `Dictionary-ID`.

use crate::error::Error;
use crate::hash::DictionaryHash;
use crate::sfv::{
    SfvValue, parse_byte_sequence_item, parse_dictionary, parse_string_item, serialize_bytes,
    serialize_string, serialize_string_list, serialize_token,
};
use http::HeaderValue;
use http::header::{HeaderName, InvalidHeaderValue};

/// `Use-As-Dictionary` header name.
pub const USE_AS_DICTIONARY: HeaderName = HeaderName::from_static("use-as-dictionary");
/// `Available-Dictionary` header name.
pub const AVAILABLE_DICTIONARY: HeaderName = HeaderName::from_static("available-dictionary");
/// `Dictionary-ID` header name.
pub const DICTIONARY_ID: HeaderName = HeaderName::from_static("dictionary-id");

/// Maximum length of a dictionary `id` / `Dictionary-ID` after decoding.
pub const MAX_DICTIONARY_ID_CHARS: usize = 1024;

/// Dictionary format advertised by `Use-As-Dictionary`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictionaryType {
    /// Unformatted bytes usable by any compression scheme (`raw`).
    Raw,
}

/// Parsed `Use-As-Dictionary` response header (RFC 9842 §2.1).
///
/// ```
/// use sharedict::UseAsDictionary;
///
/// let header = UseAsDictionary::parse(r#"match="/app/*/main.js", match-dest=("script"), id="v1""#).unwrap();
/// assert_eq!(header.match_pattern, "/app/*/main.js");
/// assert_eq!(header.id.as_deref(), Some("v1"));
/// assert_eq!(header.to_header_value(), r#"match="/app/*/main.js", match-dest=("script"), id="v1", type=raw"#);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseAsDictionary {
    /// URLPattern used to match future requests. Required and non-empty.
    pub match_pattern: String,
    /// Fetch destinations that may use this dictionary. Empty means all.
    pub match_dest: Vec<String>,
    /// Optional server identifier echoed as `Dictionary-ID`.
    pub id: Option<String>,
    /// Dictionary format. Only [`DictionaryType::Raw`] is supported.
    pub type_: DictionaryType,
}

impl UseAsDictionary {
    /// Create a `raw` dictionary advertisement for `match_pattern`.
    pub fn new(match_pattern: impl Into<String>) -> Result<Self, Error> {
        let match_pattern = match_pattern.into();
        if match_pattern.is_empty() {
            return Err(Error::EmptyMatch);
        }
        Ok(Self {
            match_pattern,
            match_dest: Vec::new(),
            id: None,
            type_: DictionaryType::Raw,
        })
    }

    /// Parse a `Use-As-Dictionary` field value.
    ///
    /// Missing or empty `match` is rejected. An unknown `type` yields
    /// [`Error::UnknownDictionaryType`] so the dictionary can be ignored.
    pub fn parse(input: &str) -> Result<Self, Error> {
        let members = parse_dictionary(input)?;
        let mut match_pattern = None;
        let mut match_dest = Vec::new();
        let mut id = None;
        let mut type_token: Option<String> = None;

        for (key, member) in members {
            match key.as_str() {
                "match" => match member.value {
                    SfvValue::String(value) => match_pattern = Some(value),
                    _ => return Err(Error::parse("match must be a String")),
                },
                "match-dest" => match member.value {
                    SfvValue::InnerList(items) => {
                        let mut dests = Vec::with_capacity(items.len());
                        for item in items {
                            match item {
                                SfvValue::String(value) => dests.push(value),
                                _ => {
                                    return Err(Error::parse(
                                        "match-dest must be an Inner List of Strings",
                                    ));
                                }
                            }
                        }
                        match_dest = dests;
                    }
                    _ => {
                        return Err(Error::parse("match-dest must be an Inner List of Strings"));
                    }
                },
                "id" => match member.value {
                    SfvValue::String(value) => {
                        if value.chars().count() > MAX_DICTIONARY_ID_CHARS {
                            return Err(Error::IdTooLong);
                        }
                        if !value.is_empty() {
                            id = Some(value);
                        }
                    }
                    _ => return Err(Error::parse("id must be a String")),
                },
                "type" => match member.value {
                    SfvValue::Token(value) => type_token = Some(value),
                    _ => return Err(Error::parse("type must be a Token")),
                },
                _ => {}
            }
        }

        let match_pattern = match_pattern.ok_or(Error::MissingMatch)?;
        if match_pattern.is_empty() {
            return Err(Error::EmptyMatch);
        }

        match type_token.as_deref() {
            None | Some("raw") => {}
            Some(other) => return Err(Error::UnknownDictionaryType(other.to_string())),
        }

        Ok(Self {
            match_pattern,
            match_dest,
            id,
            type_: DictionaryType::Raw,
        })
    }

    /// Serialize to an RFC 9651 Dictionary field value.
    #[must_use]
    pub fn to_header_value(&self) -> String {
        let mut parts = Vec::new();
        let match_value =
            serialize_string(&self.match_pattern).unwrap_or_else(|_| "\"\"".to_string());
        parts.push(format!("match={match_value}"));
        if !self.match_dest.is_empty() {
            if let Ok(list) = serialize_string_list(&self.match_dest) {
                parts.push(format!("match-dest={list}"));
            }
        }
        if let Some(id) = &self.id {
            if let Ok(value) = serialize_string(id) {
                parts.push(format!("id={value}"));
            }
        }
        let type_token = match self.type_ {
            DictionaryType::Raw => "raw",
        };
        if let Ok(token) = serialize_token(type_token) {
            parts.push(format!("type={token}"));
        }
        parts.join(", ")
    }

    /// Convert to an [`http::HeaderValue`].
    pub fn to_http_header_value(&self) -> Result<HeaderValue, InvalidHeaderValue> {
        HeaderValue::from_str(&self.to_header_value())
    }
}

/// Parsed `Available-Dictionary` request header (RFC 9842 §2.2).
///
/// ```
/// use sharedict::AvailableDictionary;
///
/// let hash = [0x11u8; 32];
/// let header = AvailableDictionary::from_hash(hash);
/// let parsed = AvailableDictionary::parse(&header.to_header_value()).unwrap();
/// assert_eq!(parsed.hash.as_bytes(), &hash);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AvailableDictionary {
    /// SHA-256 of the dictionary bytes.
    pub hash: DictionaryHash,
}

impl AvailableDictionary {
    /// Build from a 32-byte hash.
    #[must_use]
    pub fn from_hash(hash: impl Into<DictionaryHash>) -> Self {
        Self { hash: hash.into() }
    }

    /// Parse an `Available-Dictionary` field value.
    pub fn parse(input: &str) -> Result<Self, Error> {
        let bytes = parse_byte_sequence_item(input)?;
        let hash: [u8; 32] = bytes.try_into().map_err(|_| Error::InvalidDictionaryHash)?;
        Ok(Self {
            hash: DictionaryHash::from_bytes(hash),
        })
    }

    /// Serialize as an RFC 9651 Byte Sequence.
    #[must_use]
    pub fn to_header_value(&self) -> String {
        serialize_bytes(self.hash.as_bytes())
    }

    /// Convert to an [`http::HeaderValue`].
    pub fn to_http_header_value(&self) -> Result<HeaderValue, InvalidHeaderValue> {
        HeaderValue::from_str(&self.to_header_value())
    }
}

/// Parsed `Dictionary-ID` request header (RFC 9842 §2.3).
///
/// ```
/// use sharedict::DictionaryId;
///
/// let id = DictionaryId::parse("\"dictionary-12345\"").unwrap();
/// assert_eq!(id.as_str(), "dictionary-12345");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryId {
    value: String,
}

impl DictionaryId {
    /// Create an id, rejecting values longer than 1024 characters.
    pub fn new(value: impl Into<String>) -> Result<Self, Error> {
        let value = value.into();
        if value.chars().count() > MAX_DICTIONARY_ID_CHARS {
            return Err(Error::IdTooLong);
        }
        // Validate that the value can be serialized as an sf-string.
        serialize_string(&value).map_err(Error::from)?;
        Ok(Self { value })
    }

    /// Parse a `Dictionary-ID` field value.
    pub fn parse(input: &str) -> Result<Self, Error> {
        let value = parse_string_item(input)?;
        Self::new(value)
    }

    /// Borrow the decoded identifier.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.value
    }

    /// Serialize as an RFC 9651 String.
    #[must_use]
    pub fn to_header_value(&self) -> String {
        serialize_string(&self.value).unwrap_or_else(|_| "\"\"".to_string())
    }

    /// Convert to an [`http::HeaderValue`].
    pub fn to_http_header_value(&self) -> Result<HeaderValue, InvalidHeaderValue> {
        HeaderValue::from_str(&self.to_header_value())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rfc_examples() {
        let header =
            UseAsDictionary::parse(r#"match="/product/*", match-dest=("document")"#).unwrap();
        assert_eq!(header.match_pattern, "/product/*");
        assert_eq!(header.match_dest, vec!["document"]);
        assert_eq!(header.type_, DictionaryType::Raw);

        let header = UseAsDictionary::parse(r#"match="/app/*/main.js""#).unwrap();
        assert_eq!(header.match_pattern, "/app/*/main.js");
        assert!(header.match_dest.is_empty());
    }

    #[test]
    fn reject_missing_and_empty_match() {
        assert_eq!(
            UseAsDictionary::parse(r#"id="x""#).unwrap_err(),
            Error::MissingMatch
        );
        assert_eq!(
            UseAsDictionary::parse(r#"match="""#).unwrap_err(),
            Error::EmptyMatch
        );
    }

    #[test]
    fn unknown_type_is_ignored() {
        let err = UseAsDictionary::parse(r#"match="/a", type=custom"#).unwrap_err();
        assert_eq!(err, Error::UnknownDictionaryType("custom".into()));
    }

    #[test]
    fn available_dictionary_round_trip_and_length() {
        let encoded = AvailableDictionary::from_hash([0xABu8; 32]).to_header_value();
        assert!(encoded.starts_with(':') && encoded.ends_with(':'));
        let parsed = AvailableDictionary::parse(&encoded).unwrap();
        assert_eq!(parsed.hash.as_bytes(), &[0xABu8; 32]);

        let short = serialize_bytes(&[1, 2, 3]);
        assert_eq!(
            AvailableDictionary::parse(&short).unwrap_err(),
            Error::InvalidDictionaryHash
        );
        assert!(AvailableDictionary::parse(":@@@:").is_err());
    }

    #[test]
    fn dictionary_id_limit() {
        let too_long = "a".repeat(1025);
        assert_eq!(DictionaryId::new(too_long).unwrap_err(), Error::IdTooLong);
        let ok = "a".repeat(1024);
        assert!(DictionaryId::new(ok).is_ok());
    }
}

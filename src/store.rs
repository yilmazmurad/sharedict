//! Thread-safe dictionary store and RFC 9842 selection rules.

use crate::error::Error;
use crate::hash::DictionaryHash;
use crate::headers::{DictionaryType, UseAsDictionary};
use crate::pattern::{MatchPattern, dest_matches};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// A registered compression dictionary.
#[derive(Debug, Clone)]
pub struct Dictionary {
    bytes: Vec<u8>,
    hash: DictionaryHash,
    match_pattern: String,
    match_dest: Vec<String>,
    id: Option<String>,
    url: String,
    max_age: Option<Duration>,
}

impl Dictionary {
    /// Create a dictionary from raw bytes and a `match` pattern.
    ///
    /// The dictionary URL defaults to `/` until [`Dictionary::with_url`] is
    /// called. Absolute-path patterns such as `/static/app-*.js` do not need a
    /// URL; relative patterns do.
    ///
    /// ```
    /// use sharedict::Dictionary;
    ///
    /// let dict = Dictionary::new(b"console.log('v1')".as_slice(), "/static/app-*.js")
    ///     .unwrap()
    ///     .with_id("app-v1")
    ///     .unwrap();
    /// assert_eq!(dict.id(), Some("app-v1"));
    /// ```
    pub fn new(bytes: impl Into<Vec<u8>>, match_pattern: impl Into<String>) -> Result<Self, Error> {
        let bytes = bytes.into();
        let match_pattern = match_pattern.into();
        if match_pattern.is_empty() {
            return Err(Error::EmptyMatch);
        }
        if bytes.is_empty() {
            return Err(Error::InvalidDictionary(
                "dictionary bytes must not be empty".into(),
            ));
        }
        // Validate the pattern against a path-only base; with_url revalidates.
        MatchPattern::parse(&match_pattern, "/")?;
        Ok(Self {
            hash: DictionaryHash::of(&bytes),
            bytes,
            match_pattern,
            match_dest: Vec::new(),
            id: None,
            url: "/".to_string(),
            max_age: None,
        })
    }

    /// Set the dictionary resource URL or path used for `Use-As-Dictionary`.
    pub fn with_url(mut self, url: impl Into<String>) -> Result<Self, Error> {
        let url = url.into();
        MatchPattern::parse(&self.match_pattern, &url)?;
        self.url = url;
        Ok(self)
    }

    /// Set the optional server identifier.
    pub fn with_id(mut self, id: impl Into<String>) -> Result<Self, Error> {
        let id = id.into();
        if id.chars().count() > crate::headers::MAX_DICTIONARY_ID_CHARS {
            return Err(Error::IdTooLong);
        }
        self.id = if id.is_empty() { None } else { Some(id) };
        Ok(self)
    }

    /// Restrict the dictionary to the given Fetch destinations.
    #[must_use]
    pub fn with_match_dest<I, S>(mut self, dests: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.match_dest = dests.into_iter().map(Into::into).collect();
        self
    }

    /// Set a freshness lifetime advertised as `Cache-Control: max-age`.
    #[must_use]
    pub fn with_max_age(mut self, max_age: Duration) -> Self {
        self.max_age = Some(max_age);
        self
    }

    /// Dictionary payload.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// SHA-256 of [`Self::bytes`].
    #[must_use]
    pub fn hash(&self) -> DictionaryHash {
        self.hash
    }

    /// `match` pattern.
    #[must_use]
    pub fn match_pattern(&self) -> &str {
        &self.match_pattern
    }

    /// Destination filter. Empty means all destinations.
    #[must_use]
    pub fn match_dest(&self) -> &[String] {
        &self.match_dest
    }

    /// Optional dictionary id.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Dictionary resource URL or path.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Optional max-age.
    #[must_use]
    pub fn max_age(&self) -> Option<Duration> {
        self.max_age
    }

    /// Build the `Use-As-Dictionary` header for this dictionary.
    pub fn use_as_dictionary(&self) -> Result<UseAsDictionary, Error> {
        let mut header = UseAsDictionary::new(self.match_pattern.clone())?;
        header.match_dest = self.match_dest.clone();
        header.id = self.id.clone();
        header.type_ = DictionaryType::Raw;
        Ok(header)
    }

    pub(crate) fn compiled_pattern(&self) -> Result<MatchPattern, Error> {
        MatchPattern::parse(&self.match_pattern, &self.url)
    }
}

#[derive(Debug, Clone)]
struct Stored {
    seq: u64,
    dictionary: Dictionary,
    pattern: MatchPattern,
}

#[derive(Debug, Default)]
struct Inner {
    next_seq: u64,
    entries: Vec<Stored>,
}

/// Cheap-to-clone, thread-safe dictionary registry.
///
/// ```
/// use sharedict::{Dictionary, DictionaryStore};
///
/// let store = DictionaryStore::new();
/// store.insert(Dictionary::new(b"v1-bytes".as_slice(), "/static/app-*.js").unwrap());
/// assert_eq!(store.len(), 1);
/// ```
#[derive(Debug, Clone, Default)]
pub struct DictionaryStore {
    inner: Arc<RwLock<Inner>>,
}

impl DictionaryStore {
    /// Create an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a dictionary. Replaces any existing entry with the same hash.
    pub fn insert(&self, dictionary: Dictionary) {
        let pattern = dictionary
            .compiled_pattern()
            .expect("dictionary pattern was validated at construction");
        let mut inner = self.inner.write().expect("dictionary store lock");
        inner
            .entries
            .retain(|entry| entry.dictionary.hash != dictionary.hash);
        inner.next_seq += 1;
        let seq = inner.next_seq;
        inner.entries.push(Stored {
            seq,
            dictionary,
            pattern,
        });
    }

    /// Number of registered dictionaries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner
            .read()
            .expect("dictionary store lock")
            .entries
            .len()
    }

    /// Return whether the store is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Look up a dictionary by `Available-Dictionary` hash.
    #[must_use]
    pub fn get_by_hash(&self, hash: DictionaryHash) -> Option<Dictionary> {
        self.inner
            .read()
            .expect("dictionary store lock")
            .entries
            .iter()
            .find(|entry| entry.dictionary.hash == hash)
            .map(|entry| entry.dictionary.clone())
    }

    /// Find the dictionary whose resource URL matches `request_url`.
    #[must_use]
    pub fn dictionary_for_url(&self, request_url: &str) -> Option<Dictionary> {
        let request_path = path_of(request_url);
        self.inner
            .read()
            .expect("dictionary store lock")
            .entries
            .iter()
            .find(|entry| path_of(entry.dictionary.url()) == request_path)
            .map(|entry| entry.dictionary.clone())
    }

    /// Select the best dictionary for a request using RFC 9842 §2.2.3.
    ///
    /// Order: matching `match-dest` beats no destination, then longest `match`
    /// string, then most recently inserted.
    #[must_use]
    pub fn select(&self, request_url: &str, request_dest: Option<&str>) -> Option<Dictionary> {
        let inner = self.inner.read().expect("dictionary store lock");
        let mut best: Option<&Stored> = None;
        for entry in &inner.entries {
            if !dest_matches(entry.dictionary.match_dest(), request_dest) {
                continue;
            }
            if !entry.pattern.matches(request_url) {
                continue;
            }
            best = Some(match best {
                None => entry,
                Some(current) => better_match(current, entry),
            });
        }
        best.map(|entry| entry.dictionary.clone())
    }

    /// Return whether any stored dictionary could compress `request_url`.
    #[must_use]
    pub fn could_compress(&self, request_url: &str, request_dest: Option<&str>) -> bool {
        self.select(request_url, request_dest).is_some()
    }
}

fn better_match<'a>(current: &'a Stored, candidate: &'a Stored) -> &'a Stored {
    let current_dest = !current.dictionary.match_dest().is_empty();
    let candidate_dest = !candidate.dictionary.match_dest().is_empty();
    if candidate_dest != current_dest {
        return if candidate_dest { candidate } else { current };
    }
    let current_len = current.pattern.raw_len();
    let candidate_len = candidate.pattern.raw_len();
    if candidate_len != current_len {
        return if candidate_len > current_len {
            candidate
        } else {
            current
        };
    }
    if candidate.seq > current.seq {
        candidate
    } else {
        current
    }
}

fn path_of(url: &str) -> &str {
    let without_query = url.split_once('?').map(|(p, _)| p).unwrap_or(url);
    if let Some((_, rest)) = without_query.split_once("://") {
        rest.find('/').map(|idx| &rest[idx..]).unwrap_or("/")
    } else {
        without_query
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_by_hash() {
        let store = DictionaryStore::new();
        let dict = Dictionary::new(b"hello-dict".as_slice(), "/app/*")
            .unwrap()
            .with_url("/app/dict.js")
            .unwrap();
        let hash = dict.hash();
        store.insert(dict);
        assert!(store.get_by_hash(hash).is_some());
        assert!(store.get_by_hash(DictionaryHash::of(b"other")).is_none());
    }

    #[test]
    fn selection_prefers_dest_then_longest_then_recent() {
        let store = DictionaryStore::new();
        store.insert(
            Dictionary::new(b"short".as_slice(), "/fetch/*")
                .unwrap()
                .with_match_dest(["document"]),
        );
        store.insert(
            Dictionary::new(b"longer-no-dest".as_slice(), "/fetch/echo-headers*.py").unwrap(),
        );
        store.insert(
            Dictionary::new(b"medium-dest".as_slice(), "/fetch/*/echo-headers2.py")
                .unwrap()
                .with_match_dest(["document"]),
        );

        let selected = store
            .select("/fetch/echo-headers.py", Some("document"))
            .unwrap();
        assert_eq!(selected.bytes(), b"short");

        let selected = store
            .select("/fetch/compression/echo-headers2.py", Some("document"))
            .unwrap();
        // `/fetch/*/echo-headers2.py` is longer than `/fetch/*` and has dest.
        assert_eq!(selected.bytes(), b"medium-dest");
    }

    #[test]
    fn most_recent_wins_ties() {
        let store = DictionaryStore::new();
        store.insert(Dictionary::new(b"old".as_slice(), "/app/*").unwrap());
        store.insert(Dictionary::new(b"new".as_slice(), "/app/*").unwrap());
        let selected = store.select("/app/main.js", None).unwrap();
        assert_eq!(selected.bytes(), b"new");
    }
}

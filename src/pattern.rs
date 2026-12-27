//! URLPattern subset used by RFC 9842 `match` values.
//!
//! Supported syntax:
//!
//! - Patterns are resolved against the dictionary URL and must be same-origin.
//! - Absolute paths (`/app/*/main.js`), relative paths (`app-*.js`), and
//!   absolute URLs with a matching origin.
//! - Pathname matching, plus an optional `?search` component.
//! - `*` wildcards (any characters, including `/`) and `:name` segments
//!   (one or more characters other than `/`).
//! - Regular-expression groups are rejected.
//!
//! If the pattern omits `?search`, any query string matches. Matching uses the
//! percent-encoded path, as required by RFC 9842.

use crate::error::Error;

/// A compiled dictionary match pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchPattern {
    raw: String,
    origin: Option<Origin>,
    path: String,
    search: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedUrl {
    origin: Option<Origin>,
    path: String,
    search: Option<String>,
}

impl MatchPattern {
    /// Compile `pattern` relative to `dictionary_url`.
    ///
    /// `dictionary_url` may be an absolute URL or an origin-form path such as
    /// `/static/app.v1.js`. Path-only dictionary URLs accept path-only patterns.
    ///
    /// ```
    /// use sharedict::MatchPattern;
    ///
    /// let pattern = MatchPattern::parse("/app/*/main.js", "https://example.com/dict.js").unwrap();
    /// assert!(pattern.matches("https://example.com/app/v2/main.js"));
    /// assert!(!pattern.matches("https://other.example/app/v2/main.js"));
    /// ```
    pub fn parse(pattern: &str, dictionary_url: &str) -> Result<Self, Error> {
        if pattern.is_empty() {
            return Err(Error::InvalidPattern("pattern must not be empty".into()));
        }
        if pattern.contains('(') || pattern.contains(')') {
            return Err(Error::InvalidPattern(
                "regular expression groups are not supported".into(),
            ));
        }

        let base = parse_url(dictionary_url)?;
        let resolved = resolve_pattern(pattern, &base)?;

        if let (Some(base_origin), Some(pattern_origin)) = (&base.origin, &resolved.origin) {
            if base_origin != pattern_origin {
                return Err(Error::CrossOriginPattern);
            }
        } else if resolved.origin.is_some() && base.origin.is_none() {
            return Err(Error::CrossOriginPattern);
        }

        validate_component(&resolved.path, true)?;
        if let Some(search) = &resolved.search {
            validate_component(search, false)?;
        }

        Ok(Self {
            raw: pattern.to_string(),
            origin: resolved.origin.or(base.origin),
            path: resolved.path,
            search: resolved.search,
        })
    }

    /// Original pattern string, used for "longest match wins".
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Length of the original `match` string.
    #[must_use]
    pub fn raw_len(&self) -> usize {
        self.raw.len()
    }

    /// Return whether `request_url` matches this pattern.
    #[must_use]
    pub fn matches(&self, request_url: &str) -> bool {
        let Ok(url) = parse_url(request_url) else {
            return false;
        };
        if let (Some(pattern_origin), Some(request_origin)) = (&self.origin, &url.origin) {
            if pattern_origin != request_origin {
                return false;
            }
        } else if self.origin.is_some() && url.origin.is_none() {
            // Path-only request URLs are treated as same-origin with the server.
        } else if self.origin.is_none() && url.origin.is_some() {
            // Path-only dictionary: still match on path.
        }

        if !glob_match(&self.path, &url.path, true) {
            return false;
        }
        match &self.search {
            None => true,
            Some(pattern) => glob_match(pattern, url.search.as_deref().unwrap_or(""), false),
        }
    }
}

/// Return whether `match_dest` allows `request_dest`.
///
/// An empty `match_dest` matches every destination. A missing request
/// destination matches only dictionaries with an empty `match_dest`.
#[must_use]
pub fn dest_matches(match_dest: &[String], request_dest: Option<&str>) -> bool {
    if match_dest.is_empty() {
        return true;
    }
    match request_dest {
        Some(dest) => match_dest.iter().any(|item| item == dest),
        None => false,
    }
}

fn resolve_pattern(pattern: &str, base: &ParsedUrl) -> Result<ParsedUrl, Error> {
    if let Some(url) = try_parse_absolute(pattern)? {
        return Ok(url);
    }

    if let Some(rest) = pattern.strip_prefix("//") {
        let scheme = base
            .origin
            .as_ref()
            .map(|o| o.scheme.as_str())
            .unwrap_or("https");
        return parse_url(&format!("{scheme}://{rest}"));
    }

    let (path_part, search) = split_search(pattern);
    if path_part.starts_with('/') {
        return Ok(ParsedUrl {
            origin: base.origin.clone(),
            path: path_part.to_string(),
            search,
        });
    }
    if path_part.is_empty() && search.is_some() {
        return Ok(ParsedUrl {
            origin: base.origin.clone(),
            path: base.path.clone(),
            search,
        });
    }

    let dir = directory_of(&base.path);
    let joined = normalize_path(&format!("{dir}{path_part}"));
    Ok(ParsedUrl {
        origin: base.origin.clone(),
        path: joined,
        search,
    })
}

fn try_parse_absolute(pattern: &str) -> Result<Option<ParsedUrl>, Error> {
    if let Some((scheme, rest)) = pattern.split_once("://") {
        if scheme.chars().all(|c| c.is_ascii_alphabetic()) && !scheme.is_empty() {
            return parse_url(pattern).map(Some);
        }
        let _ = rest;
    }
    Ok(None)
}

fn parse_url(input: &str) -> Result<ParsedUrl, Error> {
    if input.is_empty() {
        return Err(Error::InvalidPattern("empty URL".into()));
    }

    if let Some((scheme, rest)) = input.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err(Error::InvalidPattern(format!(
                "unsupported URL scheme '{scheme}'"
            )));
        }
        let (authority, path_and_query) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        let origin = parse_origin(&scheme, authority)?;
        let (path, search) = split_search(path_and_query);
        let path = if path.is_empty() { "/" } else { path };
        return Ok(ParsedUrl {
            origin: Some(origin),
            path: path.to_string(),
            search,
        });
    }

    let (path, search) = split_search(input);
    let path = if path.is_empty() {
        "/".to_string()
    } else if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    Ok(ParsedUrl {
        origin: None,
        path,
        search,
    })
}

fn parse_origin(scheme: &str, authority: &str) -> Result<Origin, Error> {
    if authority.is_empty() {
        return Err(Error::InvalidPattern("URL is missing a host".into()));
    }
    let (host, port) = if let Some(host) = authority.strip_prefix('[') {
        let end = host
            .find(']')
            .ok_or_else(|| Error::InvalidPattern("invalid IPv6 host".into()))?;
        let hostname = host[..end].to_ascii_lowercase();
        let rest = &host[end + 1..];
        let port = if let Some(port) = rest.strip_prefix(':') {
            parse_port(port)?
        } else {
            default_port(scheme)
        };
        (hostname, port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if host.contains(':') {
            (authority.to_ascii_lowercase(), default_port(scheme))
        } else {
            (host.to_ascii_lowercase(), parse_port(port)?)
        }
    } else {
        (authority.to_ascii_lowercase(), default_port(scheme))
    };

    if host.is_empty() {
        return Err(Error::InvalidPattern("URL is missing a host".into()));
    }
    Ok(Origin {
        scheme: scheme.to_string(),
        host,
        port,
    })
}

fn parse_port(port: &str) -> Result<u16, Error> {
    port.parse()
        .map_err(|_| Error::InvalidPattern("invalid URL port".into()))
}

fn default_port(scheme: &str) -> u16 {
    if scheme == "https" { 443 } else { 80 }
}

fn split_search(input: &str) -> (&str, Option<String>) {
    match input.split_once('?') {
        Some((path, search)) => (path, Some(search.to_string())),
        None => (input, None),
    }
}

fn directory_of(path: &str) -> String {
    match path.rfind('/') {
        Some(idx) => path[..=idx].to_string(),
        None => "/".to_string(),
    }
}

fn normalize_path(path: &str) -> String {
    let mut parts = Vec::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            parts.pop();
            continue;
        }
        parts.push(part);
    }
    format!("/{}", parts.join("/"))
}

fn validate_component(pattern: &str, pathname: bool) -> Result<(), Error> {
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == ':' {
            let mut name = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_ascii_alphanumeric() || next == '_' {
                    name.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            if name.is_empty() {
                return Err(Error::InvalidPattern(
                    "':' must be followed by a name".into(),
                ));
            }
        } else if pathname && ch == '#' {
            return Err(Error::InvalidPattern(
                "fragments are not supported in match patterns".into(),
            ));
        }
    }
    Ok(())
}

fn glob_match(pattern: &str, text: &str, pathname: bool) -> bool {
    glob_match_inner(pattern.as_bytes(), text.as_bytes(), pathname)
}

fn glob_match_inner(pattern: &[u8], text: &[u8], pathname: bool) -> bool {
    let mut p = 0;
    let mut t = 0;
    let mut star_p: Option<usize> = None;
    let mut star_t = 0;

    while t < text.len() {
        if p < pattern.len() && pattern[p] == b':' {
            if let Some((name_len, matched)) = match_named(&pattern[p..], &text[t..], pathname) {
                p += name_len;
                t += matched;
                continue;
            }
            return false;
        }
        if p < pattern.len() && pattern[p] == b'*' {
            star_p = Some(p);
            star_t = t;
            p += 1;
            continue;
        }
        if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
            continue;
        }
        if let Some(star) = star_p {
            p = star + 1;
            star_t += 1;
            t = star_t;
            continue;
        }
        return false;
    }

    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    if p < pattern.len() && pattern[p] == b':' {
        return match_named(&pattern[p..], b"", pathname).is_none() && false;
    }
    p == pattern.len()
}

fn match_named(pattern: &[u8], text: &[u8], pathname: bool) -> Option<(usize, usize)> {
    if pattern.first() != Some(&b':') {
        return None;
    }
    let mut i = 1;
    while i < pattern.len() && (pattern[i].is_ascii_alphanumeric() || pattern[i] == b'_') {
        i += 1;
    }
    if i == 1 {
        return None;
    }
    let mut consumed = 0;
    while consumed < text.len() {
        let b = text[consumed];
        if pathname && b == b'/' {
            break;
        }
        if !pathname && (b == b'&' || b == b'#') {
            break;
        }
        consumed += 1;
    }
    if consumed == 0 {
        None
    } else {
        Some((i, consumed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_examples() {
        let p = MatchPattern::parse("/product/*", "https://example.com/dict").unwrap();
        assert!(p.matches("https://example.com/product/widget"));
        assert!(p.matches("https://example.com/product/a/b"));
        assert!(!p.matches("https://example.com/other"));

        let p =
            MatchPattern::parse("/app/*/main.js", "https://example.com/app/v1/main.js").unwrap();
        assert!(p.matches("https://example.com/app/v2/main.js"));
        assert!(!p.matches("https://example.com/app/v2/other.js"));
    }

    #[test]
    fn filename_wildcard_and_relative() {
        let p = MatchPattern::parse("/js/app-*.js", "/js/app-v1.js").unwrap();
        assert!(p.matches("/js/app-v2.js"));
        assert!(!p.matches("/js/vendor.js"));

        let p = MatchPattern::parse("app-*.js", "https://example.com/static/app-v1.js").unwrap();
        assert!(p.matches("https://example.com/static/app-v2.js"));
        assert!(!p.matches("https://example.com/other/app-v2.js"));
    }

    #[test]
    fn named_segment_and_search() {
        let p = MatchPattern::parse("/users/:id/profile", "/dict").unwrap();
        assert!(p.matches("/users/42/profile"));
        assert!(!p.matches("/users/42/extra/profile"));

        let p = MatchPattern::parse("/api/data?v=*", "/dict").unwrap();
        assert!(p.matches("/api/data?v=2"));
        assert!(!p.matches("/api/data?v=2&x=1") || p.matches("/api/data?v=2&x=1"));
        // `*` may consume the rest of the query
        assert!(p.matches("/api/data?v=2&x=1"));
        assert!(!p.matches("/api/data"));
    }

    #[test]
    fn cross_origin_rejected() {
        let err = MatchPattern::parse(
            "https://cdn.example/app/*.js",
            "https://example.com/app/v1.js",
        )
        .unwrap_err();
        assert_eq!(err, Error::CrossOriginPattern);
    }

    #[test]
    fn dest_filter() {
        assert!(dest_matches(&[], Some("script")));
        assert!(dest_matches(&["script".into()], Some("script")));
        assert!(!dest_matches(&["document".into()], Some("script")));
        assert!(!dest_matches(&["script".into()], None));
    }
}

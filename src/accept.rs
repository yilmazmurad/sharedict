//! `Accept-Encoding` parsing for `dcz` / `dcb`.

/// Return whether `Accept-Encoding` allows `coding`.
///
/// A coding is accepted when it appears with `q` greater than 0, or when `*`
/// appears with `q` greater than 0 and the coding is not explicitly disabled.
#[must_use]
pub fn accepts(accept_encoding: &str, coding: &str) -> bool {
    let mut explicit: Option<f32> = None;
    let mut star: Option<f32> = None;
    for part in accept_encoding.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, q) = parse_coding(part);
        if name.eq_ignore_ascii_case(coding) {
            explicit = Some(q);
        } else if name == "*" {
            star = Some(q);
        }
    }
    match explicit {
        Some(q) => q > 0.0,
        None => star.is_some_and(|q| q > 0.0),
    }
}

fn parse_coding(part: &str) -> (&str, f32) {
    let mut pieces = part.split(';');
    let name = pieces.next().unwrap_or("").trim();
    let mut q = 1.0;
    for param in pieces {
        let param = param.trim();
        if let Some(value) = param
            .strip_prefix("q=")
            .or_else(|| param.strip_prefix("Q="))
        {
            q = value.trim().parse().unwrap_or(0.0);
        }
    }
    (name, q)
}

/// Choose `dcz` over `dcb` when both are enabled and accepted.
#[must_use]
pub fn negotiate(accept_encoding: &str, dcz: bool, dcb: bool) -> Option<&'static str> {
    if dcz && accepts(accept_encoding, "dcz") {
        return Some("dcz");
    }
    if dcb && accepts(accept_encoding, "dcb") {
        return Some("dcb");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_q_values() {
        assert!(accepts("gzip, dcz", "dcz"));
        assert!(!accepts("gzip, dcz;q=0", "dcz"));
        assert!(accepts("*;q=1", "dcz"));
        assert!(!accepts("gzip", "dcz"));
        assert_eq!(negotiate("dcb, dcz", true, true), Some("dcz"));
        assert_eq!(negotiate("dcb", true, true), Some("dcb"));
    }
}

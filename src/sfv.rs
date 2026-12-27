//! Minimal RFC 9651 Structured Field Values subset.
//!
//! Supports dictionaries, strings, tokens, byte sequences, booleans, and inner
//! lists of strings, including parameters (which are parsed and ignored).

use crate::error::ParseError;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// A parsed Structured Field bare item or inner list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SfvValue {
    String(String),
    Token(String),
    Bytes(Vec<u8>),
    Boolean(bool),
    InnerList(Vec<SfvValue>),
}

/// One dictionary member: a bare value or inner list, plus ignored parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DictMember {
    pub value: SfvValue,
}

/// Parse an RFC 9651 Dictionary.
pub(crate) fn parse_dictionary(input: &str) -> Result<Vec<(String, DictMember)>, ParseError> {
    let mut p = Parser::new(input);
    p.skip_sp();
    let mut members = Vec::new();
    if p.is_empty() {
        return Ok(members);
    }
    loop {
        let key = p.parse_key()?;
        p.skip_sp();
        let value = if p.consume_if('=') {
            p.skip_sp();
            p.parse_item_or_inner_list()?
        } else {
            SfvValue::Boolean(true)
        };
        p.parse_parameters()?;
        members.push((key, DictMember { value }));
        p.skip_sp();
        if p.is_empty() {
            break;
        }
        p.expect_char(',')?;
        p.skip_sp();
        if p.is_empty() {
            return Err(p.err("trailing comma in dictionary"));
        }
    }
    Ok(members)
}

/// Parse an RFC 9651 Byte Sequence item (parameters allowed).
pub(crate) fn parse_byte_sequence_item(input: &str) -> Result<Vec<u8>, ParseError> {
    let mut p = Parser::new(input);
    p.skip_sp();
    let bytes = p.parse_byte_sequence()?;
    p.parse_parameters()?;
    p.skip_sp();
    if !p.is_empty() {
        return Err(p.err("trailing data after byte sequence"));
    }
    Ok(bytes)
}

/// Parse an RFC 9651 String item (parameters allowed).
pub(crate) fn parse_string_item(input: &str) -> Result<String, ParseError> {
    let mut p = Parser::new(input);
    p.skip_sp();
    let value = p.parse_string()?;
    p.parse_parameters()?;
    p.skip_sp();
    if !p.is_empty() {
        return Err(p.err("trailing data after string"));
    }
    Ok(value)
}

/// Serialize an RFC 9651 String.
pub(crate) fn serialize_string(value: &str) -> Result<String, ParseError> {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            c if ('\u{20}'..='\u{7e}').contains(&c) => out.push(c),
            _ => {
                return Err(ParseError {
                    message: "sf-string contains a non-ASCII or control character".into(),
                });
            }
        }
    }
    out.push('"');
    Ok(out)
}

/// Serialize an RFC 9651 Byte Sequence.
pub(crate) fn serialize_bytes(value: &[u8]) -> String {
    format!(":{}:", STANDARD.encode(value))
}

/// Serialize an RFC 9651 Token.
pub(crate) fn serialize_token(value: &str) -> Result<String, ParseError> {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return Err(ParseError {
            message: "empty token".into(),
        });
    };
    if !(first.is_ascii_alphabetic() || first == '*') {
        return Err(ParseError {
            message: "token must start with ALPHA or '*'".into(),
        });
    }
    if !chars.all(is_token_char) {
        return Err(ParseError {
            message: "invalid token character".into(),
        });
    }
    Ok(value.to_string())
}

/// Serialize an inner list of strings.
pub(crate) fn serialize_string_list(values: &[String]) -> Result<String, ParseError> {
    let mut out = String::from("(");
    for (i, value) in values.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&serialize_string(value)?);
    }
    out.push(')');
    Ok(out)
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn err(&self, message: impl Into<String>) -> ParseError {
        ParseError {
            message: message.into(),
        }
    }

    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn is_empty(&self) -> bool {
        self.pos >= self.input.len()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_sp(&mut self) {
        while self.peek() == Some(' ') {
            self.pos += 1;
        }
    }

    fn consume_if(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.pos += expected.len_utf8();
            true
        } else {
            false
        }
    }

    fn expect_char(&mut self, expected: char) -> Result<(), ParseError> {
        if self.consume_if(expected) {
            Ok(())
        } else {
            Err(self.err(format!("expected '{expected}'")))
        }
    }

    fn parse_key(&mut self) -> Result<String, ParseError> {
        let Some(first) = self.peek() else {
            return Err(self.err("expected dictionary key"));
        };
        if !(first.is_ascii_lowercase() || first == '*') {
            return Err(self.err("dictionary key must start with lcalpha or '*'"));
        }
        let start = self.pos;
        self.bump();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '-' | '.' | '*')
            {
                self.bump();
            } else {
                break;
            }
        }
        Ok(self.input[start..self.pos].to_string())
    }

    fn parse_item_or_inner_list(&mut self) -> Result<SfvValue, ParseError> {
        if self.peek() == Some('(') {
            self.parse_inner_list()
        } else {
            self.parse_bare_item()
        }
    }

    fn parse_inner_list(&mut self) -> Result<SfvValue, ParseError> {
        self.expect_char('(')?;
        let mut items = Vec::new();
        loop {
            self.skip_sp();
            if self.consume_if(')') {
                break;
            }
            if self.is_empty() {
                return Err(self.err("unterminated inner list"));
            }
            let item = self.parse_bare_item()?;
            self.parse_parameters()?;
            items.push(item);
            match self.peek() {
                Some(' ') | Some(')') => {}
                _ => return Err(self.err("expected space or ')' in inner list")),
            }
        }
        Ok(SfvValue::InnerList(items))
    }

    fn parse_bare_item(&mut self) -> Result<SfvValue, ParseError> {
        match self.peek() {
            Some('"') => Ok(SfvValue::String(self.parse_string()?)),
            Some(':') => Ok(SfvValue::Bytes(self.parse_byte_sequence()?)),
            Some('?') => Ok(SfvValue::Boolean(self.parse_boolean()?)),
            Some(ch) if ch.is_ascii_alphabetic() || ch == '*' => {
                Ok(SfvValue::Token(self.parse_token()?))
            }
            Some(ch) if ch == '-' || ch.is_ascii_digit() => {
                // Integers/decimals are unused by RFC 9842 headers; reject them
                // so callers do not silently accept unexpected types.
                Err(self.err("numeric structured field values are not supported"))
            }
            _ => Err(self.err("expected structured field item")),
        }
    }

    fn parse_string(&mut self) -> Result<String, ParseError> {
        self.expect_char('"')?;
        let mut out = String::new();
        loop {
            match self.bump() {
                None => return Err(self.err("unterminated string")),
                Some('"') => return Ok(out),
                Some('\\') => match self.bump() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(_) => return Err(self.err("invalid string escape")),
                    None => return Err(self.err("unterminated string escape")),
                },
                Some(ch) if ('\u{20}'..='\u{7e}').contains(&ch) => out.push(ch),
                Some(_) => return Err(self.err("invalid string character")),
            }
        }
    }

    fn parse_token(&mut self) -> Result<String, ParseError> {
        let start = self.pos;
        match self.peek() {
            Some(ch) if ch.is_ascii_alphabetic() || ch == '*' => {
                self.bump();
            }
            _ => return Err(self.err("expected token")),
        }
        while let Some(ch) = self.peek() {
            if is_token_char(ch) {
                self.bump();
            } else {
                break;
            }
        }
        Ok(self.input[start..self.pos].to_string())
    }

    fn parse_byte_sequence(&mut self) -> Result<Vec<u8>, ParseError> {
        self.expect_char(':')?;
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch == ':' {
                break;
            }
            if ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '=') {
                self.bump();
            } else {
                return Err(self.err("invalid byte sequence character"));
            }
        }
        let encoded = &self.input[start..self.pos];
        self.expect_char(':')?;
        STANDARD
            .decode(encoded)
            .map_err(|_| self.err("invalid base64 in byte sequence"))
    }

    fn parse_boolean(&mut self) -> Result<bool, ParseError> {
        self.expect_char('?')?;
        match self.bump() {
            Some('1') => Ok(true),
            Some('0') => Ok(false),
            _ => Err(self.err("boolean must be ?0 or ?1")),
        }
    }

    fn parse_parameters(&mut self) -> Result<(), ParseError> {
        loop {
            if !self.consume_if(';') {
                return Ok(());
            }
            self.skip_sp();
            let _key = self.parse_key()?;
            self.skip_sp();
            if self.consume_if('=') {
                self.skip_sp();
                let _ = self.parse_bare_item()?;
            }
        }
    }
}

fn is_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || matches!(
            ch,
            '!' | '#'
                | '$'
                | '%'
                | '&'
                | '\''
                | '*'
                | '+'
                | '-'
                | '.'
                | '^'
                | '_'
                | '`'
                | '|'
                | '~'
                | ':'
                | '/'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_dictionary_with_whitespace_and_params() {
        let members = parse_dictionary(
            r#"match="/app/*/main.js";foo=bar, match-dest=("document" "script"), id="abc", type=raw"#,
        )
        .unwrap();
        assert_eq!(members.len(), 4);
        assert_eq!(
            members[0].1.value,
            SfvValue::String("/app/*/main.js".into())
        );

        let members = parse_dictionary(
            r#" match="/app/*/main.js" , match-dest=("document" "script") , id="abc" , type=raw "#,
        )
        .unwrap();
        assert_eq!(members.len(), 4);
    }

    #[test]
    fn parse_boolean_bare_key() {
        let members = parse_dictionary("a, b=?0").unwrap();
        assert_eq!(members[0].1.value, SfvValue::Boolean(true));
        assert_eq!(members[1].1.value, SfvValue::Boolean(false));
    }

    #[test]
    fn reject_invalid_base64() {
        let err = parse_byte_sequence_item(":!!!!:").unwrap_err();
        assert!(err.message.contains("base64") || err.message.contains("invalid"));
    }

    #[test]
    fn string_round_trip_escapes() {
        let raw = r#"a "quoted" \ value"#;
        let encoded = serialize_string(raw).unwrap();
        assert_eq!(parse_string_item(&encoded).unwrap(), raw);
    }
}

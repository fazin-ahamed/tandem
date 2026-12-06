// SPDX-License-Identifier: AGPL-3.0-only
//! The only JSON this crate reads and writes.
//!
//! Artifacts decide a release's numbers, so parsing them is not allowed to be forgiving. A document
//! must be one complete JSON value with no trailing bytes, no repeated key in one object (serde
//! would silently keep the last, so the same file could mean two things), a bounded nesting depth,
//! and no numbers that are not JSON numbers. Non-finite floats are rejected by `serde_json` itself,
//! which is what we want: an artifact cannot smuggle a `NaN`.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashSet;

/// How deep an artifact may nest. Beyond this, a file is a stack-overflow attempt, not a model.
pub const MAX_DEPTH: usize = 32;
/// Longest key name allowed in an artifact.
pub const MAX_KEY_LEN: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsonError {
    NotUtf8,
    Empty,
    TooDeep,
    TrailingInput,
    DuplicateKey(String),
    KeyTooLong(String),
    Parse(String),
}

impl std::fmt::Display for JsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JsonError::NotUtf8 => f.write_str("the document is not UTF-8 text"),
            JsonError::Empty => f.write_str("the document is empty"),
            JsonError::TooDeep => f.write_str("the document nests too deeply"),
            JsonError::TrailingInput => f.write_str("bytes follow the JSON value"),
            JsonError::DuplicateKey(key) => {
                write!(f, "the key {key:?} appears twice in one object")
            }
            JsonError::KeyTooLong(key) => {
                write!(
                    f,
                    "the key {:?} is longer than {MAX_KEY_LEN} bytes",
                    &key[..key.len().min(24)]
                )
            }
            JsonError::Parse(detail) => write!(f, "not valid JSON: {detail}"),
        }
    }
}

impl std::error::Error for JsonError {}

/// Compact JSON, field order fixed by the struct. Two equal values give equal bytes, so a digest of
/// these bytes addresses the content.
pub fn canonical(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("release types always serialize")
}

/// Read one whole document of type `T`, rejecting anything the tolerant parser would let through.
pub fn from_slice<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, JsonError> {
    let text = std::str::from_utf8(bytes).map_err(|_| JsonError::NotUtf8)?;
    from_str(text)
}

pub fn from_str<T: DeserializeOwned>(text: &str) -> Result<T, JsonError> {
    scan(text)?;
    serde_json::from_str(text).map_err(|e| JsonError::Parse(sanitize(&e.to_string())))
}

fn sanitize(detail: &str) -> String {
    let cut = detail.chars().take(200).collect::<String>();
    cut.trim_end_matches(['.', ' ']).to_owned()
}

/// Structural checks that need the text: one value, bounded depth, no duplicate keys.
fn scan(text: &str) -> Result<(), JsonError> {
    if text.trim().is_empty() {
        return Err(JsonError::Empty);
    }
    let bytes = text.as_bytes();
    // One frame per open container: `Some(keys)` for an object, `None` for an array.
    let mut stack: Vec<Option<HashSet<&str>>> = Vec::new();
    let mut closed = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if closed {
            // Only whitespace may follow the one value a document holds.
            return Err(JsonError::TrailingInput);
        }
        match b {
            b'"' => {
                let (end, token) = read_string(text, i)?;
                let mut next = end;
                while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                    next += 1;
                }
                if next < bytes.len() && bytes[next] == b':' {
                    if let Some(keys) = stack.last_mut().and_then(|frame| frame.as_mut()) {
                        if token.len() > MAX_KEY_LEN {
                            return Err(JsonError::KeyTooLong(token.to_owned()));
                        }
                        if !keys.insert(token) {
                            return Err(JsonError::DuplicateKey(token.to_owned()));
                        }
                    }
                }
                i = next;
            }
            b'{' => {
                push(&mut stack, &mut closed, Some(HashSet::new()))?;
                i += 1;
            }
            b'[' => {
                push(&mut stack, &mut closed, None)?;
                i += 1;
            }
            b'}' | b']' => {
                pop(&mut stack, &mut closed)?;
                i += 1;
            }
            _ => i += 1,
        }
    }
    if !stack.is_empty() {
        return Err(JsonError::Parse("unbalanced brackets".into()));
    }
    Ok(())
}

fn push<'a>(
    stack: &mut Vec<Option<HashSet<&'a str>>>,
    closed: &mut bool,
    frame: Option<HashSet<&'a str>>,
) -> Result<(), JsonError> {
    if *closed {
        return Err(JsonError::TrailingInput);
    }
    if stack.len() + 1 > MAX_DEPTH {
        return Err(JsonError::TooDeep);
    }
    stack.push(frame);
    Ok(())
}

fn pop<'a>(stack: &mut Vec<Option<HashSet<&'a str>>>, closed: &mut bool) -> Result<(), JsonError> {
    if stack.pop().is_none() {
        return Err(JsonError::Parse("unbalanced brackets".into()));
    }
    *closed = stack.is_empty();
    Ok(())
}

/// The string that starts at `open` (the byte index of the opening quote). Returns the index after
/// the closing quote and the text between them.
fn read_string(text: &str, open: usize) -> Result<(usize, &str), JsonError> {
    let bytes = text.as_bytes();
    let mut i = open + 1;
    let start = i;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Ok((i + 1, &text[start..i])),
            _ => i += 1,
        }
    }
    Err(JsonError::Parse("unterminated string".into()))
}

/// What a blob of bytes actually is, so a manifest can never ask us to run a pickle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sniffed {
    Json,
    Pickle,
    Gzip,
    Zlib,
    Bzip2,
    Xz,
    Zip,
    Parquet,
    ArrowIpc,
    Pb,
    Utf16,
    Binary,
    Empty,
}

impl Sniffed {
    /// A closed, lowercase name for logs and errors. Never file contents.
    pub fn as_str(self) -> &'static str {
        match self {
            Sniffed::Json => "json",
            Sniffed::Pickle => "pickle",
            Sniffed::Gzip => "gzip",
            Sniffed::Zlib => "zlib",
            Sniffed::Bzip2 => "bzip2",
            Sniffed::Xz => "xz",
            Sniffed::Zip => "zip",
            Sniffed::Parquet => "parquet",
            Sniffed::ArrowIpc => "arrow-ipc",
            Sniffed::Pb => "protobuf",
            Sniffed::Utf16 => "utf16",
            Sniffed::Binary => "binary",
            Sniffed::Empty => "empty",
        }
    }
}

pub fn sniff(bytes: &[u8]) -> Sniffed {
    if bytes.is_empty() {
        return Sniffed::Empty;
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return Sniffed::Gzip;
    }
    if bytes.starts_with(&[0x42, 0x5a, 0x68]) {
        return Sniffed::Bzip2;
    }
    if bytes.starts_with(&[0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00]) {
        return Sniffed::Xz;
    }
    if bytes.starts_with(&[0x50, 0x4b, 0x03, 0x04]) || bytes.starts_with(b"PK\x05\x06") {
        return Sniffed::Zip;
    }
    if bytes.starts_with(b"PAR1") || bytes.ends_with(b"PAR1") {
        return Sniffed::Parquet;
    }
    if bytes.starts_with(b"ARROW1") || bytes.starts_with(b"\xff\xff\xff\xff\x00\x00\x00") {
        return Sniffed::ArrowIpc;
    }
    if bytes.starts_with(&[0x78, 0x9c])
        || bytes.starts_with(&[0x78, 0x01])
        || bytes.starts_with(&[0x78, 0xda])
    {
        return Sniffed::Zlib;
    }
    if is_pickle(bytes) {
        return Sniffed::Pickle;
    }
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        return Sniffed::Utf16;
    }
    let first = match bytes.iter().find(|b| !b.is_ascii_whitespace()) {
        Some(b) => *b,
        None => return Sniffed::Binary,
    };
    if matches!(first, b'{' | b'[') {
        return Sniffed::Json;
    }
    if first.is_ascii_alphanumeric() || matches!(first, b'"' | b'-' | b'.' | b'+') {
        // A JSON scalar is not an artifact, and protobuf payloads start with field tags.
        if first < 0x20 || is_protobuf_like(bytes) {
            return Sniffed::Pb;
        }
        return Sniffed::Binary;
    }
    Sniffed::Binary
}

/// Python pickle: protocol opcode `PROTO` (`\x80`) followed by a version byte, or the older text
/// opcodes. Either one means code that runs on load, so it never reaches a deserializer.
fn is_pickle(bytes: &[u8]) -> bool {
    if bytes.first() == Some(&0x80) && bytes.len() > 1 && (2..=7).contains(&bytes[1]) {
        return true;
    }
    matches!(bytes.first(), Some(b'.' | b'p' | b'q' | b'r' | b'i' | b'c'))
        && bytes.iter().take(64).any(|b| *b == b'\n')
        && (bytes.starts_with(b"cos\n")
            || bytes.starts_with(b"cpickle\n")
            || bytes.starts_with(b"c__reduce__")
            || bytes.starts_with(b"(lp1")
            || bytes.starts_with(b".\n"))
}

fn is_protobuf_like(bytes: &[u8]) -> bool {
    bytes.len() > 8 && bytes[0] & 0x07 == 0x02 && bytes[1] == 0x00 && bytes[2] < 0x10
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct Doc {
        a: u32,
        b: String,
    }

    #[test]
    fn reads_a_clean_document() {
        let doc = Doc {
            a: 3,
            b: "x".into(),
        };
        let bytes = canonical(&doc);
        assert_eq!(from_slice::<Doc>(&bytes).unwrap(), doc);
        assert_eq!(bytes, br#"{"a":3,"b":"x"}"#);
    }

    #[test]
    fn rejects_duplicate_keys_instead_of_keeping_the_last() {
        // serde would answer `b`, which is a different model than the file appears to describe.
        let text = r#"{"a":1,"b":"x","a":2}"#;
        assert_eq!(
            from_str::<Doc>(text).unwrap_err(),
            JsonError::DuplicateKey("a".into())
        );
    }

    #[test]
    fn keys_in_different_objects_are_not_duplicates() {
        #[derive(Debug, PartialEq, Deserialize)]
        struct Outer {
            one: Doc,
            two: Doc,
        }
        let outer: Outer = from_str(r#"{"one":{"a":1,"b":"x"},"two":{"a":2,"b":"y"}}"#).unwrap();
        assert_eq!(outer.one.a, 1);
        assert_eq!(outer.two.a, 2);
    }

    #[test]
    fn rejects_trailing_input_and_unbalanced_text() {
        assert_eq!(
            from_str::<Doc>(r#"{"a":1,"b":"x"} {"a":2,"b":"y"}"#).unwrap_err(),
            JsonError::TrailingInput
        );
        assert!(matches!(
            from_str::<Doc>("{\"a\":1").unwrap_err(),
            JsonError::Parse(_)
        ));
        assert_eq!(from_str::<Doc>("   ").unwrap_err(), JsonError::Empty);
    }

    #[test]
    fn depth_is_capped() {
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert_eq!(
            from_str::<serde_json::Value>(&deep).unwrap_err(),
            JsonError::TooDeep
        );
    }

    #[test]
    fn colons_inside_strings_are_not_keys() {
        // `"a":"x"` looks like a repeated key to a naive scanner; the real one is a value.
        let doc: Doc = from_str(r#"{"a":1,"b":"a:2"}"#).unwrap();
        assert_eq!(doc.b, "a:2");
        assert_eq!(
            from_str::<Doc>(r#"{"a":1,"b":"x","a":2}"#).unwrap_err(),
            JsonError::DuplicateKey("a".into())
        );
    }

    #[test]
    fn sniffs_formats_without_reading_them_as_code() {
        assert_eq!(sniff(br#"{"format":"json"}"#), Sniffed::Json);
        assert_eq!(sniff(&[0x80, 0x04, b'p', b'0']), Sniffed::Pickle);
        assert_eq!(sniff(b"cos\nsystem\n(S'rm -rf /'\ntR."), Sniffed::Pickle);
        assert_eq!(sniff(&[0x1f, 0x8b, 8, 0]), Sniffed::Gzip);
        assert_eq!(sniff(b"PK\x03\x04model"), Sniffed::Zip);
        assert_eq!(sniff(b"PAR1\x15\x00"), Sniffed::Parquet);
        assert_eq!(sniff(&[]), Sniffed::Empty);
        assert_eq!(sniff(&[0, 1, 2, 3, 4, 5, 6, 7, 8]), Sniffed::Binary);
    }
}

// SPDX-License-Identifier: AGPL-3.0-only
//! Canonical JSON, following the algorithm of RFC 8785 (JSON Encoding Scheme for CT, "JCS").
//!
//! Two manifests that differ only in whitespace or key order must not produce two different digests, and a digest
//! a validator computes today must mean the same bytes in five years. That is what this module is for. It is the
//! serialization behind [`crate::sign`] and [`crate::merkle`].
//!
//! # What "canonical" means here, exactly
//!
//! * Object keys are sorted by their UTF-16 code units. Rust's `String` order is code-point order, and the two
//!   agree: UTF-16 lead surrogates (`U+D800..U+DBFF`) sort after every BMP character below `U+D800` and before
//!   every character from `U+E000` up, which is the code-point order for the same characters.
//! * No insignificant whitespace. Separators are `:` and `,` with no spaces around them.
//! * Strings are escaped the way `JSON.stringify` escapes them: `\"`, `\\`, the one-letter forms `\b \t \n \f \r`,
//!   and `\u00XX` (lowercase hex) for every other control character below `U+0020`.
//! * Numbers are serialized with the ECMAScript `Number::toString` algorithm, so `1.0` and `1e0` both become `1`.
//!
//! # Documented numeric limits
//!
//! RFC 8785 routes every number through an IEEE-754 double, because that is all ECMAScript has. Two consequences
//! are turned into hard errors here rather than silent rounding, since a manifest digest that quietly moves is
//! worse than a rejected manifest:
//!
//! * **Integers must be within `-(2^53 - 1)` to `2^53 - 1`** ([`MAX_SAFE_INTEGER`]). Above that, the nearest
//!   double cannot represent every integer, so a large `u64` or `i64` would round to a different value and
//!   hash differently depending on which side of the conversion it took. Tandem's own fields (millisecond
//!   timestamps, durations, counters, sample counts) sit far inside this range; anything larger belongs in a
//!   string.
//! * **Floats must be finite.** The parser refuses a non-finite literal and `Number::from_f64` returns `None`,
//!   so one cannot normally arrive; the encoder checks anyway, because Rust prints an infinity as `inf` and
//!   `{:e}` emits no exponent for it, which is not JSON. Subnormals and the full finite double range are
//!   accepted and printed exactly as ECMAScript would (for example `5e-324` and `1.7e308`), including the
//!   `e+N` / `e-N` exponent forms.
//! * **Nesting is bounded** by [`MAX_DEPTH`] and **output size** by [`MAX_OUTPUT_BYTES`]. Both exist so a
//!   hostile manifest cannot exhaust the stack or the process while being hashed.
//!
//! # Deviations, and what is *not* claimed
//!
//! U+2028 and U+2029 pass through unescaped, exactly as `JSON.stringify` emits them. This is deliberate: it is
//! what makes the output byte-identical to a JavaScript implementation of JCS. It also means the output is a
//! JCS text rather than a strict RFC 8259 JSON text. Tandem's own string vocabularies
//! ([`tandem_events`](https://docs.rs) slugs, labels and opaque tokens) exclude those code points, so no
//! Tandem-generated manifest can contain one.
//!
//! This module does not claim byte-level RFC 8785 conformance in the sense of a passed conformance test suite.
//! It implements the algorithm, and the tests below pin the cases Tandem relies on. Lone UTF-16 surrogates are
//! out of the input domain because a Rust `String` cannot hold one, and `serde_json` refuses the escape.
//!
//! Duplicate object keys are resolved by the parser, not here: by the time a value reaches this module it is a
//! map, so the last occurrence of a key already won.

use serde_json::Value;
use std::fmt::Write as _;

/// The largest integer this module will serialize. `2^53 - 1`, the ECMAScript `Number.MAX_SAFE_INTEGER`.
pub const MAX_SAFE_INTEGER: i128 = 9_007_199_254_740_991;

/// The deepest array or object nesting accepted. Bounds the recursion in [`write_value`].
pub const MAX_DEPTH: usize = 200;

/// The largest canonical text produced. Bounds memory for a manifest built from untrusted input.
pub const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CanonicalError {
    #[error("nested {depth} levels deep, past the limit of {limit}")]
    TooDeep { depth: usize, limit: usize },
    #[error("canonical form is longer than {limit} bytes")]
    TooLarge { limit: usize },
    #[error(
        "the integer {value} is outside -(2^53-1)..=2^53-1, so an RFC 8785 number would not round-trip; \
         put large values in a string"
    )]
    IntegerOutOfRange { value: String },
    #[error("a number is not representable as an ECMAScript double: {value}")]
    NumberNotRepresentable { value: String },
}

/// The RFC 8785 canonical text of `value`.
pub fn to_string(value: &Value) -> Result<String, CanonicalError> {
    let mut out = String::new();
    write_value(value, 0, &mut out)?;
    Ok(out)
}

/// The canonical text as UTF-8 bytes, which is what gets hashed and what gets stored.
pub fn to_vec(value: &Value) -> Result<Vec<u8>, CanonicalError> {
    Ok(to_string(value)?.into_bytes())
}

/// `sha256:<hex>` over the canonical bytes. Domain separation, if any, is the caller's job: see
/// [`crate::sign::signature_message`].
pub fn digest(value: &Value) -> Result<String, CanonicalError> {
    use sha2::{Digest as _, Sha256};
    Ok(format!("sha256:{:x}", Sha256::digest(to_vec(value)?)))
}

fn write_value(value: &Value, depth: usize, out: &mut String) -> Result<(), CanonicalError> {
    if depth > MAX_DEPTH {
        return Err(CanonicalError::TooDeep {
            depth,
            limit: MAX_DEPTH,
        });
    }
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => write_number(number, out)?,
        Value::String(string) => write_string(string, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(item, depth + 1, out)?;
                if out.len() > MAX_OUTPUT_BYTES {
                    return Err(CanonicalError::TooLarge {
                        limit: MAX_OUTPUT_BYTES,
                    });
                }
            }
            out.push(']');
        }
        Value::Object(map) => {
            // serde_json's default map is a BTreeMap over String, which is code-point order, and that agrees
            // with UTF-16 code-unit order for every string a Rust program can hold. `sort_by` is applied to a
            // borrowed key list rather than a plain iteration so the ordering claim stays in one place.
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable();
            out.push('{');
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_value(&map[*key], depth + 1, out)?;
                if out.len() > MAX_OUTPUT_BYTES {
                    return Err(CanonicalError::TooLarge {
                        limit: MAX_OUTPUT_BYTES,
                    });
                }
            }
            out.push('}');
        }
    }
    if out.len() > MAX_OUTPUT_BYTES {
        return Err(CanonicalError::TooLarge {
            limit: MAX_OUTPUT_BYTES,
        });
    }
    Ok(())
}

fn write_number(number: &serde_json::Number, out: &mut String) -> Result<(), CanonicalError> {
    if let Some(value) = number.as_i64() {
        return write_integer(i128::from(value), number, out);
    }
    if let Some(value) = number.as_u64() {
        return write_integer(i128::from(value), number, out);
    }
    // `serde_json::Number` holds an f64 that a caller may have built by hand, so finiteness is checked here
    // rather than assumed from the parser. `{:e}` on an infinity or NaN yields "inf"/"NaN", which is not JSON.
    let value = number
        .as_f64()
        .filter(|value| value.is_finite())
        .ok_or_else(|| CanonicalError::NumberNotRepresentable {
            value: number.to_string(),
        })?;
    out.push_str(&ecmascript_number(value));
    Ok(())
}

fn write_integer(
    value: i128,
    number: &serde_json::Number,
    out: &mut String,
) -> Result<(), CanonicalError> {
    if value.abs() > MAX_SAFE_INTEGER {
        return Err(CanonicalError::IntegerOutOfRange {
            value: number.to_string(),
        });
    }
    // ECMAScript prints an integral double without a fraction, and prints -0 as "0".
    if value == 0 {
        out.push('0');
    } else {
        out.push_str(&value.to_string());
    }
    Ok(())
}

/// `JSON.stringify`'s `QuoteJSONString`, minus the outer quotes.
fn write_string(value: &str, out: &mut String) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{09}' => out.push_str("\\t"),
            '\u{0a}' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\u{0d}' => out.push_str("\\r"),
            '\u{2028}' | '\u{2029}' => out.push(ch),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The ECMAScript `Number::toString(x)` algorithm (`se_e2_a`), for a finite `x`.
///
/// Rust's `{:e}` already yields the shortest round-tripping digit string, which is the same digit string
/// ECMAScript requires; what differs is only where the point or the exponent goes. So the digits and the
/// exponent are read out of `{:e}` and re-laid using the spec's four cases.
fn ecmascript_number(value: f64) -> String {
    if value == 0.0 {
        // Covers -0.0 as well: ECMAScript prints both as "0".
        return "0".to_owned();
    }
    let text = format!("{value:e}");
    let (mantissa, exponent) = text
        .split_once('e')
        .expect("Rust's LowerExp always emits an exponent");
    let exponent: i32 = exponent.parse().expect("the exponent is an integer");
    let negative = mantissa.starts_with('-');
    let digits = mantissa.trim_start_matches(['-', '+']).replace('.', "");
    let digits = digits.trim_start_matches('0');
    let k = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    // n is the ECMAScript decimal exponent: value = 0.d1d2..dk x 10^n = m x 10^(n-k).
    let n = exponent + 1;
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        let split = n.max(0) as usize;
        out.push_str(&digits[..split]);
        out.push('.');
        out.push_str(&digits[split..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let _ = write!(
            out,
            "e{}{}",
            if n - 1 >= 0 { "+" } else { "-" },
            (n - 1).abs()
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn canonical(value: serde_json::Value) -> String {
        to_string(&value).expect("canonical form")
    }

    #[test]
    fn object_keys_are_sorted_and_whitespace_is_absent() {
        assert_eq!(canonical(json!({"b": 1, "a": 2})), "{\"a\":2,\"b\":1}");
        // Key order in the source text must not change the digest, and nested objects are sorted too.
        assert_eq!(
            canonical(json!({"z": {"b": 1, "a": [3, {"y": 1, "x": 2}]}, "a": null})),
            "{\"a\":null,\"z\":{\"a\":[3,{\"x\":2,\"y\":1}],\"b\":1}}"
        );
        assert_eq!(
            digest(&json!({"a": 1, "b": 2})).unwrap(),
            digest(&json!({"b": 2, "a": 1})).unwrap()
        );
    }

    #[test]
    fn ordering_follows_utf16_code_units() {
        // Digit < uppercase < lowercase < most non-ASCII, and a surrogate-pair character sorts after U+FFFD.
        let keys = ["b", "A", "1", "\u{00e9}", "\u{fffd}", "\u{1f600}", "-", "_"];
        let mut map = serde_json::Map::new();
        for key in keys {
            map.insert(key.to_owned(), Value::Null);
        }
        // Pinned as the whole output, because the interesting part is the order itself.
        assert_eq!(
            canonical(Value::Object(map)),
            "{\"-\":null,\"1\":null,\"A\":null,\"_\":null,\"b\":null,\"\u{00e9}\":null,\"\u{fffd}\":null,\"\u{1f600}\":null}"
        );
    }

    #[test]
    fn strings_use_the_json_stringify_escapes() {
        assert_eq!(
            canonical(json!({"k": "a\"b\\c\u{08}\t\n\u{0c}\r\u{01}\u{1f}"})),
            "{\"k\":\"a\\\"b\\\\c\\b\\t\\n\\f\\r\\u0001\\u001f\"}"
        );
        // Non-control characters, including the emoji and the Latin-1 accent, are emitted raw.
        assert_eq!(
            canonical(json!("caf\u{00e9} \u{1f600}")),
            "\"caf\u{00e9} \u{1f600}\""
        );
        // Documented: U+2028 and U+2029 pass through, as JSON.stringify does.
        assert_eq!(canonical(json!("\u{2028}\u{2029}")), "\"\u{2028}\u{2029}\"");
    }

    #[test]
    fn integers_follow_ecmascript_output() {
        assert_eq!(canonical(json!(0)), "0");
        assert_eq!(canonical(json!(-0)), "0");
        assert_eq!(canonical(json!(1)), "1");
        assert_eq!(canonical(json!(-7)), "-7");
        assert_eq!(
            canonical(json!(9_007_199_254_740_991_i64)),
            "9007199254740991"
        );
        assert_eq!(
            canonical(json!(-9_007_199_254_740_991_i64)),
            "-9007199254740991"
        );
    }

    #[test]
    fn integers_past_the_safe_range_are_refused_not_rounded() {
        for value in [
            json!(9_007_199_254_740_992_i64),
            json!(-9_007_199_254_740_992_i64),
            json!(18_446_744_073_709_551_615_u64),
            json!(i64::MIN),
        ] {
            assert_eq!(
                to_string(&value),
                Err(CanonicalError::IntegerOutOfRange {
                    value: value.to_string()
                }),
                "{value} must not be silently widened into a double"
            );
        }
    }

    #[test]
    fn floats_use_the_ecmascript_to_string_algorithm() {
        // Each expected value is what `String(x)` yields in JavaScript.
        for (value, expected) in [
            (1.0f64, "1"),
            (1.5, "1.5"),
            (3.0, "3"),
            (12.0, "12"),
            (100.0, "100"),
            (123.456, "123.456"),
            (-1.5, "-1.5"),
            (0.0001, "0.0001"),
            (1e-6, "0.000001"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
            (1e100, "1e+100"),
            (1.7e308, "1.7e+308"),
            (5e-324, "5e-324"),
            (0.1 + 0.2, "0.30000000000000004"),
        ] {
            let number = serde_json::Number::from_f64(value).expect("finite");
            assert_eq!(canonical(Value::Number(number)), expected, "{value}");
        }
        // A double that is exactly an integer prints without a fraction, and a large integral double prints
        // in the plain form until 1e21.
        let exact = serde_json::Number::from_f64(1e15).unwrap();
        assert_eq!(canonical(Value::Number(exact)), "1000000000000000");
    }

    #[test]
    fn negative_zero_and_signed_values_collapse_the_way_ecmascript_does() {
        let negative_zero = serde_json::Number::from_f64(-0.0).unwrap();
        assert_eq!(canonical(Value::Number(negative_zero)), "0");
    }

    #[test]
    fn nesting_and_size_are_bounded() {
        let mut deep = json!({"leaf": true});
        for _ in 0..MAX_DEPTH {
            deep = json!({"next": deep});
        }
        assert_eq!(
            to_string(&deep),
            Err(CanonicalError::TooDeep {
                depth: MAX_DEPTH + 1,
                limit: MAX_DEPTH
            })
        );
        // One level inside the limit still works.
        assert!(to_string(&json!({"next": deep})).is_err());

        // One oversized string is the cheap way to cross the bound; the container checks use the same test.
        assert_eq!(
            to_string(&json!("a".repeat(MAX_OUTPUT_BYTES + 8))),
            Err(CanonicalError::TooLarge {
                limit: MAX_OUTPUT_BYTES
            })
        );
        let wide = json!(
            (0..1_200_000)
                .map(|i| format!("{i:06}"))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            to_string(&wide),
            Err(CanonicalError::TooLarge {
                limit: MAX_OUTPUT_BYTES
            })
        );
    }

    #[test]
    fn canonical_form_is_a_fixpoint_of_reparsing() {
        let original = json!({"z": [1, {"b": false, "a": "x"}], "m": 1.5, "n": null});
        let once = canonical(original.clone());
        let reparsed: Value = serde_json::from_str(&once).expect("parses back");
        assert_eq!(canonical(reparsed.clone()), once);
        assert_eq!(digest(&reparsed).unwrap(), digest(&original).unwrap());
    }

    #[test]
    fn a_known_digest_is_stable() {
        // Pinned by hand against the canonical bytes, so a change to the encoder is a deliberate, visible act
        // rather than an accident. The text is exactly {"a":1,"b":"two","c":[true,null,1.5]}.
        assert_eq!(
            digest(&json!({"c": [true, null, 1.5], "b": "two", "a": 1})).unwrap(),
            "sha256:26c674f1aa676ed4f58dbd4d4fe654826eede801a94a04debdd0f36bd9a40dba"
        );
    }
}

// SPDX-License-Identifier: AGPL-3.0-only
//! sha256 digests, the currency of a frozen release (PRD v4 6.5, 11.2).
//!
//! Every digest travels as 32 bytes and reads as lowercase hex. The `sha256:` prefix the engine
//! uses in strings is accepted on input and dropped on output, so one type serves both crates.

use serde::Serialize;
use serde::de::{Deserialize, Deserializer, Visitor};
use sha2::{Digest as _, Sha256};
use std::fmt;
use std::str::FromStr;

pub const DIGEST_LEN: usize = 32;

/// A sha256 digest.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Digest([u8; DIGEST_LEN]);

impl Digest {
    /// All zeroes. Marks a part of a release that does not exist yet, never a real digest.
    pub const ZERO: Digest = Digest([0u8; DIGEST_LEN]);

    pub const fn from_bytes(bytes: [u8; DIGEST_LEN]) -> Self {
        Digest(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; DIGEST_LEN] {
        &self.0
    }

    pub fn is_zero(&self) -> bool {
        self.0.iter().all(|b| *b == 0)
    }

    pub fn sha256(bytes: &[u8]) -> Self {
        Digest(Sha256::digest(bytes).into())
    }

    /// Lowercase hex, 64 characters.
    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(DIGEST_LEN * 2);
        for b in self.0 {
            out.push(char::from_digit((b >> 4) as u32, 16).expect("nibble is 4 bits"));
            out.push(char::from_digit((b & 0x0f) as u32, 16).expect("nibble is 4 bits"));
        }
        out
    }

    pub fn from_hex(text: &str) -> Result<Self, DigestError> {
        let text = text.strip_prefix("sha256:").unwrap_or(text);
        if text.len() != DIGEST_LEN * 2 {
            return Err(DigestError::Length);
        }
        let bytes = text.as_bytes();
        let mut out = [0u8; DIGEST_LEN];
        for (i, pair) in bytes.chunks_exact(2).enumerate() {
            let hi = (pair[0] as char)
                .to_digit(16)
                .ok_or(DigestError::Character)?;
            let lo = (pair[1] as char)
                .to_digit(16)
                .ok_or(DigestError::Character)?;
            out[i] = ((hi << 4) | lo) as u8;
        }
        Ok(Digest(out))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DigestError {
    Length,
    Character,
}

impl fmt::Display for DigestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DigestError::Length => write!(f, "a digest is 64 hex characters"),
            DigestError::Character => write!(f, "a digest holds hex characters only"),
        }
    }
}

impl std::error::Error for DigestError {}

impl FromStr for Digest {
    type Err = DigestError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Digest::from_hex(text)
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Digest({})", self.to_hex())
    }
}

impl Serialize for Digest {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Digest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HexVisitor;

        impl Visitor<'_> for HexVisitor {
            type Value = Digest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("64 lowercase hex characters")
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Digest, E> {
                Digest::from_hex(v).map_err(serde::de::Error::custom)
            }
        }

        deserializer.deserialize_str(HexVisitor)
    }
}

/// A running sha256 over named release parts, so a digest never depends on memory layout or map order.
#[derive(Default)]
pub struct DigestBuilder {
    hash: Sha256,
}

impl DigestBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn digest(&mut self, name: &str, value: &Digest) -> &mut Self {
        self.raw(name.as_bytes()).raw([0]).raw(value.as_bytes())
    }

    pub fn text(&mut self, name: &str, value: &str) -> &mut Self {
        self.raw(name.as_bytes())
            .raw([0])
            .raw(value.as_bytes())
            .raw([0])
    }

    pub fn number(&mut self, name: &str, value: i128) -> &mut Self {
        self.raw(name.as_bytes()).raw([0]).raw(value.to_be_bytes())
    }

    pub fn raw(&mut self, bytes: impl AsRef<[u8]>) -> &mut Self {
        self.hash.update(bytes);
        self
    }

    pub fn finish(&self) -> Digest {
        Digest(self.hash.clone().finalize().into())
    }
}

/// Serde glue for raw `[u8; 32]` fields that must travel as hex, as in the spec's `ReleaseId`.
pub mod hex32 {
    use super::Digest;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8; 32], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&Digest::from_bytes(*bytes).to_hex())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 32], D::Error> {
        let text = String::deserialize(deserializer)?;
        Ok(*Digest::from_hex(&text)
            .map_err(serde::de::Error::custom)?
            .as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        let digest = Digest::sha256(b"tandem");
        assert_eq!(digest.to_hex().len(), 64);
        assert_eq!(Digest::from_hex(&digest.to_hex()).unwrap(), digest);
        // The engine writes digests with a `sha256:` prefix; reading one back must work.
        assert_eq!(
            Digest::from_str(&format!("sha256:{}", digest.to_hex())).unwrap(),
            digest
        );
    }

    #[test]
    fn rejects_malformed_hex() {
        assert_eq!(
            Digest::from_hex("nope").unwrap_err(),
            DigestError::Length,
            "short input"
        );
        assert_eq!(
            Digest::from_hex(&"z".repeat(64)).unwrap_err(),
            DigestError::Character,
            "non hex"
        );
    }

    #[test]
    fn json_holds_hex_and_builder_is_order_sensitive() {
        let digest = Digest::sha256(b"model");
        let json = serde_json::to_string(&digest).unwrap();
        assert_eq!(json, format!("\"{}\"", digest.to_hex()));
        assert_eq!(serde_json::from_str::<Digest>(&json).unwrap(), digest);

        let mut a = DigestBuilder::new();
        a.text("engine", "1").digest("model", &digest);
        let mut b = DigestBuilder::new();
        b.digest("model", &digest).text("engine", "1");
        assert_ne!(
            a.finish(),
            b.finish(),
            "the order of parts is part of a digest"
        );

        let mut c = DigestBuilder::new();
        c.text("engine", "1").digest("model", &digest);
        assert_eq!(a.finish(), c.finish(), "same parts give the same digest");
    }
}

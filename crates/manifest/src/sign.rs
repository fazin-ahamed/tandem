// SPDX-License-Identifier: AGPL-3.0-only
//! Domain-separated Ed25519 signing of canonical manifests, and a trust store that can rotate and revoke.
//!
//! This covers the addendum's section 9: an established Ed25519 implementation, canonical serialization, a
//! domain separator, key IDs, documented rotation and revocation, and explicit failure behavior.
//!
//! # The message that is signed
//!
//! ```text
//! signing_input = domain_tag_utf8 || 0x00 || canonical_json(body)
//! ```
//!
//! The separator is one NUL byte and domain tags are validated to printable ASCII with no NUL, so the
//! concatenation is unambiguous and a signature cannot be moved between domains: release manifests, gate
//! reports and measurement pins each carry their own tag. [`validate_domain`] rejects a malformed tag at the
//! boundary rather than producing a signing input that could collide with another domain.
//!
//! # What a signature proves, and what it does not
//!
//! It proves that a key in the trust store approved *these exact canonical bytes* under *this domain tag*.
//!
//! It does not prove that the claim inside those bytes is true, that the signer was a particular person, that
//! the device producing the input was real, or that the server storing the signature is honest. A signed
//! receipt proves receipt, not truth. A checksum is not a signature, and this module keeps them visibly apart:
//! [`crate::canonical::digest`] is a checksum, [`Signed`] is a signature.
//!
//! # Key hygiene
//!
//! Manifest signing keys are separate from ingest keys and from webhook HMAC secrets; nothing in Tandem reuses
//! a key across those roles. A [`SigningKey`] is built from 32 bytes the caller obtained elsewhere, because a
//! signing module with its own RNG can silently fall back to a weak source. Who holds which key is an
//! operational fact this crate cannot see, and does not pretend to.
//!
//! # Trust, precisely
//!
//! A signature verifies when the named key was valid at the checked instant: at or after `valid_from_ms`,
//! before `valid_until_ms` if set, and not revoked at or before that instant. Rotation closes the old key at
//! the exact moment the new one opens, so no instant is covered by two keys and historical signatures keep
//! verifying. Revocation takes an instant too: revoking at `T` makes checks *at or after* `T` fail with
//! [`VerificationError::RevokedKey`], while a check whose instant is before `T` still passes. One call
//! therefore expresses both "this key is retired, keep trusting its past work" and "this key leaked, trust
//! nothing from now on"; for a leak, pass a time at or before the earliest signature you want dead.
//!
//! So checking a stored artifact means passing the instant recorded *inside* it, and checking a fresh one means
//! passing `now`. Passing `now` for a historical artifact is the conservative choice when its own timestamp is
//! not trusted. No clock is read here, so the caller decides.

use crate::canonical;
use ed25519_dalek::{
    Signature as DalekSignature, SigningKey as DalekSigningKey, VerifyingKey as DalekVerifyingKey,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use signature::Signer as _;
use std::collections::BTreeMap;

/// Domain separation prefix for a key ID, so a key ID cannot be confused with any other digest in the system.
const KEY_ID_DOMAIN: &[u8] = b"tandem-manifest-key-id-v1\0";

/// The largest body, in canonical bytes, that will be signed or verified. Stops an untrusted manifest from
/// being hashed without limit.
pub const MAX_BODY_BYTES: usize = canonical::MAX_OUTPUT_BYTES;

/// A manifest kind. The tag is part of every signed message, so two kinds never share a signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Domain(pub &'static str);

impl Domain {
    /// The release manifest naming the estimator version a deployment serves.
    pub const RELEASE: Self = Self("tandem-release-manifest-v1");
    /// A signed independent-gate report, bound to one artifact and one policy.
    pub const GATE_REPORT: Self = Self("tandem-gate-report-v1");
    /// A pinned external measurement a program relies on.
    pub const MEASUREMENT_PIN: Self = Self("tandem-measurement-pin-v1");
    /// A signed Merkle checkpoint, see [`crate::merkle`].
    pub const CHECKPOINT: Self = Self("tandem-checkpoint-v1");
    /// A validator-owned dataset manifest.
    pub const DATASET_MANIFEST: Self = Self("tandem-dataset-manifest-v1");
    /// A recorded evaluation run.
    pub const EVALUATION_RUN: Self = Self("tandem-evaluation-run-v1");
    /// A research cycle record, so a cycle's evidence is bound and not editable after the fact.
    pub const RESEARCH_CYCLE: Self = Self("tandem-research-cycle-v1");

    /// A model release manifest: which weights, calibration and policy a server may load for shadow use.
    pub const MODEL: Self = Self("tandem-model-manifest-v1");

    pub fn new(tag: &'static str) -> Option<Self> {
        validate_domain(tag).then_some(Self(tag))
    }
}

/// Whether `tag` is safe to use as a domain separator: non-empty, bounded, printable ASCII, no NUL.
pub fn validate_domain(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= 64 && tag.bytes().all(|b| (0x20..0x7f).contains(&b))
}

impl std::fmt::Display for Domain {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(self.0)
    }
}

/// A manifest body that knows its own domain, so callers do not pass the tag by hand and cannot pass the
/// wrong one.
pub trait SignedManifest: Serialize + DeserializeOwned {
    const DOMAIN: Domain;
}

/// The stable public handle for a signing key: SHA-256 over a domain-separated form of the verifying key.
///
/// A full 64-character hex digest rather than a short prefix, on purpose. A truncated ID reads better but
/// invites pointing the configuration at the wrong key, and a key-ID collision is a trust decision made about
/// a key nobody meant to trust. Short forms are a display concern outside this type.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct KeyId(pub String);

impl KeyId {
    fn of(key: &DalekVerifyingKey) -> Self {
        let mut hash = Sha256::new();
        hash.update(KEY_ID_DOMAIN);
        hash.update(key.to_bytes());
        Self(hex(&hash.finalize()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for KeyId {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl TryFrom<String> for KeyId {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        (value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        .then_some(Self(value))
        .ok_or_else(|| "a key id is 64 lowercase hex characters".to_owned())
    }
}

impl From<KeyId> for String {
    fn from(value: KeyId) -> String {
        value.0
    }
}

/// A private signing key. Held by the release authority; never by a worker or by a server that only verifies.
pub struct SigningKey(DalekSigningKey);

impl SigningKey {
    /// From 32 secret bytes. Where those bytes came from is the caller's responsibility, and this crate
    /// deliberately owns no RNG so it cannot be the place a weak seed goes unnoticed.
    pub fn from_bytes(seed: &[u8; 32]) -> Self {
        Self(DalekSigningKey::from_bytes(seed))
    }

    /// From a slice of any length, refusing instead of truncating a short or long secret.
    pub fn from_slice(seed: &[u8]) -> Option<Self> {
        let bytes: &[u8; 32] = seed.try_into().ok()?;
        Some(Self::from_bytes(bytes))
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        VerifyingKey(self.0.verifying_key())
    }

    pub fn key_id(&self) -> KeyId {
        KeyId::of(&self.0.verifying_key())
    }
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Secret material never reaches a log.
        out.debug_struct("SigningKey")
            .field("key_id", &self.key_id())
            .finish_non_exhaustive()
    }
}

/// The public half of a key, safe to hand to every verifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifyingKey(DalekVerifyingKey);

impl VerifyingKey {
    pub fn from_bytes(bytes: &[u8; 32]) -> Result<Self, VerificationError> {
        DalekVerifyingKey::from_bytes(bytes)
            .map(Self)
            .map_err(|_| VerificationError::MalformedKey)
    }

    /// Decode the hex form used in configuration and in a trust-store column.
    pub fn from_hex(text: &str) -> Result<Self, VerificationError> {
        let bytes = unhex(text).ok_or(VerificationError::MalformedKey)?;
        let bytes: &[u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| VerificationError::MalformedKey)?;
        Self::from_bytes(bytes)
    }

    pub fn to_hex(&self) -> String {
        hex(&self.0.to_bytes())
    }

    pub fn key_id(&self) -> KeyId {
        KeyId::of(&self.0)
    }
}

/// The exact bytes a signature covers. Public so an independent verifier written elsewhere can reproduce them
/// without depending on this crate's internals.
pub fn signature_message(domain: &str, body: &Value) -> Result<Vec<u8>, VerificationError> {
    if !validate_domain(domain) {
        return Err(VerificationError::MalformedDomain);
    }
    let canonical = canonical::to_vec(body)?;
    if canonical.len() > MAX_BODY_BYTES {
        return Err(VerificationError::TooLarge {
            limit: MAX_BODY_BYTES,
        });
    }
    let mut message = Vec::with_capacity(domain.len() + 1 + canonical.len());
    message.extend_from_slice(domain.as_bytes());
    message.push(0);
    message.extend_from_slice(&canonical);
    Ok(message)
}

/// A manifest body, the domain it was signed in, the key that signed it, and the signature.
///
/// `body` is carried as JSON so a verifier can check a manifest whose concrete Rust type it does not know,
/// which is what the ops API and a database column both need. The signature covers the canonical form of that
/// body, so editing `body` in place invalidates the signature rather than quietly changing what was approved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    pub domain: String,
    pub key_id: String,
    /// Lowercase hex, 128 characters. Hex rather than base64 because these values land in text columns beside
    /// `sha256:` digests, and two encodings side by side is where copy-paste bugs live.
    pub signature: String,
    pub body: Value,
}

impl Signed {
    pub fn sign<T: SignedManifest>(body: &T, key: &SigningKey) -> Result<Self, VerificationError> {
        Self::sign_in_domain(&T::DOMAIN, body, key)
    }

    pub fn sign_in_domain<T: Serialize>(
        domain: &Domain,
        body: &T,
        key: &SigningKey,
    ) -> Result<Self, VerificationError> {
        let value = serde_json::to_value(body).map_err(|_| VerificationError::MalformedBody)?;
        Self::sign_value(domain.0, &value, key)
    }

    /// Sign already-parsed JSON, for a body that arrived as text and must not be re-encoded first.
    pub fn sign_value(
        domain: &str,
        body: &Value,
        key: &SigningKey,
    ) -> Result<Self, VerificationError> {
        let message = signature_message(domain, body)?;
        let signature = key.0.sign(&message);
        Ok(Self {
            domain: domain.to_owned(),
            key_id: key.key_id().0,
            signature: hex(signature.to_bytes().as_slice()),
            body: body.clone(),
        })
    }

    /// `sha256:` over the canonical body. A registry column stores this so a later read can tell whether the
    /// JSON in the row still matches what was signed.
    pub fn body_digest(&self) -> Result<String, VerificationError> {
        Ok(canonical::digest(&self.body)?)
    }

    /// Verify the signature as of `at_ms` and return the body.
    ///
    /// The checks run cheapest-first: the curve arithmetic only happens once the domain tag, key ID, trust
    /// window and signature encoding are all sound. Every failure is its own variant, because "wrong key",
    /// "revoked key", "key not yet valid" and "somebody edited the bytes" are four different operator
    /// conversations.
    pub fn verify(&self, store: &TrustStore, at_ms: i64) -> Result<Value, VerificationError> {
        if !validate_domain(&self.domain) {
            return Err(VerificationError::MalformedDomain);
        }
        let key = store.trusted(self, at_ms)?;
        let message = signature_message(&self.domain, &self.body)?;
        let signature = unhex(&self.signature)
            .and_then(|bytes| <[u8; 64]>::try_from(bytes).ok())
            .map(|bytes| DalekSignature::from_bytes(&bytes))
            .ok_or(VerificationError::MalformedSignature)?;
        // `verify_strict` rejects a non-canonical public point and a malleated signature; `verify` accepts both.
        key.0
            .verify_strict(&message, &signature)
            .map_err(|_| VerificationError::BadSignature)?;
        Ok(self.body.clone())
    }

    /// Verify, then read the body as the type that declares this domain.
    pub fn verify_as<T: SignedManifest>(
        &self,
        store: &TrustStore,
        at_ms: i64,
    ) -> Result<T, VerificationError> {
        if self.domain != T::DOMAIN.0 {
            return Err(VerificationError::WrongDomain {
                expected: T::DOMAIN.0.to_owned(),
                found: self.domain.clone(),
            });
        }
        let body = self.verify(store, at_ms)?;
        serde_json::from_value(body).map_err(|_| VerificationError::MalformedBody)
    }
}

/// Why a manifest is not trusted. None of these are merged, because each means something different to an
/// operator reading the ops page.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VerificationError {
    #[error("the signature does not match these bytes")]
    BadSignature,
    #[error("key {key_id} is not in the trust store")]
    UnknownKey { key_id: String },
    #[error("key {key_id} was revoked at {revoked_at_ms} and is not trusted at {at_ms}")]
    RevokedKey {
        key_id: String,
        revoked_at_ms: i64,
        at_ms: i64,
    },
    #[error("key {key_id} is not valid at {at_ms} (valid from {valid_from_ms}, until {})",
        .valid_until_ms.map(|v| v.to_string()).unwrap_or_else(|| "no end".into()))]
    KeyOutsideValidity {
        key_id: String,
        valid_from_ms: i64,
        valid_until_ms: Option<i64>,
        at_ms: i64,
    },
    #[error("the manifest is in domain {found}, expected {expected}")]
    WrongDomain { expected: String, found: String },
    #[error("the signature is not 128 hex characters")]
    MalformedSignature,
    #[error("the public key is not 64 hex characters")]
    MalformedKey,
    #[error("the key id is not 64 lowercase hex characters")]
    MalformedKeyId,
    #[error("the domain tag is empty, over 64 bytes, or not printable ASCII")]
    MalformedDomain,
    #[error("the signed body does not match the manifest type it was read as")]
    MalformedBody,
    #[error(
        "a key with this id is already in the store, so adding it again would undo a revocation"
    )]
    DuplicateKey { key_id: String },
    #[error("the body cannot be canonically serialized: {0}")]
    Unrepresentable(#[from] canonical::CanonicalError),
    #[error("the signed body is longer than {limit} canonical bytes")]
    TooLarge { limit: usize },
}

/// One key the store knows, with the window in which it is trusted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedKey {
    pub key_id: KeyId,
    /// Hex public key, so the same shape round-trips into a text column.
    pub public_key: String,
    /// What the key is for, in the operator's words. Not used in any trust decision.
    pub label: String,
    /// Inclusive.
    pub valid_from_ms: i64,
    /// Exclusive. `None` means no scheduled end.
    pub valid_until_ms: Option<i64>,
    /// `Some` means untrusted at this instant and after.
    pub revoked_at_ms: Option<i64>,
    /// The key that superseded this one, recorded by [`TrustStore::rotate`]. Informational for whoever reads
    /// the store; it is not part of a trust decision.
    pub replaced_by: Option<KeyId>,
}

/// The public keys Tandem trusts for manifest signatures, with rotation and revocation.
///
/// In-memory only. Whether the durable copy is a table, a signed file or a KMS is the deployment's choice; the
/// point is that every verification goes through one place, so a revoked key cannot be honored by an alternate
/// code path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustStore {
    keys: BTreeMap<KeyId, TrustedKey>,
    current: Option<KeyId>,
}

impl TrustStore {
    pub fn empty() -> Self {
        Self::default()
    }

    /// From a serialized store, so a deployment can keep the trust list in one file or one row and load it.
    pub fn from_keys(
        keys: impl IntoIterator<Item = TrustedKey>,
    ) -> Result<Self, VerificationError> {
        let mut store = Self::empty();
        for key in keys {
            let public = VerifyingKey::from_hex(&key.public_key)?;
            let derived = public.key_id();
            if derived != key.key_id {
                return Err(VerificationError::MalformedKey);
            }
            if store.keys.contains_key(&key.key_id) {
                return Err(VerificationError::DuplicateKey {
                    key_id: key.key_id.to_string(),
                });
            }
            store.keys.insert(key.key_id.clone(), key);
        }
        Ok(store)
    }

    pub fn add(
        &mut self,
        key: &VerifyingKey,
        label: &str,
        valid_from_ms: i64,
        valid_until_ms: Option<i64>,
    ) -> Result<KeyId, VerificationError> {
        let key_id = key.key_id();
        if self.keys.contains_key(&key_id) {
            // Re-adding is refused, not merged: an overwrite would be a quiet way to undo a revocation.
            return Err(VerificationError::DuplicateKey {
                key_id: key_id.to_string(),
            });
        }
        if matches!(valid_until_ms, Some(end) if end <= valid_from_ms) {
            return Err(VerificationError::KeyOutsideValidity {
                key_id: key_id.to_string(),
                valid_from_ms,
                valid_until_ms,
                at_ms: valid_from_ms,
            });
        }
        self.keys.insert(
            key_id.clone(),
            TrustedKey {
                key_id: key_id.clone(),
                public_key: key.to_hex(),
                label: label.to_owned(),
                valid_from_ms,
                valid_until_ms,
                revoked_at_ms: None,
                replaced_by: None,
            },
        );
        Ok(key_id)
    }

    /// Close `old` at `at_ms` and admit `new` from `at_ms`. No instant is trusted under both keys, and a
    /// signature made under the old key keeps verifying for checks earlier than `at_ms`.
    pub fn rotate(
        &mut self,
        old: &KeyId,
        new: &VerifyingKey,
        label: &str,
        at_ms: i64,
    ) -> Result<KeyId, VerificationError> {
        let previous = self
            .keys
            .get_mut(old)
            .ok_or_else(|| VerificationError::UnknownKey {
                key_id: old.to_string(),
            })?;
        if previous.valid_until_ms.is_some() || previous.revoked_at_ms.is_some() {
            // Rotating away from an already-closed key would reopen or extend it.
            return Err(VerificationError::KeyOutsideValidity {
                key_id: old.to_string(),
                valid_from_ms: previous.valid_from_ms,
                valid_until_ms: previous.valid_until_ms,
                at_ms,
            });
        }
        previous.valid_until_ms = Some(at_ms);
        let key_id = self.add(new, label, at_ms, None)?;
        self.keys
            .get_mut(old)
            .expect("just read")
            .replaced_by
            .replace(key_id.clone());
        self.current = Some(key_id.clone());
        Ok(key_id)
    }

    /// Trust nothing from `key_id` at or after `at_ms`. Earlier checks still pass, which is the difference
    /// between retiring a key and reacting to a leak; for a leak, pass a time at or before the earliest
    /// signature to invalidate.
    pub fn revoke(&mut self, key_id: &KeyId, at_ms: i64) -> Result<(), VerificationError> {
        let key = self
            .keys
            .get_mut(key_id)
            .ok_or_else(|| VerificationError::UnknownKey {
                key_id: key_id.to_string(),
            })?;
        if let Some(already) = key.revoked_at_ms {
            // A second revoke could move an earlier revocation later. Refuse it instead.
            return Err(VerificationError::RevokedKey {
                key_id: key_id.to_string(),
                revoked_at_ms: already,
                at_ms,
            });
        }
        key.revoked_at_ms = Some(at_ms);
        if self.current.as_ref() == Some(key_id) {
            self.current = None;
        }
        Ok(())
    }

    pub fn set_current(&mut self, key_id: KeyId) -> Result<(), VerificationError> {
        if !self.keys.contains_key(&key_id) {
            return Err(VerificationError::UnknownKey {
                key_id: key_id.to_string(),
            });
        }
        self.current = Some(key_id);
        Ok(())
    }

    /// The key an operator should sign with now, if one has been named. `None` after a revocation or a
    /// rotation to an unknown key, which is the honest answer.
    pub fn current(&self) -> Option<&KeyId> {
        self.current.as_ref()
    }

    pub fn keys(&self) -> impl Iterator<Item = &TrustedKey> {
        self.keys.values()
    }

    pub fn get(&self, key_id: &KeyId) -> Option<&TrustedKey> {
        self.keys.get(key_id)
    }

    /// The key a signature is checked against, after its id, revocation and validity window are all sound.
    fn trusted(&self, signed: &Signed, at_ms: i64) -> Result<VerifyingKey, VerificationError> {
        let key_id: KeyId = signed
            .key_id
            .clone()
            .try_into()
            .map_err(|_| VerificationError::MalformedKeyId)?;
        let key = self
            .keys
            .get(&key_id)
            .ok_or_else(|| VerificationError::UnknownKey {
                key_id: key_id.to_string(),
            })?;
        // The row must describe the key it claims to, so a store cannot be edited to point one ID at another
        // public key.
        let public = VerifyingKey::from_hex(&key.public_key)?;
        if public.key_id() != key_id {
            return Err(VerificationError::MalformedKey);
        }

        if let Some(revoked_at) = key.revoked_at_ms {
            if at_ms >= revoked_at {
                return Err(VerificationError::RevokedKey {
                    key_id: key_id.to_string(),
                    revoked_at_ms: revoked_at,
                    at_ms,
                });
            }
        }
        if at_ms < key.valid_from_ms || key.valid_until_ms.is_some_and(|until| at_ms >= until) {
            return Err(VerificationError::KeyOutsideValidity {
                key_id: key_id.to_string(),
                valid_from_ms: key.valid_from_ms,
                valid_until_ms: key.valid_until_ms,
                at_ms,
            });
        }
        Ok(public)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    fn store_with(seed: u8) -> (TrustStore, SigningKey) {
        let signing = key(seed);
        let mut store = TrustStore::empty();
        store
            .add(&signing.verifying_key(), "test", 1000, None)
            .unwrap();
        (store, signing)
    }

    #[test]
    fn a_signed_manifest_verifies_and_is_bound_to_its_exact_bytes() {
        let (store, signing) = store_with(1);
        let body = json!({"artifact_digest": "sha256:aa", "policy_digest": "sha256:bb"});
        let signed = Signed::sign_value(Domain::RELEASE.0, &body, &signing).unwrap();
        assert_eq!(signed.verify(&store, 2000).unwrap(), body);
        assert_eq!(
            signed.body_digest().unwrap(),
            canonical::digest(&body).unwrap()
        );
        // Key id is the identity of the verifying key, not of the secret.
        assert_eq!(signed.key_id, signing.verifying_key().key_id().0);
        assert_eq!(signed.signature.len(), 128);
    }

    #[test]
    fn signing_input_is_domain_tag_plus_nul_plus_canonical_body() {
        let body = json!({"b": 1, "a": [1, 2]});
        let message = signature_message(Domain::RELEASE.0, &body).unwrap();
        let expected = [
            Domain::RELEASE.0.as_bytes(),
            &[0u8][..],
            canonical::to_string(&body).unwrap().as_bytes(),
        ]
        .concat();
        assert_eq!(message, expected);
    }

    #[test]
    fn a_tampered_manifest_fails_and_reordering_keys_does_not() {
        let (store, signing) = store_with(2);
        let body = json!({"z": 1, "a": {"n": 2, "m": 3}});
        let signed = Signed::sign_value(Domain::RELEASE.0, &body, &signing).unwrap();

        // The same manifest written in a different key order has one canonical form, so it still verifies.
        let reordered = json!({"a": {"m": 3, "n": 2}, "z": 1});
        let same = Signed::sign_value(Domain::RELEASE.0, &reordered, &signing).unwrap();
        assert_eq!(same.signature, signed.signature);
        assert_eq!(same.verify(&store, 2000).unwrap(), reordered);

        // One changed byte in the body is caught, even when the attacker re-canonicalizes.
        let mut tampered = signed.clone();
        tampered.body = json!({"z": 1, "a": {"n": 9, "m": 3}});
        assert_eq!(
            tampered.verify(&store, 2000),
            Err(VerificationError::BadSignature)
        );

        // So is an edit that keeps the JSON text the same length.
        let mut swapped = signed.clone();
        swapped.body = json!({"z": 2, "a": {"n": 2, "m": 3}});
        assert!(matches!(
            swapped.verify(&store, 2000),
            Err(VerificationError::BadSignature)
        ));
    }

    #[test]
    fn the_wrong_key_is_refused_and_named() {
        let (store, signing) = store_with(3);
        let attacker = key(4);
        let body = json!({"approved": true});
        let signed = Signed::sign_value(Domain::RELEASE.0, &body, &attacker).unwrap();
        assert_eq!(
            signed.verify(&store, 2000),
            Err(VerificationError::UnknownKey {
                key_id: attacker.key_id().to_string()
            })
        );
        // Relabelling a signature to a trusted key id does not help: the bytes still have to verify under it.
        let stolen = Signed {
            key_id: signing.key_id().0,
            ..signed.clone()
        };
        assert_eq!(
            stolen.verify(&store, 2000),
            Err(VerificationError::BadSignature)
        );
        // The same body under the trusted key does verify, so the refusal above is about the key and not the
        // shape of the envelope.
        assert!(
            Signed::sign_value(Domain::RELEASE.0, &body, &signing)
                .unwrap()
                .verify(&store, 2000)
                .is_ok()
        );
    }

    #[test]
    fn a_revoked_key_fails_from_the_revocation_instant_onward() {
        let (mut store, signing) = store_with(5);
        let body = json!({"release": "1.4.0"});
        let signed = Signed::sign_value(Domain::RELEASE.0, &body, &signing).unwrap();
        let id = signing.key_id();

        assert!(signed.verify(&store, 2000).is_ok());
        store.revoke(&id, 1500).unwrap();
        // Before the revocation instant the signature still stands; at and after it, nothing from this key.
        assert!(signed.verify(&store, 1499).is_ok());
        assert_eq!(
            signed.verify(&store, 1500),
            Err(VerificationError::RevokedKey {
                key_id: id.to_string(),
                revoked_at_ms: 1500,
                at_ms: 1500,
            })
        );
        assert!(matches!(
            signed.verify(&store, 9000),
            Err(VerificationError::RevokedKey { .. })
        ));
        // A revoked key is never offered as the current one.
        assert_eq!(store.current(), None);
    }

    #[test]
    fn a_rotated_key_stops_verifying_for_new_checks_and_keeps_its_history() {
        let (mut store, first) = store_with(6);
        let old_id = first.key_id();
        let body = json!({"release": "1.4.0"});
        let before = Signed::sign_value(Domain::RELEASE.0, &body, &first).unwrap();

        let second = key(7);
        let new_id = store
            .rotate(&old_id, &second.verifying_key(), "2026 rotation", 5000)
            .unwrap();
        assert_eq!(store.current(), Some(&new_id));
        assert_eq!(
            store.get(&old_id).unwrap().replaced_by.as_ref(),
            Some(&new_id)
        );
        assert_eq!(store.get(&old_id).unwrap().valid_until_ms, Some(5000));

        // The old key is closed from 5000 onward but its earlier signatures still verify.
        assert!(before.verify(&store, 4999).is_ok());
        assert!(matches!(
            before.verify(&store, 5000),
            Err(VerificationError::KeyOutsideValidity { .. })
        ));
        // The new key signs, and is not trusted before it existed.
        let after = Signed::sign_value(Domain::RELEASE.0, &body, &second).unwrap();
        assert!(after.verify(&store, 5000).is_ok());
        assert!(matches!(
            after.verify(&store, 4999),
            Err(VerificationError::KeyOutsideValidity { .. })
        ));
    }

    #[test]
    fn rotation_and_revocation_refuse_to_reopen_or_double_close() {
        let (mut store, first) = store_with(8);
        let old = first.key_id();
        store
            .rotate(&old, &key(9).verifying_key(), "next", 5000)
            .unwrap();
        // Rotating the already-closed key again would move its end time.
        assert!(matches!(
            store.rotate(&old, &key(10).verifying_key(), "again", 6000),
            Err(VerificationError::KeyOutsideValidity { .. })
        ));
        // Revoking twice could move an earlier revocation later.
        let second = key(9);
        store.revoke(&second.key_id(), 7000).unwrap();
        assert!(matches!(
            store.revoke(&second.key_id(), 9000),
            Err(VerificationError::RevokedKey {
                revoked_at_ms: 7000,
                ..
            })
        ));
        // Re-adding a revoked key must not clear the revocation.
        assert!(matches!(
            store.add(&second.verifying_key(), "re-added", 1, None),
            Err(VerificationError::DuplicateKey { .. })
        ));
        assert_eq!(
            store.get(&second.key_id()).unwrap().revoked_at_ms,
            Some(7000)
        );
        assert!(store.get(&KeyId("d".repeat(64))).is_none());
    }

    #[test]
    fn the_wrong_domain_is_refused_before_the_signature_is_checked() {
        let (store, signing) = store_with(11);
        let body = json!({"approved": true});
        let gate = Signed::sign_value(Domain::GATE_REPORT.0, &body, &signing).unwrap();
        // Same bytes, same key, wrong domain: not a release manifest.
        assert_eq!(
            gate.verify_as::<ReleaseStub>(&store, 2000),
            Err(VerificationError::WrongDomain {
                expected: Domain::RELEASE.0.to_owned(),
                found: Domain::GATE_REPORT.0.to_owned(),
            })
        );
        // Relabelling the domain without re-signing fails on the signature, not the tag.
        let relabelled = Signed {
            domain: Domain::RELEASE.0.to_owned(),
            ..gate.clone()
        };
        assert_eq!(
            relabelled.verify(&store, 2000),
            Err(VerificationError::BadSignature)
        );
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct ReleaseStub {
        approved: bool,
    }
    impl SignedManifest for ReleaseStub {
        const DOMAIN: Domain = Domain::RELEASE;
    }

    #[test]
    fn malformed_signature_key_id_and_domain_all_fail_explicitly() {
        let (store, signing) = store_with(12);
        let body = json!({"release": "1.4.0"});
        let signed = Signed::sign_value(Domain::RELEASE.0, &body, &signing).unwrap();

        let mut short = signed.clone();
        short.signature.truncate(127);
        assert_eq!(
            short.verify(&store, 2000),
            Err(VerificationError::MalformedSignature)
        );

        let mut uppercase = signed.clone();
        uppercase.signature = uppercase.signature.to_uppercase();
        // Case-insensitive hex is deliberate: it decodes to the same 64 bytes, so it cannot change what was
        // signed. A wrong signature is the next case, not a differently spelled right one.
        assert_eq!(uppercase.verify(&store, 2000), Ok(body.clone()));
        let mut mangled = signed.clone();
        mangled.signature.remove(0);
        mangled.signature.push('0');
        assert_eq!(
            mangled.verify(&store, 2000),
            Err(VerificationError::BadSignature)
        );

        let mut bad_id = signed.clone();
        bad_id.key_id = "nope".repeat(16);
        assert_eq!(
            bad_id.verify(&store, 2000),
            Err(VerificationError::MalformedKeyId)
        );

        let mut empty_id = signed.clone();
        empty_id.key_id = String::new();
        assert_eq!(
            empty_id.verify(&store, 2000),
            Err(VerificationError::MalformedKeyId)
        );

        let mut bad_domain = signed.clone();
        bad_domain.domain = String::new();
        assert_eq!(
            bad_domain.verify(&store, 2000),
            Err(VerificationError::MalformedDomain)
        );

        // A tag carrying the NUL separator would make the concatenation ambiguous.
        let mut nul = signed.clone();
        nul.domain = "tandem\0release".to_owned();
        assert_eq!(
            nul.verify(&store, 2000),
            Err(VerificationError::MalformedDomain)
        );
        assert!(Domain::new("aé").is_none());
        assert!(!validate_domain(&"x".repeat(65)));
        assert!(!validate_domain(""));
        assert!(!validate_domain("has nul\0inside"));

        // A body the canonical encoder refuses cannot be signed or verified.
        assert!(Signed::sign_value(Domain::RELEASE.0, &json!({"n": i64::MAX}), &signing).is_err());
    }

    #[test]
    fn an_untrusted_store_entry_cannot_point_an_id_at_another_key() {
        let signing = key(13);
        let stranger = key(14);
        let store = TrustStore {
            keys: [(
                signing.key_id(),
                TrustedKey {
                    key_id: signing.key_id(),
                    public_key: stranger.verifying_key().to_hex(),
                    label: "swapped".into(),
                    valid_from_ms: 0,
                    valid_until_ms: None,
                    revoked_at_ms: None,
                    replaced_by: None,
                },
            )]
            .into_iter()
            .collect(),
            current: None,
        };
        let signed = Signed::sign_value(Domain::RELEASE.0, &json!({"a": 1}), &signing).unwrap();
        assert_eq!(
            signed.verify(&store, 2000),
            Err(VerificationError::MalformedKey)
        );
        assert!(TrustStore::from_keys(store.keys.values().cloned()).is_err());
    }

    #[test]
    fn a_trust_store_round_trips_through_json() {
        let (mut store, first) = store_with(15);
        store
            .rotate(&first.key_id(), &key(16).verifying_key(), "rotation", 5000)
            .unwrap();
        let text = serde_json::to_value(store.keys().cloned().collect::<Vec<_>>()).unwrap();
        let keys: Vec<TrustedKey> = serde_json::from_value(text).unwrap();
        let rebuilt = TrustStore::from_keys(keys).unwrap();
        assert_eq!(rebuilt.keys().count(), 2);
        assert_eq!(
            rebuilt.get(&first.key_id()).unwrap().valid_until_ms,
            Some(5000)
        );
    }

    #[test]
    fn a_signed_manifest_type_carries_its_domain() {
        let (store, signing) = store_with(17);
        let manifest = ReleaseStub { approved: true };
        let signed = Signed::sign(&manifest, &signing).unwrap();
        assert_eq!(signed.domain, Domain::RELEASE.0);
        assert_eq!(
            signed.verify_as::<ReleaseStub>(&store, 2000).unwrap(),
            manifest
        );
        // A body that no longer fits the declared type fails after the signature is checked.
        let mut broken = signed.clone();
        broken.body = json!({"approved": "yes"});
        assert_eq!(
            broken.verify_as::<ReleaseStub>(&store, 2000),
            Err(VerificationError::BadSignature)
        );
    }

    #[test]
    fn a_secret_never_appears_in_debug_output() {
        let signing = key(18);
        let text = format!("{signing:?}");
        assert!(text.contains(&signing.key_id().to_string()[..8]));
        assert!(!text.contains("18181818"), "the seed leaked: {text}");
    }
}

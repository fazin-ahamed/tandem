// SPDX-License-Identifier: AGPL-3.0-only
//! Signing and append-only history for Tandem's release and evaluation manifests.
//!
//! Three pieces, each with a deliberately narrow claim attached:
//!
//! * [`canonical`] serializes a manifest the same way every time, so a digest means what it says.
//! * [`sign`] signs and verifies a manifest with Ed25519 over a domain-separated message, against a [`sign::TrustStore`]
//!   that knows about rotation and revocation.
//! * [`merkle`] appends entries to a hash tree so a retained checkpoint lets a third party check, later, that
//!   history was neither edited nor cut short.
//!
//! This crate is not a privacy boundary and not an attestation. A signature proves which key signed which bytes at
//! which time; it says nothing about whether the signed claim is true. See the module docs for each boundary.

pub mod canonical;
pub mod merkle;
pub mod sign;

pub use canonical::{CanonicalError, digest as canonical_digest};
pub use merkle::{Checkpoint, ConsistencyProof, InclusionProof, Log, LogHash, Verifier};
pub use sign::{Domain, KeyId, Signed, SigningKey, TrustStore, VerificationError, VerifyingKey};

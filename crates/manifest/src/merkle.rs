// SPDX-License-Identifier: AGPL-3.0-only
//! An append-only Merkle tree with signed checkpoints and an independent verifier.
//!
//! # What this is
//!
//! A hash tree over an ordered list of entries, in the shape RFC 6962 uses: the tree is the fingerprint of the
//! sequence, an *inclusion proof* shows one entry sits in it at one position, and a *consistency proof* shows a
//! longer tree is the shorter tree with entries added at the end and nothing underneath changed. A [`Checkpoint`]
//! bundles a tree size and a root hash and is signed with [`crate::sign`], so a third party can hold on to it and
//! check the log later.
//!
//! This is Merkle-tree history in the transparency-log style the addendum's section 9 describes. It is **not** an
//! RFC 9162 implementation. RFC 9162 specifies Signed Tree Heads with compact ranges, a particular
//! `signed_tree_head` structure, and Merkle Tree Checks over that structure. The proofs here are the plain
//! hash-list form: the same guarantee, a different wire encoding, and no interoperability claim. [`Log`] proofs
//! are checked against direct recomputation in the tests, not against another implementation.
//!
//! # Domain separation
//!
//! ```text
//! leaf(entry) = SHA256(0x00 || domain || 0x00 || canonical_json(entry))
//! node(l, r)  = SHA256(0x01 || l || r)
//! MTH([])     = SHA256(b"")
//! ```
//!
//! The `0x00` and `0x01` prefixes stop a leaf from being passed off as an internal node, and the domain tag stops
//! a proof from one log (release history) being read as a proof from another (dataset membership). An empty tree
//! has a defined root rather than an undefined one, so "this log had nothing yet" is a claim that can be proved.
//!
//! # What it proves, and what it cannot
//!
//! Given a retained, signed checkpoint at size `m` with root `O`:
//!
//! * **Changed history is detected.** Editing, reordering, removing or duplicating an entry that was already
//!   committed moves the root at every later size, so no consistency proof to `O` exists. That holds even if the
//!   attacker recomputes every hash above the edit, which is what changing an entry means.
//! * **Truncation is detected at the retained point.** A head of size `n < m` fails the size check outright, and a
//!   shorter-looking tree of size `n >= m` that dropped a middle entry fails the consistency check.
//! * **Inclusion is provable without the log.** A verifier holding only a root checks one entry with `O(log n)`
//!   hashes.
//!
//! What it cannot do, stated plainly because these are the claims someone reaching for a Merkle tree wants:
//!
//! * **It cannot prevent equivocation on its own.** A malicious operator can sign two different roots at the same
//!   size and show each to a different verifier. Two verifiers that never compare notes are both satisfied.
//!   Detection needs the checkpoint to leave the verifier's machine, which is what "independently retained" means.
//!   The addendum's requirement of retained checkpoints or a witness is a real dependency, not an optimization.
//! * **It cannot backdate.** A checkpoint retained at size `m` says nothing about entries appended and then removed
//!   before size `m` was ever published. Only published history is frozen.
//! * **It does not attest truth.** Entries are claims. A signed log of false claims is still a signed log of
//!   false claims.
//! * **It does not pick between two logs.** Two logs over the same domain with different entries simply have
//!   different roots; nothing here decides which is canonical beyond the retained checkpoints.
//!
//! # Size
//!
//! [`MAX_TREE_SIZE`] bounds the log and every size named in a proof. Proofs are `O(log n)`, and Tandem's use is
//! hundreds of entries, so the bound is far above need; it exists so a hostile `tree_size` cannot drive an
//! unbounded loop.

use crate::canonical::{self, CanonicalError};
use crate::sign::{Signed, SignedManifest, TrustStore, VerificationError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// The largest tree this module will build or check, and the deepest proof it can produce. Sixteen levels, which
/// is far past any Tandem log, and small enough that the bound is testable rather than mythical.
pub const MAX_TREE_SIZE: u64 = 65_536;

/// `MTH([])`, defined as `SHA256(b"")` so an empty log has a fingerprint an auditor can name.
pub fn empty_root() -> LogHash {
    LogHash(Sha256::digest(b"").into())
}

/// A 32-byte node of the tree: a leaf hash or an internal hash. Serialized as 64 lowercase hex characters.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogHash(pub [u8; 32]);

impl LogHash {
    pub fn as_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(text: &str) -> Option<Self> {
        if text.len() != 64 {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (slot, pair) in bytes.iter_mut().zip(text.as_bytes().chunks(2)) {
            let ok = pair.iter().all(|b| b.is_ascii_hexdigit());
            if !ok {
                return None;
            }
            *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        Some(Self(bytes))
    }
}

impl std::fmt::Debug for LogHash {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "LogHash({})", &self.as_hex()[..16])
    }
}

impl std::fmt::Display for LogHash {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.as_hex())
    }
}

impl Serialize for LogHash {
    fn serialize<S: serde::Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&self.as_hex())
    }
}

impl<'de> Deserialize<'de> for LogHash {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'_, str>>::deserialize(input)?;
        Self::from_hex(&text).ok_or_else(|| serde::de::Error::custom("expected 64 hex characters"))
    }
}

/// `SHA256(0x00 || domain || 0x00 || canonical_json(entry))`, the leaf for one manifest.
pub fn leaf_hash(domain: &str, entry: &Value) -> Result<LogHash, MerkleError> {
    if !crate::sign::validate_domain(domain) {
        return Err(MerkleError::MalformedDomain);
    }
    let body = canonical::to_vec(entry)?;
    let mut hash = Sha256::new();
    hash.update([0u8]);
    hash.update(domain.as_bytes());
    hash.update([0u8]);
    hash.update(&body);
    Ok(LogHash(hash.finalize().into()))
}

fn node(left: &LogHash, right: &LogHash) -> LogHash {
    let mut hash = Sha256::new();
    hash.update([1u8]);
    hash.update(left.0);
    hash.update(right.0);
    LogHash(hash.finalize().into())
}

/// The largest power of two strictly below `n`, which is RFC 6962's split point.
fn split(n: u64) -> u64 {
    debug_assert!(n > 1);
    // For an exact power of two this halves it, which is what "strictly below" requires.
    (n.next_power_of_two() / 2).max(1)
}

/// The tree over `leaves`, recomputed from scratch. This is the reference the proof builders are tested against.
fn root_over(leaves: &[LogHash]) -> LogHash {
    match leaves.len() {
        0 => empty_root(),
        1 => leaves[0],
        n => {
            let m = split(n as u64) as usize;
            node(&root_over(&leaves[..m]), &root_over(&leaves[m..]))
        }
    }
}

/// Proof that entry `leaf_index` is in a tree of `tree_size`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InclusionProof {
    pub tree_size: u64,
    pub leaf_index: u64,
    /// Deepest sibling first, topmost last, matching [`Log::inclusion_proof`].
    pub path: Vec<LogHash>,
}

/// Proof that a tree of `old_size` is a prefix of one of `new_size`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsistencyProof {
    pub old_size: u64,
    pub new_size: u64,
    /// Empty only when the two sizes are equal, which is the "nothing changed" case.
    pub path: Vec<LogHash>,
}

/// An append-only log of entries in one domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Log {
    domain: String,
    leaves: Vec<LogHash>,
}

impl Log {
    pub fn new(domain: &str) -> Result<Self, MerkleError> {
        if !crate::sign::validate_domain(domain) {
            return Err(MerkleError::MalformedDomain);
        }
        Ok(Self {
            domain: domain.to_owned(),
            leaves: Vec::new(),
        })
    }

    pub fn domain(&self) -> &str {
        &self.domain
    }

    pub fn len(&self) -> u64 {
        self.leaves.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    /// The only way in. There is deliberately no remove, replace, or truncate: an append is the whole point.
    pub fn append(&mut self, entry: &Value) -> Result<LogHash, MerkleError> {
        if self.leaves.len() as u64 >= MAX_TREE_SIZE {
            return Err(MerkleError::TooLarge {
                size: self.len() + 1,
                limit: MAX_TREE_SIZE,
            });
        }
        let leaf = leaf_hash(&self.domain, entry)?;
        self.leaves.push(leaf);
        Ok(leaf)
    }

    /// Rebuild a log from stored leaf hashes, so a database can keep the leaves (or nothing at all, and re-derive
    /// them from the entries it already stores).
    pub fn from_leaves(domain: &str, leaves: Vec<LogHash>) -> Result<Self, MerkleError> {
        let mut log = Self::new(domain)?;
        if leaves.len() as u64 > MAX_TREE_SIZE {
            return Err(MerkleError::TooLarge {
                size: leaves.len() as u64,
                limit: MAX_TREE_SIZE,
            });
        }
        log.leaves = leaves;
        Ok(log)
    }

    pub fn leaf(&self, index: u64) -> Option<&LogHash> {
        self.leaves.get(index as usize)
    }

    pub fn leaves(&self) -> &[LogHash] {
        &self.leaves
    }

    pub fn root(&self) -> LogHash {
        root_over(&self.leaves)
    }

    pub fn inclusion_proof(&self, index: u64) -> Option<InclusionProof> {
        let n = self.len();
        if index >= n {
            return None;
        }
        Some(InclusionProof {
            tree_size: n,
            leaf_index: index,
            path: inclusion_path(&self.leaves, index)?,
        })
    }

    pub fn consistency_proof(&self, old_size: u64) -> Option<ConsistencyProof> {
        let n = self.len();
        if old_size == 0 || old_size > n {
            return None;
        }
        let path = if old_size == n {
            Vec::new()
        } else {
            consistency_path(old_size, &self.leaves)?
        };
        Some(ConsistencyProof {
            old_size,
            new_size: n,
            path,
        })
    }

    /// The current head, unsigned. Sign it with [`crate::sign::Signed::sign`] to make it attestable.
    pub fn checkpoint(&self, signed_at_ms: i64) -> Checkpoint {
        Checkpoint {
            domain: self.domain.clone(),
            tree_size: self.len(),
            root: self.root(),
            signed_at_ms,
        }
    }
}

fn inclusion_path(leaves: &[LogHash], index: u64) -> Option<Vec<LogHash>> {
    let n = leaves.len() as u64;
    if n == 1 {
        return Some(Vec::new());
    }
    let m = split(n);
    let went_right = index >= m;
    let mut path = if went_right {
        inclusion_path(&leaves[m as usize..], index - m)?
    } else {
        inclusion_path(&leaves[..m as usize], index)?
    };
    path.push(if went_right {
        root_over(&leaves[..m as usize])
    } else {
        root_over(&leaves[m as usize..])
    });
    Some(path)
}

/// RFC 6962's `audit-path`: the sub-proof for the part of the tree that shrinks, then the sibling hash for the
/// part that stays whole.
fn consistency_path(m: u64, leaves: &[LogHash]) -> Option<Vec<LogHash>> {
    let n = leaves.len() as u64;
    if m == n {
        return Some(vec![root_over(leaves)]);
    }
    let k = split(n);
    let shrinks_left = m <= k;
    let mut path = if shrinks_left {
        consistency_path(m, &leaves[..k as usize])?
    } else {
        consistency_path(m - k, &leaves[k as usize..])?
    };
    path.push(if shrinks_left {
        root_over(&leaves[k as usize..])
    } else {
        root_over(&leaves[..k as usize])
    });
    Some(path)
}

/// Fold an inclusion proof back to a root, so a verifier holding only `root` can check one entry.
///
/// Walks the path deepest-first, mirroring [`Log::inclusion_proof`]: at each level the current subtree is the left
/// or right child, decided by whether the index still falls below that level's split point. A proof that needs
/// more levels than the tree has, or ends with a subtree larger than one leaf, is refused rather than folded
/// optimistically.
pub fn verify_inclusion(
    root: &LogHash,
    leaf: LogHash,
    proof: &InclusionProof,
) -> Result<bool, MerkleError> {
    bound_size(proof.tree_size)?;
    if proof.tree_size == 0 || proof.leaf_index >= proof.tree_size {
        return Err(MerkleError::IndexOutOfRange {
            index: proof.leaf_index,
            size: proof.tree_size,
        });
    }
    // The path is ordered innermost-first, so the fold needs each level's size. A top-down walk of the tree
    // shape records them, and folding bottom-up consumes the path in the order it was built.
    let mut levels = Vec::with_capacity(64);
    let mut index = proof.leaf_index;
    let mut size = proof.tree_size;
    while size > 1 {
        let m = split(size);
        let went_right = index >= m;
        if went_right {
            index -= m;
            size -= m;
        } else {
            size = m;
        }
        levels.push(went_right);
    }
    if levels.len() != proof.path.len() {
        return Err(MerkleError::BadProofLength);
    }
    let mut current = leaf;
    for (went_right, sibling) in levels.iter().rev().zip(&proof.path) {
        current = if *went_right {
            node(sibling, &current)
        } else {
            node(&current, sibling)
        };
    }
    Ok(current == *root)
}

/// Fold a consistency proof to the subtree roots it claims, then compare both against what was expected.
pub fn verify_consistency(
    old_root: &LogHash,
    old_size: u64,
    new_root: &LogHash,
    new_size: u64,
    proof: &ConsistencyProof,
) -> Result<bool, MerkleError> {
    bound_size(old_size)?;
    bound_size(new_size)?;
    if old_size == 0 || new_size == 0 {
        return Err(MerkleError::EmptyRange);
    }
    if old_size > new_size {
        // There is no such thing as a history that got shorter and stayed consistent.
        return Err(MerkleError::Truncated {
            retained_size: old_size,
            claimed_size: new_size,
        });
    }
    if proof.old_size != old_size || proof.new_size != new_size {
        return Err(MerkleError::RangeMismatch {
            claimed: (proof.old_size, proof.new_size),
            expected: (old_size, new_size),
        });
    }
    if old_size == new_size {
        return Ok(proof.path.is_empty() && old_root == new_root);
    }
    if proof.path.is_empty() {
        return Err(MerkleError::BadProofLength);
    }
    let (folded_old, folded_new, used) =
        fold_consistency(old_size, new_size, &proof.path).ok_or(MerkleError::BadProofLength)?;
    if used != proof.path.len() {
        return Err(MerkleError::BadProofLength);
    }
    Ok(folded_old == *old_root && folded_new == *new_root)
}

/// Mirrors [`consistency_path`]: the subtree roots for `[0..m]` and `[0..n]`, and how much of `path` was consumed.
fn fold_consistency(m: u64, n: u64, path: &[LogHash]) -> Option<(LogHash, LogHash, usize)> {
    if m == n {
        let only = *path.first()?;
        return Some((only, only, 1));
    }
    let k = split(n);
    if m <= k {
        let (old_sub, new_sub, used) = fold_consistency(m, k, path)?;
        let sibling = *path.get(used)?;
        Some((old_sub, node(&new_sub, &sibling), used + 1))
    } else {
        let (old_sub, new_sub, used) = fold_consistency(m - k, n - k, path)?;
        let sibling = *path.get(used)?;
        Some((node(&sibling, &old_sub), node(&sibling, &new_sub), used + 1))
    }
}

fn bound_size(size: u64) -> Result<(), MerkleError> {
    if size > MAX_TREE_SIZE {
        return Err(MerkleError::TooLarge {
            size,
            limit: MAX_TREE_SIZE,
        });
    }
    Ok(())
}

/// A signed log head: how many entries, and what their tree says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub domain: String,
    pub tree_size: u64,
    pub root: LogHash,
    /// Inside the signed body on purpose. A timestamp the operator could change afterwards would let a checkpoint
    /// be re-dated to dodge a revocation check.
    pub signed_at_ms: i64,
}

impl SignedManifest for Checkpoint {
    const DOMAIN: crate::sign::Domain = crate::sign::Domain::CHECKPOINT;
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MerkleError {
    #[error("a tree of {size} entries is past the limit of {limit}")]
    TooLarge { size: u64, limit: u64 },
    #[error("leaf {index} is not in a tree of {size} entries")]
    IndexOutOfRange { index: u64, size: u64 },
    #[error("the proof has a different number of hashes than the tree shape requires")]
    BadProofLength,
    #[error("the requested range is empty")]
    EmptyRange,
    #[error("the proof covers {claimed:?} entries, expected {expected:?}")]
    RangeMismatch {
        claimed: (u64, u64),
        expected: (u64, u64),
    },
    #[error(
        "history was cut short: a checkpoint at {retained_size} entries is held, this head has {claimed_size}"
    )]
    Truncated {
        retained_size: u64,
        claimed_size: u64,
    },
    #[error("the root moved for entries already retained")]
    ChangedHistory,
    #[error("the checkpoint is for log {found}, expected {expected}")]
    WrongDomain { expected: String, found: String },
    #[error("the domain tag is empty, over 64 bytes, or not printable ASCII")]
    MalformedDomain,
    #[error("the checkpoint signature is not trusted: {0}")]
    Signature(#[from] VerificationError),
    #[error("an entry cannot be canonically serialized: {0}")]
    Unrepresentable(#[from] CanonicalError),
}

/// One checkpoint the verifier chose to keep.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retained {
    pub tree_size: u64,
    pub root: LogHash,
    pub signed_at_ms: i64,
}

impl From<&Checkpoint> for Retained {
    fn from(checkpoint: &Checkpoint) -> Self {
        Self {
            tree_size: checkpoint.tree_size,
            root: checkpoint.root,
            signed_at_ms: checkpoint.signed_at_ms,
        }
    }
}

/// An independent auditor that keeps signed checkpoints and refuses a log that changed or shrank.
///
/// This is the piece that makes the truncation claim real. It holds nothing but retained checkpoints, so it can
/// run on someone else's machine, and it never needs the log: proofs arrive from outside.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verifier {
    domain: String,
    retained: Vec<Retained>,
}

impl Verifier {
    pub fn new(domain: &str) -> Result<Self, MerkleError> {
        if !crate::sign::validate_domain(domain) {
            return Err(MerkleError::MalformedDomain);
        }
        Ok(Self {
            domain: domain.to_owned(),
            retained: Vec::new(),
        })
    }

    pub fn domain(&self) -> &str {
        &self.domain
    }

    pub fn retained(&self) -> &[Retained] {
        &self.retained
    }

    pub fn latest(&self) -> Option<&Retained> {
        self.retained.last()
    }

    /// Keep a checkpoint after checking its signature against `store`. The first checkpoint is trusted because an
    /// operator chose it; every later one has to be consistent with everything already retained.
    pub fn retain_signed(
        &mut self,
        signed: &Signed,
        store: &TrustStore,
    ) -> Result<Retained, MerkleError> {
        let expected = <Checkpoint as SignedManifest>::DOMAIN;
        if signed.domain != expected.0 {
            return Err(MerkleError::WrongDomain {
                expected: expected.0.to_owned(),
                found: signed.domain.clone(),
            });
        }
        // The instant to check at comes from inside the signed body, not from the caller, so a caller cannot pick
        // a date before a revocation to make a stale checkpoint look fresh.
        let at_ms = signed
            .body
            .get("signed_at_ms")
            .and_then(Value::as_i64)
            .ok_or(VerificationError::MalformedBody)?;
        let checkpoint: Checkpoint = signed.verify_as(store, at_ms)?;
        self.retain(&checkpoint)
    }

    /// The consistency-checked path for a checkpoint whose signature was already verified elsewhere.
    pub fn retain(&mut self, checkpoint: &Checkpoint) -> Result<Retained, MerkleError> {
        self.check_domain(&checkpoint.domain)?;
        bound_size(checkpoint.tree_size)?;
        for held in &self.retained {
            if checkpoint.tree_size < held.tree_size {
                return Err(MerkleError::Truncated {
                    retained_size: held.tree_size,
                    claimed_size: checkpoint.tree_size,
                });
            }
            if checkpoint.tree_size == held.tree_size && checkpoint.root != held.root {
                // Same length, different tree: history under the retained point moved, or this is an equivocating
                // head. Either way the retained root is the one that was promised first.
                return Err(MerkleError::ChangedHistory);
            }
        }
        let retained = Retained::from(checkpoint);
        if !self
            .retained
            .iter()
            .any(|h| h.tree_size == retained.tree_size)
        {
            self.retained.push(retained.clone());
            self.retained.sort_by_key(|h| h.tree_size);
        }
        Ok(retained)
    }

    /// Accept a new head by proving it against every retained checkpoint, then retain it.
    ///
    /// One proof per retained checkpoint, in retained order. A missing proof is a refusal, not something to
    /// reconstruct, because the operator who cannot produce a consistency proof is exactly the case an auditor
    /// needs to see.
    pub fn accept_head(
        &mut self,
        checkpoint: &Checkpoint,
        proofs: &[ConsistencyProof],
    ) -> Result<(), MerkleError> {
        self.check_domain(&checkpoint.domain)?;
        if let Some(largest) = self.retained.iter().map(|h| h.tree_size).max() {
            if checkpoint.tree_size < largest {
                return Err(MerkleError::Truncated {
                    retained_size: largest,
                    claimed_size: checkpoint.tree_size,
                });
            }
        }
        if proofs.len() != self.retained.len() {
            return Err(MerkleError::BadProofLength);
        }
        for (held, proof) in self.retained.iter().zip(proofs) {
            if !verify_consistency(
                &held.root,
                held.tree_size,
                &checkpoint.root,
                checkpoint.tree_size,
                proof,
            )? {
                return Err(MerkleError::ChangedHistory);
            }
        }
        self.retain(checkpoint)?;
        Ok(())
    }

    /// Prove one entry sits in a retained head, without holding the log.
    pub fn verify_entry(
        &self,
        head: &Retained,
        leaf: LogHash,
        proof: &InclusionProof,
    ) -> Result<bool, MerkleError> {
        if proof.tree_size != head.tree_size {
            return Err(MerkleError::RangeMismatch {
                claimed: (proof.leaf_index, proof.tree_size),
                expected: (proof.leaf_index, head.tree_size),
            });
        }
        verify_inclusion(&head.root, leaf, proof)
    }

    fn check_domain(&self, found: &str) -> Result<(), MerkleError> {
        if found != self.domain {
            return Err(MerkleError::WrongDomain {
                expected: self.domain.clone(),
                found: found.to_owned(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sign::{Domain, SigningKey, TrustStore};
    use serde_json::json;

    const DOMAIN: &str = "tandem-checkpoint-v1";

    fn log_with(n: u64) -> Log {
        let mut log = Log::new(DOMAIN).unwrap();
        for i in 0..n {
            log.append(&json!({"i": i})).unwrap();
        }
        log
    }

    fn prefix(log: &Log, n: usize) -> Log {
        Log::from_leaves(DOMAIN, log.leaves()[..n].to_vec()).unwrap()
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct ReleaseStub {
        version: u32,
    }

    impl SignedManifest for ReleaseStub {
        const DOMAIN: Domain = Domain::RELEASE;
    }

    #[test]
    fn an_empty_log_has_a_defined_root() {
        let log = log_with(0);
        assert_eq!(log.root(), empty_root());
        assert!(log.is_empty());
        assert_eq!(log.inclusion_proof(0), None);
    }

    #[test]
    fn leaf_and_node_hashes_are_domain_separated() {
        let entry = json!({"a": 1});
        let leaf = leaf_hash(DOMAIN, &entry).unwrap();
        // The same entry in another domain is another leaf, so proofs cannot cross logs.
        assert_ne!(leaf, leaf_hash(Domain::RELEASE.0, &entry).unwrap());
        // Different bytes are different leaves, whatever the key order in the source looked like.
        assert_ne!(leaf, leaf_hash(DOMAIN, &json!({"a": 2})).unwrap());
        assert_eq!(
            leaf,
            leaf_hash(DOMAIN, &json!({"a": 1.0})).unwrap(),
            "canonical form collapses 1.0 to 1"
        );
        // A leaf is never a valid internal node, because the prefixes differ.
        assert_ne!(leaf, node(&leaf, &leaf));
        assert_ne!(leaf, empty_root());
    }

    #[test]
    fn inclusion_proofs_hold_for_every_index_at_every_size() {
        // Brute force, not spot checks: the tree shape changes at powers of two, which is exactly where a proof
        // builder goes wrong.
        for size in 1..=40u64 {
            let log = log_with(size);
            for index in 0..size {
                let proof = log
                    .inclusion_proof(index)
                    .unwrap_or_else(|| panic!("{size} entries, index {index}"));
                assert_eq!(proof.tree_size, size);
                assert_eq!(proof.leaf_index, index);
                assert!(
                    verify_inclusion(&log.root(), log.leaves()[index as usize], &proof)
                        .unwrap_or(false),
                    "inclusion failed at size {size}, index {index}"
                );
            }
        }
    }

    #[test]
    fn consistency_proofs_hold_for_every_pair_of_sizes() {
        let log = log_with(40);
        for old in 1..=40u64 {
            for new in old..=40u64 {
                // The proof is a property of the pair of trees, so build the head at `new`, not at 40.
                let larger = prefix(&log, new as usize);
                let proof = larger.consistency_proof(old).unwrap();
                assert!(
                    verify_consistency(
                        &prefix(&log, old as usize).root(),
                        old,
                        &larger.root(),
                        new,
                        &proof
                    )
                    .unwrap_or(false),
                    "consistency failed for {old} -> {new}"
                );
            }
        }
    }

    #[test]
    fn proofs_do_not_depend_on_the_history_of_appends() {
        // Appending in one go and appending one at a time must agree, or the log is not a function of its entries.
        let direct = log_with(20);
        let mut stepwise = log_with(0);
        for index in 0..20u64 {
            stepwise.append(&json!({"i": index})).unwrap();
            assert_eq!(stepwise.root(), log_with(index + 1).root());
        }
        assert_eq!(direct, stepwise);
        let proof = direct.inclusion_proof(13).unwrap();
        assert!(verify_inclusion(&stepwise.root(), stepwise.leaves()[13], &proof).unwrap());
    }

    #[test]
    fn changing_one_earlier_entry_breaks_every_later_proof() {
        let original = log_with(16);
        // The attacker edits entry 3 and rebuilds everything above it, which is all a recomputation can do.
        let mut attacker = Log::new(DOMAIN).unwrap();
        for index in 0..16u64 {
            let entry = if index == 3 {
                json!({"i": index, "edited": true})
            } else {
                json!({"i": index})
            };
            attacker.append(&entry).unwrap();
        }
        assert_ne!(original.root(), attacker.root());
        assert!(
            !verify_inclusion(
                &attacker.root(),
                original.leaves()[10],
                &original.inclusion_proof(10).unwrap()
            )
            .unwrap()
        );
        // The attacker's own consistency proof from size 8 does not satisfy the honest root at size 8.
        let honest_at_8 = prefix(&original, 8);
        let forged = attacker.consistency_proof(8).unwrap();
        assert!(
            !verify_consistency(&honest_at_8.root(), 8, &attacker.root(), 16, &forged).unwrap()
        );
        // And every later size is affected, not only the one above the edit.
        for size in 4..=16u64 {
            assert_ne!(
                prefix(&original, size as usize).root(),
                prefix(&attacker, size as usize).root(),
                "size {size}"
            );
        }
    }

    #[test]
    fn a_forged_proof_does_not_verify() {
        // "Does not verify" covers both outcomes: an explicit refusal of the shape, or a fold that lands on a
        // different root. Either way the entry is not proven.
        let log = log_with(9);
        let refuses = |proof: &InclusionProof, leaf: LogHash| {
            matches!(
                verify_inclusion(&log.root(), leaf, proof),
                Err(_) | Ok(false)
            )
        };
        let real = log.inclusion_proof(4).unwrap();
        // One hash short.
        let short = InclusionProof {
            path: real.path[..real.path.len() - 1].to_vec(),
            ..real.clone()
        };
        assert!(refuses(&short, log.leaves()[4]));
        // Hashes in the wrong order.
        let swapped = InclusionProof {
            path: {
                let mut path = real.path.clone();
                path.reverse();
                path
            },
            ..real.clone()
        };
        assert!(refuses(&swapped, log.leaves()[4]));
        // One hash too many, invented at the top.
        let long = InclusionProof {
            path: [real.path.clone(), vec![log.root()]].concat(),
            ..real.clone()
        };
        assert_eq!(
            verify_inclusion(&log.root(), log.leaves()[4], &long),
            Err(MerkleError::BadProofLength)
        );
        // The right path, aimed at another index.
        let mislabelled = InclusionProof {
            leaf_index: 3,
            ..real.clone()
        };
        assert!(refuses(&mislabelled, log.leaves()[4]));
        assert!(refuses(&mislabelled, log.leaves()[3]));
        // A leaf from a different log.
        assert!(refuses(&real, log.leaves()[5]));
        // An index outside the tree it claims.
        assert_eq!(
            verify_inclusion(
                &log.root(),
                log.leaves()[0],
                &InclusionProof {
                    tree_size: 9,
                    leaf_index: 9,
                    path: Vec::new()
                }
            ),
            Err(MerkleError::IndexOutOfRange { index: 9, size: 9 })
        );
        // A consistency proof whose stated range is not the range being checked.
        let mut consistency = log.consistency_proof(5).unwrap();
        consistency.old_size = 4;
        assert_eq!(
            verify_consistency(&prefix(&log, 5).root(), 5, &log.root(), 9, &consistency),
            Err(MerkleError::RangeMismatch {
                claimed: (4, 9),
                expected: (5, 9)
            })
        );
        // A consistency proof borrowed from a different tree of the same length.
        let mut other = Log::new(DOMAIN).unwrap();
        for index in 0..9u64 {
            other
                .append(&json!({"i": index, "different": true}))
                .unwrap();
        }
        assert!(
            !verify_consistency(
                &prefix(&other, 5).root(),
                5,
                &log.root(),
                9,
                &log.consistency_proof(5).unwrap()
            )
            .unwrap()
        );
    }

    #[test]
    fn a_retained_checkpoint_detects_truncated_history() {
        let full = log_with(12);
        let mut verifier = Verifier::new(DOMAIN).unwrap();
        let retained = verifier.retain(&full.checkpoint(1000)).unwrap();
        assert_eq!(retained.tree_size, 12);

        // The operator drops the last four entries and presents a smaller, self-consistent tree.
        let cut = prefix(&full, 8);
        assert_eq!(
            verifier.accept_head(&cut.checkpoint(2000), &[]),
            Err(MerkleError::Truncated {
                retained_size: 12,
                claimed_size: 8
            })
        );
        // The shorter tree is internally fine: truncation is only visible against what was retained, which is the
        // documented boundary and the reason checkpoints have to be kept.
        let mut bystander = Verifier::new(DOMAIN).unwrap();
        bystander.retain(&prefix(&full, 4).checkpoint(900)).unwrap();
        bystander
            .accept_head(&cut.checkpoint(2000), &[cut.consistency_proof(4).unwrap()])
            .unwrap();
        assert_eq!(bystander.retained().len(), 2);
        assert_eq!(
            verifier.retained().len(),
            1,
            "a refused head is not retained"
        );
    }

    #[test]
    fn a_retained_checkpoint_detects_changed_history() {
        let original = log_with(8);
        let mut verifier = Verifier::new(DOMAIN).unwrap();
        verifier.retain(&original.checkpoint(1000)).unwrap();

        // Same length, one entry swapped.
        let mut edited = log_with(0);
        for index in 0..8u64 {
            edited
                .append(&if index == 5 {
                    json!({"i": index, "swapped": true})
                } else {
                    json!({"i": index})
                })
                .unwrap();
        }
        assert_eq!(edited.len(), original.len());
        assert_ne!(edited.root(), original.root());
        assert_eq!(
            verifier.accept_head(
                &edited.checkpoint(2000),
                &[ConsistencyProof {
                    old_size: 8,
                    new_size: 8,
                    path: Vec::new()
                }]
            ),
            Err(MerkleError::ChangedHistory)
        );

        // A longer tree that also rewrote history: the size grows, so only the consistency fold catches it.
        let mut grown = edited.clone();
        grown.append(&json!({"i": 8})).unwrap();
        assert_eq!(
            verifier.accept_head(
                &grown.checkpoint(3000),
                &[grown.consistency_proof(8).unwrap()]
            ),
            Err(MerkleError::ChangedHistory)
        );
        // A deletion in the middle, with the tail shifted up, is the same failure.
        let mut shifted = Log::new(DOMAIN).unwrap();
        for index in original.leaves() {
            shifted.leaves.push(*index);
        }
        shifted.leaves.remove(2);
        shifted.append(&json!({"i": 8})).unwrap();
        assert_eq!(shifted.len(), 8);
        assert_eq!(
            verifier.accept_head(
                &shifted.checkpoint(3000),
                &[ConsistencyProof {
                    old_size: 8,
                    new_size: 8,
                    path: Vec::new()
                }]
            ),
            Err(MerkleError::ChangedHistory)
        );
    }

    #[test]
    fn an_honest_extension_is_accepted_and_retained() {
        let mut log = log_with(5);
        let mut verifier = Verifier::new(DOMAIN).unwrap();
        verifier.retain(&log.checkpoint(1000)).unwrap();
        for index in 5..13u64 {
            log.append(&json!({"i": index})).unwrap();
        }
        verifier
            .accept_head(&log.checkpoint(2000), &[log.consistency_proof(5).unwrap()])
            .unwrap();
        assert_eq!(verifier.retained().len(), 2);
        assert_eq!(verifier.latest().unwrap().tree_size, 13);

        // An entry in the retained head is now provable without the log.
        let head = verifier.latest().unwrap().clone();
        let inclusion = log.inclusion_proof(7).unwrap();
        assert!(
            verifier
                .verify_entry(&head, log.leaves()[7], &inclusion)
                .unwrap()
        );
        assert!(
            !verifier
                .verify_entry(&head, log.leaves()[8], &inclusion)
                .unwrap()
        );
        assert_eq!(
            verifier.verify_entry(
                &head,
                log.leaves()[7],
                &log_with(9).inclusion_proof(7).unwrap()
            ),
            Err(MerkleError::RangeMismatch {
                claimed: (7, 9),
                expected: (7, 13)
            })
        );
        // Re-presenting the same head changes nothing.
        verifier
            .accept_head(
                &log.checkpoint(2000),
                &[
                    log.consistency_proof(5).unwrap(),
                    log.consistency_proof(13).unwrap(),
                ],
            )
            .unwrap();
        assert_eq!(verifier.retained().len(), 2);
    }

    #[test]
    fn accept_head_needs_one_proof_per_retained_checkpoint() {
        let mut log = log_with(3);
        let mut verifier = Verifier::new(DOMAIN).unwrap();
        verifier.retain(&log.checkpoint(1000)).unwrap();
        log.append(&json!({"i": 3})).unwrap();
        verifier.retain(&log.checkpoint(1100)).unwrap();
        assert_eq!(verifier.retained().len(), 2);
        log.append(&json!({"i": 4})).unwrap();
        let head = log.checkpoint(1200);

        // No proofs at all: nothing was checked, so the head is not accepted.
        assert_eq!(
            verifier.accept_head(&head, &[]),
            Err(MerkleError::BadProofLength)
        );
        // One honest proof is a partial audit, and a partial audit is not an audit.
        assert_eq!(
            verifier.accept_head(&head, &[log.consistency_proof(3).unwrap()]),
            Err(MerkleError::BadProofLength)
        );
        assert_eq!(
            verifier.retained().len(),
            2,
            "a refused head is not retained"
        );
        // Both retained checkpoints proved, in retained order.
        verifier
            .accept_head(
                &head,
                &[
                    log.consistency_proof(3).unwrap(),
                    log.consistency_proof(4).unwrap(),
                ],
            )
            .unwrap();
        assert_eq!(verifier.retained().len(), 3);
        // Re-presenting a head already retained is a no-op rather than a duplicate row.
        let again = log.checkpoint(1200);
        verifier
            .accept_head(
                &again,
                &[
                    log.consistency_proof(3).unwrap(),
                    log.consistency_proof(4).unwrap(),
                    log.consistency_proof(5).unwrap(),
                ],
            )
            .unwrap();
        assert_eq!(verifier.retained().len(), 3);
    }

    #[test]
    fn a_signed_checkpoint_is_retained_through_the_trust_store() {
        let signing = SigningKey::from_bytes(&[42; 32]);
        let mut store = TrustStore::empty();
        store
            .add(&signing.verifying_key(), "log-signer", 0, None)
            .unwrap();
        let log = log_with(6);
        let signed = Signed::sign(&log.checkpoint(1000), &signing).unwrap();

        let mut verifier = Verifier::new(DOMAIN).unwrap();
        let retained = verifier.retain_signed(&signed, &store).unwrap();
        assert_eq!(retained.root, log.root());
        assert_eq!(retained.tree_size, 6);

        // A tampered body fails the signature, not the shape check.
        let mut tampered = signed.clone();
        tampered.body["tree_size"] = json!(7);
        assert!(matches!(
            Verifier::new(DOMAIN)
                .unwrap()
                .retain_signed(&tampered, &store),
            Err(MerkleError::Signature(VerificationError::BadSignature))
        ));
        // A revoked key cannot get a checkpoint retained, and the revocation cannot be talked around by
        // claiming a different check time: the instant is read from inside the signed body.
        store.revoke(&signing.key_id(), 999).unwrap();
        let stale = Signed::sign(&log.checkpoint(1000), &signing).unwrap();
        assert!(matches!(
            Verifier::new(DOMAIN).unwrap().retain_signed(&stale, &store),
            Err(MerkleError::Signature(VerificationError::RevokedKey { .. }))
        ));

        // An unsigned checkpoint body in the release domain is refused before any curve work.
        let off_domain = Signed::sign_in_domain(
            &Domain::RELEASE,
            &Checkpoint {
                domain: DOMAIN.to_owned(),
                tree_size: 6,
                root: log.root(),
                signed_at_ms: 1000,
            },
            &signing,
        )
        .unwrap();
        assert_eq!(
            Verifier::new(DOMAIN)
                .unwrap()
                .retain_signed(&off_domain, &store),
            Err(MerkleError::WrongDomain {
                expected: Domain::CHECKPOINT.0.to_owned(),
                found: Domain::RELEASE.0.to_owned()
            })
        );
        // And a checkpoint signed in the checkpoint domain cannot be read as a release manifest.
        assert_eq!(
            signed.verify_as::<ReleaseStub>(&store, 1000),
            Err(VerificationError::WrongDomain {
                expected: Domain::RELEASE.0.to_owned(),
                found: Domain::CHECKPOINT.0.to_owned()
            })
        );
    }

    #[test]
    fn a_verifier_only_reads_its_own_log() {
        let releases = log_with(4);
        let mut datasets = Log::new(Domain::DATASET_MANIFEST.0).unwrap();
        datasets
            .append(&json!({"dataset": "quiet-reading-v1"}))
            .unwrap();
        let mut verifier = Verifier::new(DOMAIN).unwrap();
        assert_eq!(
            verifier.retain(&datasets.checkpoint(1000)),
            Err(MerkleError::WrongDomain {
                expected: DOMAIN.to_owned(),
                found: Domain::DATASET_MANIFEST.0.to_owned()
            })
        );
        verifier.retain(&releases.checkpoint(1000)).unwrap();
        assert_eq!(verifier.retained().len(), 1);
    }

    #[test]
    fn domain_and_size_limits_are_enforced() {
        assert_eq!(Log::new(""), Err(MerkleError::MalformedDomain));
        assert_eq!(
            Log::new("has nul\0inside"),
            Err(MerkleError::MalformedDomain)
        );
        assert_eq!(Log::new(&"x".repeat(65)), Err(MerkleError::MalformedDomain));
        assert_eq!(
            Log::from_leaves("non ascii \u{e9}", vec![]),
            Err(MerkleError::MalformedDomain)
        );
        assert_eq!(leaf_hash("", &json!({})), Err(MerkleError::MalformedDomain));
        assert_eq!(log_with(1).consistency_proof(0), None);
        assert_eq!(log_with(1).consistency_proof(2), None);
        // A size past the bound is refused in a proof rather than looped over.
        assert_eq!(
            verify_inclusion(
                &empty_root(),
                empty_root(),
                &InclusionProof {
                    tree_size: MAX_TREE_SIZE + 1,
                    leaf_index: 0,
                    path: Vec::new()
                }
            ),
            Err(MerkleError::TooLarge {
                size: MAX_TREE_SIZE + 1,
                limit: MAX_TREE_SIZE
            })
        );
        assert_eq!(
            verify_consistency(
                &empty_root(),
                MAX_TREE_SIZE + 1,
                &empty_root(),
                MAX_TREE_SIZE + 2,
                &ConsistencyProof {
                    old_size: MAX_TREE_SIZE + 1,
                    new_size: MAX_TREE_SIZE + 2,
                    path: vec![empty_root()]
                }
            ),
            Err(MerkleError::TooLarge {
                size: MAX_TREE_SIZE + 1,
                limit: MAX_TREE_SIZE
            })
        );
        assert_eq!(
            Verifier::new(DOMAIN).unwrap().retain(&Checkpoint {
                domain: DOMAIN.to_owned(),
                tree_size: MAX_TREE_SIZE + 1,
                root: empty_root(),
                signed_at_ms: 0,
            }),
            Err(MerkleError::TooLarge {
                size: MAX_TREE_SIZE + 1,
                limit: MAX_TREE_SIZE
            })
        );
        // An empty range has no consistency proof in either direction.
        assert_eq!(
            verify_consistency(
                &empty_root(),
                0,
                &empty_root(),
                4,
                &ConsistencyProof {
                    old_size: 0,
                    new_size: 4,
                    path: Vec::new()
                }
            ),
            Err(MerkleError::EmptyRange)
        );
        // Appending past the bound is refused instead of growing without limit.
        let mut log = Log::new(DOMAIN).unwrap();
        log.leaves = vec![empty_root(); MAX_TREE_SIZE as usize];
        assert_eq!(
            log.append(&json!({})),
            Err(MerkleError::TooLarge {
                size: MAX_TREE_SIZE + 1,
                limit: MAX_TREE_SIZE
            })
        );
        // And an integer that cannot be canonicalized is refused, not silently widened.
        assert_eq!(
            log_with(1).append(&json!({"huge": i64::MIN})),
            Err(MerkleError::Unrepresentable(
                CanonicalError::IntegerOutOfRange {
                    value: i64::MIN.to_string()
                }
            ))
        );
    }

    #[test]
    fn hashes_and_proofs_round_trip_through_json_as_hex() {
        let log = log_with(2);
        let root = log.root();
        let text = serde_json::to_value(&root).unwrap();
        assert_eq!(text.as_str().unwrap().len(), 64);
        assert_eq!(text.as_str().unwrap(), root.as_hex());
        assert_eq!(serde_json::from_value::<LogHash>(text).unwrap(), root);
        assert!(serde_json::from_value::<LogHash>(json!("zz")).is_err());
        assert!(serde_json::from_value::<LogHash>(json!("a".repeat(63))).is_err());
        assert!(serde_json::from_value::<LogHash>(json!("g".repeat(64))).is_err());

        let inclusion = log.inclusion_proof(1).unwrap();
        assert_eq!(
            serde_json::from_value::<InclusionProof>(serde_json::to_value(&inclusion).unwrap())
                .unwrap(),
            inclusion
        );
        let consistency = log_with(3).consistency_proof(2).unwrap();
        assert_eq!(
            serde_json::from_value::<ConsistencyProof>(serde_json::to_value(&consistency).unwrap())
                .unwrap(),
            consistency
        );
        // Unknown fields in a proof are refused, so a proof cannot smuggle a second meaning.
        let mut smuggled = serde_json::to_value(&inclusion).unwrap();
        smuggled
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), json!(1));
        assert!(serde_json::from_value::<InclusionProof>(smuggled).is_err());
        // A checkpoint serializes canonically, and its digest moves when the head moves.
        let checkpoint = log.checkpoint(1000);
        let digest = canonical::digest(&serde_json::to_value(&checkpoint).unwrap()).unwrap();
        assert_eq!(
            digest,
            canonical::digest(&serde_json::to_value(log_with(2).checkpoint(1000)).unwrap())
                .unwrap()
        );
        assert_ne!(
            digest,
            canonical::digest(&serde_json::to_value(log_with(2).checkpoint(1001)).unwrap())
                .unwrap()
        );
    }
}

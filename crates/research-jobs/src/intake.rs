// SPDX-License-Identifier: AGPL-3.0-only

//! Artifact intake: what an incoming bundle may contain, checked before a byte of it is written anywhere.
//!
//! This is a listing validator, not an unpacker. Nothing here opens an archive; the caller hands over the
//! entries a container describes, and this module decides whether unpacking those entries could ever be
//! safe. `runner::load` is the second wall, the one that reads a single file and refuses anything that is
//! not a regular file; it cannot see what a container would have created.
//!
//! The refusals (M67):
//!
//! * a path that escapes the destination (`../`, an absolute path, a drive or scheme prefix, an empty or
//!   dot component, a backslash, a control byte, or anything that is not plain ASCII);
//! * a path that collides with another entry, either by name or by landing inside a file that is also
//!   listed;
//! * an entry that is not a file or a directory: links of any kind, device nodes, fifos and sockets;
//! * declared sizes past the member, total or entry-count budget;
//! * a compression ratio past the budget, which is what a zip bomb looks like from outside the archive.

use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// One entry as its container's listing describes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub kind: Kind,
    /// Bytes the entry expands to.
    pub size: u64,
    /// Bytes the entry occupies in the container. The ratio between the two is the bomb signal.
    pub stored_size: u64,
    /// Set by a link entry. Any value here is a refusal, whichever kind claims it.
    pub link_target: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    File,
    Directory,
    SymLink,
    HardLink,
    CharacterDevice,
    BlockDevice,
    Fifo,
    Socket,
}

impl Kind {
    /// The only kinds an artifact may be made of. Everything else is either a pointer into the host
    /// filesystem or a device the unpacker would create with root's privileges.
    pub fn is_content(self) -> bool {
        matches!(self, Self::File | Self::Directory)
    }
}

/// What the intake is willing to write. The ceilings match `runner::MAX_ARTIFACT_BYTES`, so the two walls
/// disagree about nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub max_entries: u64,
    pub max_total_bytes: u64,
    pub max_member_bytes: u64,
    /// Declared size over stored size. A container that claims a terabyte out of a megabyte is not an
    /// artifact.
    pub max_ratio: u64,
    pub max_path_bytes: usize,
}

impl Budget {
    pub const STANDARD: Self = Self {
        max_entries: 256,
        max_total_bytes: crate::runner::MAX_ARTIFACT_BYTES,
        max_member_bytes: crate::runner::MAX_ARTIFACT_BYTES,
        max_ratio: 100,
        max_path_bytes: 512,
    };
}

impl Default for Budget {
    fn default() -> Self {
        Self::STANDARD
    }
}

/// What the caller may write, once every entry passed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Normalized relative paths of the file entries, sorted, so a caller can digest what it accepted.
    pub files: Vec<String>,
    pub directories: Vec<String>,
    pub bytes: u64,
    pub entries: u64,
}

/// Check a listing against a budget. The first refusal names the entry it came from.
pub fn inspect(entries: &[Entry], budget: &Budget) -> Result<Plan> {
    ensure!(
        entries.len() as u64 <= budget.max_entries,
        "the listing holds {} entries, and intake accepts {} at most",
        entries.len(),
        budget.max_entries
    );
    let mut files: BTreeSet<&str> = BTreeSet::new();
    let mut directories: BTreeSet<&str> = BTreeSet::new();
    let mut total: u64 = 0;
    for entry in entries {
        let path = check_path(&entry.path, budget.max_path_bytes)?;
        ensure!(
            entry.kind.is_content(),
            "{} is a {}, and intake only accepts files and directories",
            path,
            kind_name(entry.kind)
        );
        ensure!(
            entry.link_target.is_none(),
            "{path} names a link target, and intake does not follow links"
        );
        if entry.kind == Kind::Directory {
            ensure!(
                entry.size == 0,
                "{path} is a directory and claims {} bytes",
                entry.size
            );
            ensure!(
                directories.insert(path),
                "{path} is listed as a directory twice"
            );
        } else {
            ensure!(
                entry.size <= budget.max_member_bytes,
                "{path} claims {} bytes, past the per-member ceiling of {}",
                entry.size,
                budget.max_member_bytes
            );
            check_ratio(path, entry, budget)?;
            ensure!(files.insert(path), "{path} is listed twice");
        }
        total = total
            .checked_add(entry.size)
            .ok_or_else(|| anyhow!("{path} pushes the declared size past what a number holds"))?;
        ensure!(
            total <= budget.max_total_bytes,
            "the listing claims {total} bytes, past the intake ceiling of {}",
            budget.max_total_bytes
        );
    }
    // A file that is also a directory in the same listing cannot be written twice, and the collision is
    // how a container overwrites one artifact with another.
    if let Some(both) = files.intersection(&directories).next() {
        return Err(anyhow!("{both} is listed as a file and as a directory"));
    }
    for path in files.iter().chain(&directories) {
        for ancestor in ancestors(path) {
            ensure!(
                !files.contains(ancestor),
                "{path} sits inside {ancestor}, which the listing holds as a file"
            );
        }
    }
    Ok(Plan {
        files: files.into_iter().map(str::to_owned).collect(),
        directories: directories.into_iter().map(str::to_owned).collect(),
        bytes: total,
        entries: entries.len() as u64,
    })
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::File => "file",
        Kind::Directory => "directory",
        Kind::SymLink => "symlink",
        Kind::HardLink => "hardlink",
        Kind::CharacterDevice => "character device",
        Kind::BlockDevice => "block device",
        Kind::Fifo => "fifo",
        Kind::Socket => "socket",
    }
}

/// A path relative to the destination, or the reason it is not. The value is returned as checked rather
/// than normalized into a new string, so the caller writes exactly what the listing said.
fn check_path(path: &str, max_bytes: usize) -> Result<&str> {
    ensure!(!path.is_empty(), "an entry with an empty path");
    ensure!(
        path.len() <= max_bytes,
        "the path is longer than {max_bytes} bytes"
    );
    ensure!(
        path.bytes().all(|b| b.is_ascii_graphic() || b == b' '),
        "the path contains a byte that is not printable ASCII"
    );
    ensure!(
        !path.contains('\\'),
        "the path contains a backslash, which is a separator on another platform"
    );
    ensure!(
        !path.contains(':'),
        "the path contains a colon, which is a drive or scheme prefix"
    );
    ensure!(!path.starts_with('/'), "the path is absolute");
    for component in path.split('/') {
        ensure!(!component.is_empty(), "the path has an empty component");
        ensure!(
            component != ".",
            "the path contains a current-directory component"
        );
        ensure!(
            component != "..",
            "the path climbs out of the destination directory"
        );
    }
    Ok(path)
}

fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    let mut end = path.len();
    std::iter::from_fn(move || {
        let index = path[..end].rfind('/')?;
        end = index;
        Some(&path[..index])
    })
}

/// The bomb check: how much the container claims to expand. A stored size of zero with content claimed is
/// the worst ratio there is, so it is refused rather than divided by.
fn check_ratio(path: &str, entry: &Entry, budget: &Budget) -> Result<()> {
    ensure!(
        entry.stored_size <= entry.size,
        "{path} stores {} bytes for a {} byte entry",
        entry.stored_size,
        entry.size
    );
    if entry.size == 0 {
        return Ok(());
    }
    ensure!(
        entry.stored_size > 0,
        "{path} claims {} bytes stored in nothing",
        entry.size
    );
    let floor = budget.max_ratio.max(1);
    ensure!(
        entry.size <= entry.stored_size.saturating_mul(floor),
        "{path} expands {} bytes out of {}, a ratio past the ceiling of {floor}",
        entry.size,
        entry.stored_size
    );
    Ok(())
}

/// The digests an accepted plan is worth: one over the listing as it arrived, one over the files it
/// promises. Neither is an approval; they are what a later reader compares against.
pub fn listing_digest(entries: &[Entry]) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"tandem-artifact-listing-v1\0");
    for entry in entries {
        hash.update(entry.path.as_bytes());
        hash.update([0]);
        hash.update((entry.kind as u8).to_le_bytes());
        hash.update(entry.size.to_le_bytes());
        hash.update(entry.stored_size.to_le_bytes());
        hash.update([1]);
    }
    Ok(format!("sha256:{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, kind: Kind) -> Entry {
        let size = if kind == Kind::File { 10 } else { 0 };
        Entry {
            path: path.to_owned(),
            kind,
            size,
            stored_size: size,
            link_target: None,
        }
    }

    fn file(path: &str) -> Entry {
        entry(path, Kind::File)
    }

    fn accepts(entries: &[Entry]) -> bool {
        inspect(entries, &Budget::STANDARD).is_ok()
    }

    #[test]
    fn a_plain_listing_is_planned() {
        let plan = inspect(
            &[entry("a", Kind::Directory), file("a/b.json")],
            &Budget::STANDARD,
        )
        .unwrap();
        assert_eq!((plan.files, plan.bytes), (vec!["a/b.json".to_owned()], 10));
    }

    #[test]
    fn a_path_that_leaves_the_destination_is_refused() {
        for path in [
            "",
            "../a",
            "a/../../b",
            "/etc/passwd",
            "a//b",
            "./a",
            "a\\b",
            "c:a",
            "a\n",
        ] {
            assert!(!accepts(&[file(path)]), "{path:?}");
        }
    }

    #[test]
    fn links_devices_and_collisions_are_refused() {
        assert!(!accepts(&[entry("a", Kind::SymLink)]));
        assert!(!accepts(&[entry("a", Kind::CharacterDevice)]));
        assert!(!accepts(&[Entry {
            link_target: Some("/etc".to_owned()),
            ..file("a")
        }]));
        assert!(!accepts(&[file("a"), file("a")]));
        assert!(!accepts(&[file("a"), file("a/b")]));
        assert!(!accepts(&[file("a"), entry("a", Kind::Directory)]));
        assert!(!accepts(&[file("a"), entry("a/b", Kind::Directory)]));
    }

    #[test]
    fn sizes_past_the_budget_and_bombs_are_refused() {
        let huge = Budget::STANDARD.max_member_bytes + 1;
        assert!(!accepts(&[Entry {
            size: huge,
            stored_size: huge,
            ..file("a")
        }]));
        assert!(!accepts(&[Entry {
            size: 10_000,
            stored_size: 10,
            ..file("a")
        }]));
        let many: Vec<Entry> = (0..=Budget::STANDARD.max_entries)
            .map(|i| file(&i.to_string()))
            .collect();
        assert!(!accepts(&many));
    }
}

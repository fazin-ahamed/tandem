// SPDX-License-Identifier: AGPL-3.0-only

//! The labelled-session format training reads, and the feature rows it is turned into.
//!
//! A dataset is a directory: `dataset.json` naming sessions, and for each session an event log and a list of
//! labelled stretches. A builder belongs to exactly one split, so a model is never scored on someone it
//! learned from. A personal dataset is the exception: it holds one person, whose days are split instead. Real
//! sessions need a consent reference; made-up and personal ones are marked as such and stay marked all the way
//! into the model bundle.
//!
//! Turning events into features is not done here. The server's own projection does it, so a model is trained
//! on exactly what it will later be asked about.

use crate::bundle::Evidence;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use tandem_events::{Envelope, Event};

pub const DATASET_SCHEMA: &str = "tandem.dataset.v1";
pub const ROWS_SCHEMA: &str = "tandem.rows.v1";
pub const MAX_SESSIONS: usize = 20_000;
pub const MAX_SESSION_BYTES: u64 = 16 << 20;
/// The classes a label may name, in the model's own order.
pub const CLASSES: [&str; 6] = [
    "eligible_human",
    "eligible_delegated",
    "routine",
    "unrelated",
    "unknown",
    "absence",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    Train,
    Calibration,
    Test,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    /// A pseudonym. Never an account name or address.
    pub builder: String,
    pub split: Split,
    pub events: String,
    pub labels: String,
    /// The labelled period may end well before the replay has settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_window_ms: Option<[i64; 2]>,
    pub cutoff_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dataset {
    pub schema: String,
    pub name: String,
    pub data: Evidence,
    /// Where the permission to use real sessions is recorded. Required unless the data is synthetic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_reference: Option<String>,
    pub sessions: Vec<Session>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub from_ms: i64,
    pub to_ms: i64,
    pub class: String,
}

pub struct Loaded {
    pub events: Vec<Event>,
    pub labels: Vec<Label>,
}

fn read(path: &Path) -> Result<String> {
    let meta =
        fs::symlink_metadata(path).with_context(|| format!("{} is missing", path.display()))?;
    ensure!(meta.is_file(), "{} is not a regular file", path.display());
    let mut text = String::new();
    fs::File::open(path)?
        .take(MAX_SESSION_BYTES + 1)
        .read_to_string(&mut text)?;
    ensure!(
        text.len() as u64 <= MAX_SESSION_BYTES,
        "{} is too large",
        path.display()
    );
    Ok(text)
}

/// A file named by the dataset must sit inside it.
fn inside(root: &Path, name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    ensure!(
        !name.is_empty()
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "{name} is not a file inside the dataset"
    );
    Ok(root.join(path))
}

impl Dataset {
    pub fn open(root: &Path) -> Result<Self> {
        let dataset: Dataset = serde_json::from_str(&read(&root.join("dataset.json"))?)?;
        dataset.validate()?;
        Ok(dataset)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema == DATASET_SCHEMA, "unknown dataset schema");
        ensure!(
            !self.sessions.is_empty() && self.sessions.len() <= MAX_SESSIONS,
            "a dataset holds between 1 and {MAX_SESSIONS} sessions"
        );
        ensure!(
            self.data == Evidence::Synthetic
                || self
                    .consent_reference
                    .as_deref()
                    .is_some_and(|c| !c.is_empty()),
            "real sessions need a consent reference"
        );
        let mut splits = BTreeMap::new();
        for session in &self.sessions {
            let earlier = splits.insert(session.builder.as_str(), session.split);
            ensure!(
                self.data == Evidence::Personal
                    || earlier.is_none_or(|split| split == session.split),
                "builder {} appears in two splits",
                session.builder
            );
        }
        for split in [Split::Train, Split::Calibration, Split::Test] {
            ensure!(
                self.sessions.iter().any(|s| s.split == split),
                "no builder is in the {split:?} split"
            );
        }
        Ok(())
    }

    pub fn session(&self, root: &Path, session: &Session) -> Result<Loaded> {
        let events = read(&inside(root, &session.events)?)?
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| Ok(Event::check(serde_json::from_str::<Envelope>(line)?)?))
            .collect::<Result<Vec<_>>>()?;
        let mut labels: Vec<Label> = serde_json::from_str(&read(&inside(root, &session.labels)?)?)?;
        labels.sort_by_key(|l| l.from_ms);
        for label in &labels {
            ensure!(
                label.to_ms > label.from_ms && CLASSES.contains(&label.class.as_str()),
                "a label has no length or an unknown class"
            );
        }
        ensure!(
            labels.windows(2).all(|w| w[0].to_ms <= w[1].from_ms),
            "labels overlap"
        );
        if let Some([start, end]) = session.label_window_ms {
            ensure!(
                start < end
                    && end <= session.cutoff_ms
                    && labels.first().is_some_and(|l| l.from_ms == start)
                    && labels.last().is_some_and(|l| l.to_ms == end)
                    && labels.windows(2).all(|w| w[0].to_ms == w[1].from_ms),
                "incomplete label window"
            );
        }
        Ok(Loaded { events, labels })
    }
}

/// The first line of a rows file.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowsHeader {
    pub schema: String,
    pub dataset: String,
    pub data: Evidence,
    pub feature_schema_version: u32,
    pub features: Vec<String>,
    pub classes: Vec<String>,
}

/// One segment as the model will see it, with the labelled share of each class.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub split: Split,
    pub builder: String,
    /// `strict` or `delegation_inclusive`: which projection produced it.
    pub mode: crate::bundle::Mode,
    /// Labelled milliseconds, the weight of this row.
    pub weight_ms: i64,
    pub x: Vec<Option<f64>>,
    pub y: [f64; 6],
}

pub fn read_rows(path: &Path) -> Result<(RowsHeader, Vec<Row>)> {
    let text = fs::read_to_string(path)?;
    let mut lines = text.lines();
    let header: RowsHeader = serde_json::from_str(lines.next().context("the rows file is empty")?)?;
    ensure!(header.schema == ROWS_SCHEMA, "unknown rows schema");
    let rows = lines
        .map(|line| Ok(serde_json::from_str::<Row>(line)?))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        rows.iter().all(|r| r.x.len() == header.features.len()),
        "a row does not match the header"
    );
    Ok((header, rows))
}

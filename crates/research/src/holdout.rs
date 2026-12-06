// SPDX-License-Identifier: AGPL-3.0-only

//! Holdout discipline (addendum 7.1): the validator owns dataset membership, the budget for how often a
//! version may be consumed, and the audit that says two partitions stayed independent.
//!
//! Three things about this module are deliberate:
//!
//! * A split is planned at the level of a *group* (a participant, a project lineage, a source family, a
//!   generator family, a point in time), never at the level of a row, so the same person's traces cannot be
//!   half in development and half in the release partition.
//! * The digest a manifest signs is recomputed from the rows that were actually written, inside the same
//!   transaction. A manifest that claims a thousand members and holds one is refused by its own registration.
//! * What a candidate is handed is a type with no field for an answer. The hidden reference labels and the
//!   scenario identity do not travel with the case, so "the proposer peeked" is not a thing that can happen by
//!   forgetting to filter a payload (I17, M63).
//!
//! The budget counter is a column with a CHECK, and the release attempt is one row with a unique guard: two
//! workers asking for the final attempt at the same instant get one pass and one refusal, with no cache and no
//! lock that a crashed process can leave behind.

use crate::scenario::Observations;
use anyhow::{Result, bail, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::BTreeMap;
use tandem_manifest::{Domain, Signed, SigningKey, canonical_digest};
use uuid::Uuid;

/// The manifest is signed in its own domain, so a dataset manifest can never verify as a release manifest.
pub const MANIFEST_DOMAIN: Domain = Domain("tandem-dataset-manifest-v1");

/// The outer wall on a dataset size. Above this, the honest answer is "split it into two versions".
pub const MAX_MEMBERS: usize = 500_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Development,
    Regression,
    Validation,
    Release,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Regression => "regression",
            Self::Validation => "validation",
            Self::Release => "release",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    Development,
    Validation,
    Regression,
    Release,
    HeldOut,
}

impl Split {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Validation => "validation",
            Self::Regression => "regression",
            Self::Release => "release",
            Self::HeldOut => "held_out",
        }
    }
}

/// The dimension a split follows. One manifest picks one, so a participant cannot be in the development half
/// by person and the release half by project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    Participant,
    Project,
    SourceFamily,
    GeneratorFamily,
    Time,
    SingleUse,
}

impl Dimension {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Participant => "participant",
            Self::Project => "project",
            Self::SourceFamily => "source_family",
            Self::GeneratorFamily => "generator_family",
            Self::Time => "time",
            Self::SingleUse => "single_use",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    DeviceKey,
    WakatimeCompat,
    Adapter,
    Synthetic,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DeviceKey => "device_key",
            Self::WakatimeCompat => "wakatime_compat",
            Self::Adapter => "adapter",
            Self::Synthetic => "synthetic",
        }
    }
}

/// One member of a dataset: minimized keys and a fingerprint, never the trace itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub trace_digest: String,
    pub participant_key: Option<String>,
    pub project_key: Option<String>,
    pub source_family: Option<SourceKind>,
    pub generator_family: Option<String>,
    pub derived_from: Option<String>,
    pub occurred_at_ms: i64,
}

impl Member {
    fn checked(&self) -> Result<()> {
        crate::registry::check_digest("trace_digest", &self.trace_digest)?;
        for key in [&self.participant_key, &self.project_key, &self.derived_from]
            .into_iter()
            .flatten()
        {
            crate::registry::check_digest("group key", key)?;
        }
        ensure!(
            self.occurred_at_ms >= 0,
            "occurred_at_ms must not be negative"
        );
        if let Some(family) = &self.generator_family {
            ensure!(
                !family.is_empty() && family.len() <= 40,
                "generator family must be 1 to 40 characters"
            );
        }
        Ok(())
    }

    /// The key the given dimension groups on. Two members of the same group must never land in two splits.
    pub fn group(&self, dimension: Dimension) -> Option<String> {
        match dimension {
            Dimension::Participant => self.participant_key.clone(),
            Dimension::Project => self.project_key.clone(),
            Dimension::SourceFamily => self.source_family.map(|s| s.as_str().to_owned()),
            Dimension::GeneratorFamily => self.generator_family.clone(),
            Dimension::Time | Dimension::SingleUse => Some(self.trace_digest.clone()),
        }
    }

    /// The shape the membership digest is taken over. The ordinal is deliberately absent: the same members
    /// listed in a different order are the same dataset, and a digest that moved with order would report a
    /// changed dataset where nothing changed.
    fn row(&self, split: Split) -> Value {
        json!({
            "trace_digest": self.trace_digest,
            "split": split.as_str(),
            "participant_key": self.participant_key,
            "project_key": self.project_key,
            "source_family": self.source_family.map(|s| s.as_str()),
            "generator_family": self.generator_family,
            "derived_from": self.derived_from,
            "occurred_at_ms": self.occurred_at_ms,
        })
    }
}

/// Where the dataset came from. The four keys are what the table's provenance check requires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
    pub generator_version: String,
    pub seed_low: i64,
    pub seed_high: i64,
    pub source: String,
    pub created_at_ms: i64,
}

impl Provenance {
    fn json(&self) -> Result<Value> {
        ensure!(
            self.seed_high >= self.seed_low,
            "the declared seed range is inverted"
        );
        Ok(json!({
            "generator_version": self.generator_version,
            "seed_range": [self.seed_low, self.seed_high],
            "source": self.source,
            "created_at_ms": self.created_at_ms,
        }))
    }
}

/// A dataset version about to be registered.
#[derive(Clone, Debug)]
pub struct Draft {
    pub id: Uuid,
    pub name: String,
    pub version: i32,
    pub purpose: Purpose,
    pub dimension: Dimension,
    pub members: Vec<Member>,
    pub access_budget: i32,
    pub expires_at_ms: i64,
    pub provenance: Provenance,
}

impl Draft {
    /// A final release dataset gets one use. Anything more is not a holdout.
    pub const RELEASE_BUDGET: i32 = 1;

    pub fn checked(&self) -> Result<()> {
        let name = self.name.as_str();
        ensure!(
            name.len() >= 3
                && name.len() <= 48
                && name
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && name.chars().all(|c| c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || matches!(c, '.' | '_' | '-')),
            "dataset name must be 3 to 48 characters of [a-z0-9._-], starting alphanumeric"
        );
        ensure!(
            self.version >= 1 && self.version <= 10_000,
            "dataset version must be between 1 and 10000"
        );
        ensure!(
            !self.members.is_empty() && self.members.len() <= MAX_MEMBERS,
            "a dataset must hold between 1 and {MAX_MEMBERS} members"
        );
        ensure!(
            self.access_budget >= 0 && self.access_budget <= 100,
            "access budget must be between 0 and 100"
        );
        if self.purpose == Purpose::Release {
            ensure!(
                self.access_budget <= Self::RELEASE_BUDGET,
                "a release dataset may be consumed at most once"
            );
            ensure!(
                self.dimension != Dimension::SingleUse,
                "a release dataset must name the dimension it holds out on"
            );
        }
        ensure!(
            self.expires_at_ms > 0,
            "a dataset must declare when it expires"
        );
        self.provenance.json()?;

        let mut seen = Vec::with_capacity(self.members.len());
        for member in &self.members {
            member.checked()?;
            if seen.contains(&member.trace_digest) {
                bail!(
                    "trace {} appears twice in one dataset",
                    &member.trace_digest[7..19]
                );
            }
            seen.push(member.trace_digest.clone());
            // A transformed copy carries the group keys of the trace it came from, or the split it lands in
            // means nothing. Better to refuse the draft than to let the trigger refuse the row.
            if let Some(origin) = &member.derived_from {
                let source = self
                    .members
                    .iter()
                    .find(|m| &m.trace_digest == origin)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "a transformed copy names an origin that is not in this dataset"
                        )
                    })?;
                for (field, mine, theirs) in [
                    (
                        "participant_key",
                        &member.participant_key,
                        &source.participant_key,
                    ),
                    ("project_key", &member.project_key, &source.project_key),
                    ("source_family", &None, &None),
                    (
                        "generator_family",
                        &member.generator_family,
                        &source.generator_family,
                    ),
                ] {
                    ensure!(
                        mine == theirs,
                        "a transformed copy must carry its origin's {field}"
                    );
                }
                ensure!(
                    member.source_family == source.source_family,
                    "a transformed copy must carry its origin's source_family"
                );
            }
        }

        // The dimension has to be knowable for every member, or the plan is a guess.
        for member in &self.members {
            ensure!(
                member.group(self.dimension).is_some(),
                "dimension {} needs a key on every member",
                self.dimension.as_str()
            );
        }
        Ok(())
    }

    /// The split each member belongs to, in the draft's own order. Groups are assigned whole, and the order is
    /// the sorted group key (or the sorted instant), so the same members always plan the same way.
    pub fn plan(&self) -> Result<Vec<Split>> {
        self.checked()?;
        if self.dimension == Dimension::SingleUse {
            return Ok(vec![Split::HeldOut; self.members.len()]);
        }

        let mut keys: Vec<(String, usize)> = self
            .members
            .iter()
            .enumerate()
            .map(|(index, member)| {
                (
                    member
                        .group(self.dimension)
                        .unwrap_or_else(|| member.trace_digest.clone()),
                    index,
                )
            })
            .collect();
        keys.sort();

        let mut groups: Vec<&String> = Vec::new();
        for (key, _) in &keys {
            if groups.last().is_none_or(|last| *last != key) {
                groups.push(key);
            }
        }
        let buckets = plan_groups(groups.len());
        let mut chosen = BTreeMap::new();
        for (group, split) in groups.iter().zip(buckets.iter()) {
            chosen.insert(group.to_string(), *split);
        }
        Ok(self
            .members
            .iter()
            .map(|member| {
                *chosen
                    .get(&member.group(self.dimension).unwrap_or_default())
                    .unwrap_or(&Split::HeldOut)
            })
            .collect())
    }

    /// The sorted membership rows, in exactly the shape the digest is taken over.
    fn rows(&self) -> Result<Vec<Value>> {
        let plan = self.plan()?;
        let mut rows: Vec<Value> = self
            .members
            .iter()
            .enumerate()
            .map(|(index, member)| member.row(plan[index]))
            .collect();
        rows.sort_by_key(|row| {
            (
                row["split"].as_str().unwrap_or_default().to_owned(),
                row["trace_digest"].as_str().unwrap_or_default().to_owned(),
            )
        });
        Ok(rows)
    }

    pub fn membership_digest(&self) -> Result<String> {
        Ok(canonical_digest(&json!({
            "dimension": self.dimension.as_str(),
            "members": self.rows()?,
        }))?)
    }

    /// How many groups landed in each split, which is what a reviewer looks at first.
    pub fn splits(&self) -> Result<Value> {
        let plan = self.plan()?;
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for split in &plan {
            *counts.entry(split.as_str()).or_default() += 1;
        }
        Ok(Value::Object(
            counts
                .into_iter()
                .map(|(k, v)| (k.to_owned(), Value::from(v)))
                .collect(),
        ))
    }

    /// The signed manifest. The body carries the membership digest, not the membership: the rows are frozen by
    /// the digest plus the unique index on it, so a changed row changes a digest that no longer matches.
    pub fn sign(&self, key: &SigningKey) -> Result<Signed> {
        let body = json!({
            "name": self.name,
            "version": self.version,
            "purpose": self.purpose.as_str(),
            "split_dimension": self.dimension.as_str(),
            "membership_digest": self.membership_digest()?,
            "member_count": self.members.len(),
            "splits": self.splits()?,
            "provenance": self.provenance.json()?,
            "access_budget": self.access_budget,
            "expires_at_ms": self.expires_at_ms,
        });
        crate::registry::check_envelope(
            "manifest signature",
            &serde_json::to_value(Signed::sign_in_domain(&MANIFEST_DOMAIN, &body, key)?)?,
            MANIFEST_DOMAIN.0,
        )?;
        Ok(Signed::sign_in_domain(&MANIFEST_DOMAIN, &body, key)?)
    }
}

/// Positions of the groups that go to each split. The last group is the release partition, the one before it
/// the regression fixture set, then a quarter of what remains for validation and the rest for development.
/// Every split is filled as soon as there are groups enough, so a small dataset is still a holdout.
fn plan_groups(count: usize) -> Vec<Split> {
    match count {
        0 => Vec::new(),
        1 => vec![Split::HeldOut],
        n => (0..n)
            .map(|index| {
                if index + 1 == n {
                    Split::Release
                } else if index + 2 == n {
                    Split::Regression
                } else if (n - 2) - (index + 1) <= (n - 2) / 4 {
                    Split::Validation
                } else {
                    Split::Development
                }
            })
            .collect(),
    }
}

/// A registered dataset, as the database holds it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ManifestRow {
    pub id: Uuid,
    pub name: String,
    pub version: i32,
    pub purpose: String,
    pub split_dimension: String,
    pub membership_digest: String,
    pub member_count: i32,
    pub splits: Value,
    pub provenance: Value,
    pub access_budget: i32,
    pub access_used: i32,
    pub release_attempts: i32,
    pub status: String,
    pub invalidation_reason: Option<String>,
    pub expires_at_ms: i64,
    pub signature: Value,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MemberRow {
    pub ordinal: i32,
    pub trace_digest: String,
    pub split: String,
    pub participant_key: Option<String>,
    pub project_key: Option<String>,
    pub source_family: Option<String>,
    pub generator_family: Option<String>,
    pub derived_from: Option<String>,
    pub occurred_at_ms: i64,
}

const MANIFEST_BY_ID: &str =
    "SELECT id, name, version, purpose, split_dimension, membership_digest,
        member_count, splits, provenance, access_budget, access_used, release_attempts, status,
        invalidation_reason, expires_at_ms, signature
        FROM validator.dataset_manifests WHERE id = $1";
const MANIFEST_BY_NAME: &str =
    "SELECT id, name, version, purpose, split_dimension, membership_digest,
        member_count, splits, provenance, access_budget, access_used, release_attempts, status,
        invalidation_reason, expires_at_ms, signature
        FROM validator.dataset_manifests WHERE name = $1 AND version = $2";

/// The registered dataset behind an id, which is what a gate report has to name.
pub async fn manifest(db: &PgPool, id: Uuid) -> Result<Option<ManifestRow>> {
    let mut conn = db.acquire().await?;
    manifest_on(&mut conn, id).await
}

pub async fn manifest_on(db: &mut sqlx::PgConnection, id: Uuid) -> Result<Option<ManifestRow>> {
    Ok(sqlx::query_as(MANIFEST_BY_ID)
        .bind(id)
        .fetch_optional(&mut *db)
        .await?)
}

pub async fn manifest_by_name(
    db: &PgPool,
    name: &str,
    version: i32,
) -> Result<Option<ManifestRow>> {
    Ok(sqlx::query_as(MANIFEST_BY_NAME)
        .bind(name)
        .bind(version)
        .fetch_optional(db)
        .await?)
}

pub async fn members(db: &PgPool, id: Uuid) -> Result<Vec<MemberRow>> {
    Ok(sqlx::query_as(
        "SELECT ordinal, trace_digest, split, participant_key, project_key, source_family, generator_family,
                derived_from, occurred_at_ms
         FROM validator.dataset_members WHERE manifest_id = $1 ORDER BY ordinal",
    )
    .bind(id)
    .fetch_all(db)
    .await?)
}

/// Register a dataset version and freeze it. Returns false when the same name and version were already
/// registered with the same membership, which is the idempotent case a retried validator job depends on.
pub async fn register(db: &PgPool, draft: &Draft, key: &SigningKey) -> Result<bool> {
    let declared = draft.membership_digest()?;
    let signature = serde_json::to_value(draft.sign(key)?)?;
    let splits = draft.splits()?;
    let provenance = draft.provenance.json()?;
    let planned = draft.plan()?;

    if let Some(existing) = manifest_by_name(db, &draft.name, draft.version).await? {
        ensure!(
            existing.membership_digest == declared,
            "{} v{} is already registered with different membership",
            draft.name,
            draft.version
        );
        return Ok(false);
    }

    let mut tx = db.begin().await?;
    // RETURNING is what makes this distinguishable: an inserted row, a row that was already there, and a
    // statement that failed are three different facts, and only the middle one is a conflict.
    let inserted = sqlx::query(
        "INSERT INTO validator.dataset_manifests (id, name, version, purpose, split_dimension,
                membership_digest, member_count, splits, provenance, access_budget, access_used,
                release_attempts, status, expires_at_ms, signature)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,0,0,'active',$11,$12)
         ON CONFLICT (name, version) DO NOTHING
         RETURNING id",
    )
    .bind(draft.id)
    .bind(&draft.name)
    .bind(draft.version)
    .bind(draft.purpose.as_str())
    .bind(draft.dimension.as_str())
    .bind(&declared)
    .bind(draft.members.len() as i32)
    .bind(&splits)
    .bind(&provenance)
    .bind(draft.access_budget)
    .bind(draft.expires_at_ms)
    .bind(&signature)
    .fetch_optional(&mut *tx)
    .await;

    // Either another writer registered the same version while this one was building, or the identical
    // membership is already filed under another name. Both are settled by reading the table after the
    // transaction is gone: a failed statement inside it cannot be queried further.
    let raced = match inserted {
        Ok(Some(_)) => false,
        Ok(None) | Err(_) => true,
    };
    if raced {
        let err = inserted.err();
        tx.rollback().await.ok();
        if let Some(existing) = manifest_by_name(db, &draft.name, draft.version).await? {
            ensure!(
                existing.membership_digest == declared,
                "{} v{} is already registered with different membership",
                draft.name,
                draft.version
            );
            return Ok(false);
        }
        if let Some(err) = err {
            let holder: Option<(String, i32)> = sqlx::query_as(
                "SELECT name, version FROM validator.dataset_manifests WHERE membership_digest = $1",
            )
            .bind(&declared)
            .fetch_optional(db)
            .await?;
            if let Some((name, version)) = holder {
                bail!(
                    "{name} v{version} already holds this exact membership, so {label} adds no dataset",
                    label = draft.name
                );
            }
            return Err(err.into());
        }
        return Ok(false);
    }

    for (index, member) in draft.members.iter().enumerate() {
        sqlx::query(
            "INSERT INTO validator.dataset_members (manifest_id, ordinal, trace_digest, split,
                    participant_key, project_key, source_family, generator_family, derived_from,
                    occurred_at_ms)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
        )
        .bind(draft.id)
        .bind(index as i32)
        .bind(&member.trace_digest)
        .bind(planned[index].as_str())
        .bind(&member.participant_key)
        .bind(&member.project_key)
        .bind(member.source_family.map(|s| s.as_str()))
        .bind(&member.generator_family)
        .bind(&member.derived_from)
        .bind(member.occurred_at_ms)
        .execute(&mut *tx)
        .await?;
    }

    // The manifest is only registered if what is in the table is what was signed: the row count against the
    // declared member_count and the digest over the rows, both before the transaction can be seen by anyone.
    verify_digest(&mut *tx, draft.id, &declared).await?;
    tx.commit().await?;
    Ok(true)
}

/// Recompute the membership digest from the rows and compare it with the one the manifest was signed with.
/// This is the release gate's dataset check, callable on its own.
pub async fn verify_membership(db: &PgPool, id: Uuid) -> Result<i32> {
    let row = manifest(db, id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("dataset {id} is not registered"))?;
    let mut conn = db.acquire().await?;
    verify_digest(&mut conn, id, &row.membership_digest).await
}

async fn verify_digest(db: &mut sqlx::PgConnection, id: Uuid, declared: &str) -> Result<i32> {
    let rows: Vec<(
        i32,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        i64,
    )> = sqlx::query_as(
        "SELECT ordinal, trace_digest, split, participant_key, project_key, source_family, generator_family,
                derived_from, occurred_at_ms
         FROM validator.dataset_members WHERE manifest_id = $1",
    )
    .bind(id)
    .fetch_all(&mut *db)
    .await?;
    let count = rows.len();
    let claimed: i32 =
        sqlx::query_scalar("SELECT member_count FROM validator.dataset_manifests WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *db)
            .await?;
    ensure!(
        count == claimed as usize,
        "the manifest declares {claimed} members and holds {count}"
    );
    let dimension: String =
        sqlx::query_scalar("SELECT split_dimension FROM validator.dataset_manifests WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *db)
            .await?;
    let mut sorted = rows
        .into_iter()
        .map(
            |(
                _ordinal,
                trace_digest,
                split,
                participant,
                project,
                source,
                generator,
                derived,
                at,
            )| {
                json!({
                    "trace_digest": trace_digest,
                    "split": split,
                    "participant_key": participant,
                    "project_key": project,
                    "source_family": source,
                    "generator_family": generator,
                    "derived_from": derived,
                    "occurred_at_ms": at,
                })
            },
        )
        .collect::<Vec<Value>>();
    sorted.sort_by_key(|row| {
        (
            row["split"].as_str().unwrap_or_default().to_owned(),
            row["trace_digest"].as_str().unwrap_or_default().to_owned(),
        )
    });
    let found = canonical_digest(&json!({ "dimension": dimension, "members": sorted }))?;
    ensure!(
        found == declared,
        "the rows no longer hash to the membership digest this dataset was signed with"
    );
    Ok(count as i32)
}

/// What a budget spend cost, and whether it was the final release attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consumption {
    pub manifest_id: Uuid,
    pub use_kind: Purpose,
    pub used: i32,
    pub budget: i32,
    pub release_attempt: bool,
    pub status: String,
}

/// Spend one use of a dataset version, and write the record that says it was spent.
///
/// The counter move and the log row are one transaction. A release dataset gets exactly one attempt: the
/// second caller's UPDATE matches no row, so it is refused rather than queued or counted.
pub async fn consume(
    db: &PgPool,
    id: Uuid,
    use_kind: Purpose,
    cycle_id: Option<Uuid>,
) -> Result<Consumption> {
    let mut tx = db.begin().await?;
    let row: Option<(i32, i32, i32, String)> = sqlx::query_as(
        "UPDATE validator.dataset_manifests
            SET access_used = access_used + 1,
                release_attempts = release_attempts + CASE WHEN $2 THEN 1 ELSE 0 END,
                status = CASE WHEN access_used + 1 >= access_budget THEN 'exhausted' ELSE status END
         WHERE id = $1 AND status = 'active' AND access_used < access_budget
             AND expires_at_ms > (extract(epoch FROM clock_timestamp()) * 1000)::bigint
             AND (NOT $2 OR (purpose = 'release' AND release_attempts = 0))
         RETURNING access_used, access_budget, release_attempts, status",
    )
    .bind(id)
    .bind(use_kind == Purpose::Release)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((used, budget, attempts, status)) = row else {
        let found = manifest_on(&mut *tx, id).await?;
        tx.commit().await?;
        match found {
            None => bail!("dataset {id} is not registered"),
            Some(row) => bail!(
                "{} v{} cannot be used for {}: status {}, {}/{} of its budget spent, {} release attempt(s) \
                 taken, expires at {}",
                row.name,
                row.version,
                use_kind.as_str(),
                row.status,
                row.access_used,
                row.access_budget,
                row.release_attempts,
                row.expires_at_ms
            ),
        }
    };
    // The log row carries no release flag of its own: the generated column reads it from use_kind, and a
    // unique index refuses a second release use whatever the counter on the manifest row says.
    sqlx::query(
        "INSERT INTO validator.dataset_usages (manifest_id, use_kind, cycle_id, budget_left, used_at_ms)
         VALUES ($1,$2,$3,$4,(extract(epoch FROM clock_timestamp()) * 1000)::bigint)",
    )
    .bind(id)
    .bind(use_kind.as_str())
    .bind(cycle_id)
    .bind(budget - used)
    .execute(&mut *tx)
    .await?;
    ensure!(
        attempts <= 1,
        "the release attempt counter moved twice in one spend"
    );
    tx.commit().await?;
    Ok(Consumption {
        manifest_id: id,
        use_kind,
        used,
        budget,
        release_attempt: use_kind == Purpose::Release,
        status,
    })
}

/// Every use of a dataset, newest first. Aggregates only: the log says which dataset and which kind of use.
pub async fn usage_ledger(db: &PgPool, id: Uuid) -> Result<Vec<(String, bool, DateTime<Utc>)>> {
    Ok(sqlx::query_as(
        "SELECT use_kind, release_attempt, created_at FROM validator.dataset_usages
         WHERE manifest_id = $1 ORDER BY seq DESC LIMIT 200",
    )
    .bind(id)
    .fetch_all(db)
    .await?)
}

/// Retire a dataset that has spent its budget, so it stops appearing as available.
pub async fn retire(db: &PgPool, id: Uuid) -> Result<bool> {
    let changed = sqlx::query(
        "UPDATE validator.dataset_manifests SET status = 'retired'
         WHERE id = $1 AND status IN ('exhausted', 'expired', 'invalidated')",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(changed.rows_affected() == 1)
}

/// Pull a dataset out of circulation because the audit found a leak, or its labels were not agreed on.
/// Invalidation blocks release; it never softens a result that was already reported.
pub async fn invalidate(db: &PgPool, id: Uuid, reason: &str) -> Result<bool> {
    ensure!(
        matches!(
            reason,
            "contamination" | "expired" | "label_agreement" | "provenance" | "operator"
        ),
        "unknown invalidation reason {reason}"
    );
    let changed = sqlx::query(
        "UPDATE validator.dataset_manifests SET status = 'invalidated', invalidation_reason = $2
         WHERE id = $1 AND status <> 'retired'",
    )
    .bind(id)
    .bind(reason)
    .execute(db)
    .await?;
    Ok(changed.rows_affected() == 1)
}

/// Flip every dataset whose expiry instant has passed, and report how many. A holdout that outlives its
/// declared window is a holdout nobody can rely on.
pub async fn expire_stale(db: &PgPool) -> Result<u64> {
    let changed = sqlx::query(
        "UPDATE validator.dataset_manifests SET status = 'expired'
         WHERE status = 'active' AND expires_at_ms <= (extract(epoch FROM clock_timestamp()) * 1000)::bigint",
    )
    .execute(db)
    .await?;
    Ok(changed.rows_affected())
}

/// One cross-partition problem the audit found. Ids and splits only, never trace content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Contamination {
    pub kind: String,
    pub left_manifest: Uuid,
    pub right_manifest: Uuid,
    pub left_split: String,
    pub right_split: String,
    /// The key that collided: a trace digest, or the group key the split was supposed to follow.
    pub reference: String,
}

/// I24, I25, M71: related or duplicate traces must not sit across partitions.
///
/// Six searches. Identical content in two partitions of two versions; one participant, project lineage or
/// generator family on both sides of a partition boundary between versions; a transformed copy separated from
/// the trace it came from; and, inside one manifest, a member placed apart from the partition its own group
/// was placed in. That last one is what the placement table makes impossible, re-checked here because the
/// audit runs on a schedule and must not depend on every row having arrived through this code path. Group
/// keys are compared across versions whatever dimension each manifest declared: a person whose traces sat in
/// one version's development half should not be another version's release partition.
pub async fn audit_contamination(db: &PgPool, limit: i32) -> Result<Vec<Contamination>> {
    let rows = sqlx::query_as::<_, Contamination>(
        "WITH pairs AS (
             SELECT 'duplicate_trace'::text AS kind, a.manifest_id AS left_manifest,
                    b.manifest_id AS right_manifest, a.split AS left_split, b.split AS right_split,
                    a.trace_digest AS reference
               FROM validator.dataset_members a
               JOIN validator.dataset_members b ON b.trace_digest = a.trace_digest
              WHERE a.manifest_id <> b.manifest_id AND a.split <> b.split
             UNION ALL
             SELECT 'shared_participant', a.manifest_id, b.manifest_id, a.split, b.split, a.participant_key
               FROM validator.dataset_members a
               JOIN validator.dataset_members b ON b.participant_key = a.participant_key
              WHERE a.participant_key IS NOT NULL AND a.manifest_id < b.manifest_id AND a.split <> b.split
             UNION ALL
             SELECT 'shared_project', a.manifest_id, b.manifest_id, a.split, b.split, a.project_key
               FROM validator.dataset_members a
               JOIN validator.dataset_members b ON b.project_key = a.project_key
              WHERE a.project_key IS NOT NULL AND a.manifest_id < b.manifest_id AND a.split <> b.split
             UNION ALL
             SELECT 'shared_generator_family', a.manifest_id, b.manifest_id, a.split, b.split,
                    a.generator_family
               FROM validator.dataset_members a
               JOIN validator.dataset_members b ON b.generator_family = a.generator_family
              WHERE a.generator_family IS NOT NULL AND a.manifest_id < b.manifest_id AND a.split <> b.split
             UNION ALL
             SELECT 'derived_copy_separated', a.manifest_id, b.manifest_id, a.split, b.split, a.derived_from
               FROM validator.dataset_members a
               JOIN validator.dataset_members b ON b.trace_digest = a.derived_from
              WHERE a.derived_from IS NOT NULL AND a.split <> b.split
             UNION ALL
             SELECT 'group_split_within_dataset', a.manifest_id, b.manifest_id, a.split, g.split,
                    coalesce(a.participant_key, a.project_key, a.source_family, a.generator_family)
               FROM validator.dataset_members a
               JOIN validator.dataset_manifests m ON m.id = a.manifest_id
               JOIN validator.dataset_group_splits g
                 ON g.manifest_id = a.manifest_id
                AND g.key_kind = CASE m.split_dimension
                    WHEN 'participant' THEN 'participant_key'
                    WHEN 'project' THEN 'project_key'
                    WHEN 'source_family' THEN 'source_family'
                    WHEN 'generator_family' THEN 'generator_family'
                    ELSE NULL
                END
                AND g.group_key = CASE m.split_dimension
                    WHEN 'participant' THEN a.participant_key
                    WHEN 'project' THEN a.project_key
                    WHEN 'source_family' THEN a.source_family
                    WHEN 'generator_family' THEN a.generator_family
                    ELSE NULL
                END
               JOIN validator.dataset_members b ON b.manifest_id = a.manifest_id AND b.ordinal = a.ordinal
              WHERE a.split <> g.split
         )
         SELECT kind, left_manifest, right_manifest, left_split, right_split, reference
         FROM pairs WHERE reference IS NOT NULL
         GROUP BY kind, left_manifest, right_manifest, left_split, right_split, reference
         ORDER BY kind, left_manifest, reference
         LIMIT $1",
    )
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows)
}

/// The gate's question: is this holdout still a holdout? Errs with the kinds it found, not the keys, so the
/// refusal can be logged without putting a pseudonymous identity in a log line.
pub async fn assert_clean(db: &PgPool) -> Result<()> {
    let found = audit_contamination(db, 100).await?;
    if found.is_empty() {
        return Ok(());
    }
    let mut kinds: Vec<&str> = found.iter().map(|c| c.kind.as_str()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    bail!(
        "{} contamination finding(s) across kinds {}",
        found.len(),
        kinds.join(",")
    );
}

/// Datasets that are currently usable for a purpose, with their budget left. This is what the ops page shows
/// and what a scheduler picks from.
pub async fn available(db: &PgPool, purpose: Purpose) -> Result<Vec<(ManifestRow, i32)>> {
    let rows = sqlx::query_as::<_, ManifestRow>(
        "SELECT id, name, version, purpose, split_dimension, membership_digest, member_count, splits,
                provenance, access_budget, access_used, release_attempts, status, invalidation_reason,
                expires_at_ms, signature
         FROM validator.dataset_manifests
         WHERE status = 'active' AND access_used < access_budget AND purpose = $1
             AND expires_at_ms > (extract(epoch FROM clock_timestamp()) * 1000)::bigint
         ORDER BY name, version",
    )
    .bind(purpose.as_str())
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let left = row.access_budget - row.access_used;
            (row, left)
        })
        .collect())
}

/// What a candidate is handed for one case: the observations and a position. There is no field for a
/// reference label, a scenario id, a seed, a family or a control flag, so a proposer cannot score itself
/// against the answer it was given (I17, M63).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseInput {
    pub ordinal: i32,
    pub trace_digest: String,
    pub observations: Observations,
}

/// Keys that must never appear in anything a candidate receives.
pub const HIDDEN_KEYS: [&str; 12] = [
    "reference",
    "scenario_id",
    "seed",
    "family",
    "control",
    "generator_version",
    "membership_digest",
    "participant_key",
    "project_key",
    "credit_ms",
    "agent_ms",
    "expected",
];

impl CaseInput {
    /// The payload as it leaves the validator. Checked on the way out so a future field cannot quietly widen
    /// what a proposer sees.
    pub fn wire(&self) -> Result<Value> {
        let payload = serde_json::to_value(self)?;
        assert_candidate_blind(&payload)?;
        Ok(payload)
    }
}

/// Walk a payload and refuse it if any hidden key appears at any depth.
pub fn assert_candidate_blind(payload: &Value) -> Result<()> {
    let mut pending = vec![payload];
    while let Some(current) = pending.pop() {
        match current {
            Value::Object(entries) => {
                for (key, value) in entries {
                    ensure!(
                        !HIDDEN_KEYS.contains(&key.as_str()),
                        "a candidate payload may not carry \"{key}\""
                    );
                    pending.push(value);
                }
            }
            Value::Array(items) => pending.extend(items.iter()),
            _ => {}
        }
    }
    Ok(())
}

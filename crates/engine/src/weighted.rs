// SPDX-License-Identifier: AGPL-3.0-only
//! The weighted, exact fixed-point ledger (spec 7.2, 7.3, 13.2 and Appendix A).
//!
//! This sits beside [`crate::compute`] and [`crate::Ledger`]; it does not replace or alter them. Nothing in the
//! existing `compute`, `Ledger`, `credit` or `reconstruct` path is touched, so `strict-v1` and `delegated-v2`
//! outputs stay byte-for-byte the same. A legacy ledger enters only through [`WeightedLedger::from_legacy`].
//!
//! # Units
//!
//! Every instant is an epoch millisecond and every range is half-open `[start, end)`. A weight is ppm, parts per
//! million of the segment it belongs to, so `0 <= weight_ppm <= PPM_SCALE` (`1_000_000`). A weight of `800_000`
//! says the model estimates 80% eligible mass for that segment under that policy. It does not say which 80% of
//! the interval qualified, and this module never turns it into a contiguous sub-interval (spec 7.2).
//!
//! Milliseconds are the additive unit. [`WeightedTotals::seconds`] floors the millisecond total once per query for
//! compatibility responses, so the seconds of two halves need not sum to the seconds of the whole. Add
//! milliseconds; read seconds as a display value.
//!
//! # The prefix integral
//!
//! For a segment with start `s`, end `e` and weight `w`, the credit accumulated from `s` up to an instant `t` is
//!
//! ```text
//! F(t) = floor((clamp(t, s, e) - s) * w / 1_000_000)
//! ```
//!
//! and the credit for any range `[u, v)` is `F(v) - F(u)`. The multiplication runs in `i128` and the quotient is
//! truncated once, at the end. So splitting a range anywhere, joining ranges, or asking for a partial day is
//! exactly additive: no query is rounded on its own, and no range query can inflate a total. Midnight is an
//! ordinary instant, not a reset: [`WeightedLedger::daily`] sums back to [`WeightedLedger::totals`] for the whole
//! window, millisecond for millisecond (acceptance M37, M38).
//!
//! # Lanes
//!
//! Each owned segment carries one total prefix integral. When a segment holds both lane masses, the split is an
//! apportionment of that same integral (spec 7.3): at any instant the human part is
//! `floor(F(t) * human_ppm / weight_ppm)` and the delegated part is `F(t)` minus the human part, so
//!
//! ```text
//! human_ms + delegated_ms == credit_ms        exactly, for every range
//! ```
//!
//! The official total never depends on adding independently rounded display values, and because both parts come
//! from the same `F` they are additive under any split of the range too. The convention is: **round the human part
//! down and give the remainder to the delegation lane**. It is applied at both ends of a range, so a range's lane
//! figures are differences of these prefixes.
//!
//! # Ownership
//!
//! A [`WeightedLedger`] holds one user's owned segments and rejects any overlap, including an overlap between two
//! different projects, with [`WeightedError::Overlap`]. This mirrors the `EXCLUDE USING gist` range constraint of
//! `weighted_credit_spans` (spec 13.2): elapsed wall time cannot be multiplied by juggling projects, and two
//! applications cannot each see the same hour. Exact duplicates fold into one segment, so a replay changes nothing
//! (acceptance M32).
//!
//! # Allocation
//!
//! [`allocate`] turns model estimate segments plus hard gates into such a ledger. Gates are evidence and estimates
//! are model output, and evidence outranks output. Where nothing decides between two claims, the instant stays
//! unallocated and comes back in [`Allocation::conflicts`] rather than being credited twice. The output is bounded:
//! the credit summed over projects is never more than the length of the range, and no time appears outside an
//! observed segment.
//!
//! # Digest
//!
//! [`WeightedLedger::digest`] is sha256 over [`WeightedLedger::canonical_bytes`], a fixed-width encoding written
//! field by field. It covers the user, the cutoff and every segment including its release digest, so the same
//! frozen release with the same inputs always gives the same string, whatever order they arrived in (acceptance
//! M34, M41).

use crate::Ledger;
use crate::credit::Kind;
use crate::reason::Reason;
use crate::span::{DAY_MS, Span, union};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// One whole in parts per million. Every weight is `0..=PPM_SCALE`.
pub const PPM_SCALE: u32 = 1_000_000;

/// Domain tag of the canonical encoding. Bump it on any change that can alter a digest.
pub const WEIGHTED_FORMAT: &str = "tandem-weighted-ledger-v1";

/// The longest a release digest may run, so a ledger stays a bounded record.
const RELEASE_DIGEST_MAX: usize = 128;

/// How the credited mass of one owned segment splits across the two internal lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneMass {
    /// All of [`WeightedSpan::weight_ppm`] is eligible human mass.
    Human,
    /// All of it is policy-eligible delegated mass.
    Delegated,
    /// Both lanes hold mass in this one segment, and the two parts sum to `weight_ppm`. One segment, one prefix
    /// integral: a split is never materialized as two sub-intervals of observed time.
    Split { human_ppm: u32, delegated_ppm: u32 },
}

/// One internal lane, for asking which part of an apportioned figure to report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneKind {
    Human,
    Delegated,
}

/// Anything that can make a weighted segment, ledger or allocation request illegal. Each one is a rejected input,
/// never a silently clamped or rounded figure.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WeightedError {
    #[error("span {start_ms}..{end_ms} is empty: end must be after start")]
    EmptySpan { start_ms: i64, end_ms: i64 },

    #[error("span {start_ms}..{end_ms} is wider than an i64 millisecond count")]
    SpanTooLong { start_ms: i64, end_ms: i64 },

    #[error("weight {weight_ppm} ppm is outside 0..=1000000")]
    WeightOutOfRange { weight_ppm: u32 },

    #[error(
        "lane masses {human_ppm} + {delegated_ppm} ppm must each stay in range and sum to the weight {weight_ppm}"
    )]
    LaneMassSum {
        human_ppm: u32,
        delegated_ppm: u32,
        weight_ppm: u32,
    },

    #[error("owned segments overlap at {start_ms}..{end_ms}: projects {first} and {second}")]
    Overlap {
        start_ms: i64,
        end_ms: i64,
        first: Uuid,
        second: Uuid,
    },

    #[error("the ledger reaches {start_ms}..{end_ms}, wider than an i64 millisecond count")]
    ExtentTooLong { start_ms: i64, end_ms: i64 },

    #[error("segment starting at {start_ms} begins at or after the cutoff {cutoff_ms}")]
    PastCutoff { start_ms: i64, cutoff_ms: i64 },

    #[error(
        "estimate masses {human_ppm} + {delegated_ppm} + {unknown_ppm} ppm exceed 1000000 of one segment"
    )]
    MassSumExceeded {
        human_ppm: u32,
        delegated_ppm: u32,
        unknown_ppm: u32,
    },

    #[error("mass {value} is not a finite fraction in 0..=1")]
    InvalidMass { value: String },

    #[error(
        "gate {start_ms}..{end_ms} names a project where it must not, or omits one where it must"
    )]
    GateProject { start_ms: i64, end_ms: i64 },

    #[error("release digest of {length} bytes exceeds the {limit} byte bound")]
    ReleaseDigestTooLong { length: usize, limit: usize },
}

/// One owned segment of one user's time: a half-open interval, the project that owns it, and how much of it a
/// policy may credit. This is the shape `weighted_credit_spans` stores (spec 13.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeightedSpan {
    pub start_ms: i64,
    pub end_ms: i64,
    pub project: Uuid,
    /// Total credited mass of the segment in ppm, `0..=PPM_SCALE`. For [`LaneMass::Split`] it is the sum of the two
    /// parts, and it is what the single prefix integral uses.
    pub weight_ppm: u32,
    pub lane: LaneMass,
    /// Why this mass exists, from the closed vocabulary. Never free text.
    pub reason: Reason,
    /// The content-addressed model release the mass came from, when it came from a model.
    pub release_digest: Option<String>,
}

impl WeightedSpan {
    /// Checks every field, so a value built from parts cannot carry an illegal weight.
    pub fn new(
        start_ms: i64,
        end_ms: i64,
        project: Uuid,
        weight_ppm: u32,
        lane: LaneMass,
        reason: Reason,
    ) -> Result<Self, WeightedError> {
        let span = WeightedSpan {
            start_ms,
            end_ms,
            project,
            weight_ppm,
            lane,
            reason,
            release_digest: None,
        };
        span.validate()?;
        Ok(span)
    }

    /// A human-lane segment. At [`PPM_SCALE`] this is what a legacy fully credited span becomes.
    pub fn human(
        start_ms: i64,
        end_ms: i64,
        project: Uuid,
        weight_ppm: u32,
        reason: Reason,
    ) -> Result<Self, WeightedError> {
        Self::new(
            start_ms,
            end_ms,
            project,
            weight_ppm,
            LaneMass::Human,
            reason,
        )
    }

    /// A delegated-lane segment, creditable only under a delegation-inclusive policy.
    pub fn delegated(
        start_ms: i64,
        end_ms: i64,
        project: Uuid,
        weight_ppm: u32,
        reason: Reason,
    ) -> Result<Self, WeightedError> {
        Self::new(
            start_ms,
            end_ms,
            project,
            weight_ppm,
            LaneMass::Delegated,
            reason,
        )
    }

    /// One segment holding both lane masses. `weight_ppm` is set to their sum, so the two can never disagree.
    pub fn split(
        start_ms: i64,
        end_ms: i64,
        project: Uuid,
        human_ppm: u32,
        delegated_ppm: u32,
        reason: Reason,
    ) -> Result<Self, WeightedError> {
        let weight_ppm =
            human_ppm
                .checked_add(delegated_ppm)
                .ok_or(WeightedError::WeightOutOfRange {
                    weight_ppm: u32::MAX,
                })?;
        Self::new(
            start_ms,
            end_ms,
            project,
            weight_ppm,
            LaneMass::Split {
                human_ppm,
                delegated_ppm,
            },
            reason,
        )
    }

    /// Attach the model release. A digest longer than [`RELEASE_DIGEST_MAX`] bytes is refused.
    pub fn with_release(mut self, release_digest: Option<String>) -> Result<Self, WeightedError> {
        if let Some(digest) = &release_digest {
            check_release(digest)?;
        }
        self.release_digest = release_digest;
        Ok(self)
    }

    pub fn span(&self) -> Span {
        Span::new(self.start_ms, self.end_ms)
    }

    /// `end > start`, the length fits an `i64`, the weight is in range, a split adds up, and the release digest is
    /// bounded.
    pub fn validate(&self) -> Result<(), WeightedError> {
        self.length()?;
        if self.weight_ppm > PPM_SCALE {
            return Err(WeightedError::WeightOutOfRange {
                weight_ppm: self.weight_ppm,
            });
        }
        if let LaneMass::Split {
            human_ppm,
            delegated_ppm,
        } = self.lane
        {
            if human_ppm > PPM_SCALE
                || delegated_ppm > PPM_SCALE
                || human_ppm.checked_add(delegated_ppm) != Some(self.weight_ppm)
            {
                return Err(WeightedError::LaneMassSum {
                    human_ppm,
                    delegated_ppm,
                    weight_ppm: self.weight_ppm,
                });
            }
        }
        if let Some(digest) = &self.release_digest {
            check_release(digest)?;
        }
        Ok(())
    }

    /// The segment's own length in ms, or an error when it is empty or wider than an `i64` count.
    pub fn length(&self) -> Result<i64, WeightedError> {
        let len = self
            .end_ms
            .checked_sub(self.start_ms)
            .ok_or(WeightedError::SpanTooLong {
                start_ms: self.start_ms,
                end_ms: self.end_ms,
            })?;
        if len <= 0 {
            return Err(WeightedError::EmptySpan {
                start_ms: self.start_ms,
                end_ms: self.end_ms,
            });
        }
        Ok(len)
    }

    /// `F(t)`: the credited ms from the segment start up to instant `t`, clipped to the segment. Exact, in `i128`,
    /// truncated once. Monotonic in `t`, and never more than the elapsed ms from `s` to `t`.
    pub fn prefix(&self, t: i64) -> i64 {
        let clamped = i128::from(t.max(self.start_ms).min(self.end_ms));
        scaled(clamped - i128::from(self.start_ms), self.weight_ppm)
    }

    /// The two lane parts of [`WeightedSpan::prefix`] at instant `t`. They always sum to it: the human part rounds
    /// down and the delegated part is the remainder.
    pub fn lane_parts(&self, t: i64) -> (i64, i64) {
        let total = self.prefix(t);
        if total == 0 || self.weight_ppm == 0 {
            return (0, 0);
        }
        let human = match self.lane {
            LaneMass::Human => total,
            LaneMass::Delegated => 0,
            LaneMass::Split { human_ppm, .. } => {
                (i128::from(total) * i128::from(human_ppm) / i128::from(self.weight_ppm)) as i64
            }
        };
        (human, total - human)
    }

    /// One lane part of the prefix at instant `t`. See [`WeightedSpan::lane_parts`].
    pub fn lane_prefix(&self, t: i64, lane: LaneKind) -> i64 {
        let (human, delegated) = self.lane_parts(t);
        match lane {
            LaneKind::Human => human,
            LaneKind::Delegated => delegated,
        }
    }

    /// The exact credit for `[window.start, window.end)`: `F(v) - F(u)`, its lane apportionment, and the elapsed
    /// ms of this segment the window covers.
    pub fn credit(&self, window: Span) -> WeightedTotals {
        let (u, v) = (window.start, window.end);
        if v <= u {
            return WeightedTotals::default();
        }
        let (low_human, low_delegated) = self.lane_parts(u);
        let (high_human, high_delegated) = self.lane_parts(v);
        WeightedTotals {
            credit_ms: self.prefix(v) - self.prefix(u),
            human_ms: high_human - low_human,
            delegated_ms: high_delegated - low_delegated,
            owned_ms: match self.span().clip(window) {
                Some(part) => part.len(),
                None => 0,
            },
        }
    }

    /// Whether instant `t` falls inside the segment.
    pub fn contains(&self, t: i64) -> bool {
        self.start_ms <= t && t < self.end_ms
    }

    /// The canonical order: start, end, project, then every remaining field. Two segments with the same key are the
    /// same segment, so a replay folds into one.
    fn sort_key(
        &self,
    ) -> (
        i64,
        i64,
        Uuid,
        u32,
        u8,
        u32,
        u32,
        &'static str,
        Option<&str>,
    ) {
        let (tag, a, b) = match self.lane {
            LaneMass::Human => (0u8, self.weight_ppm, 0u32),
            LaneMass::Delegated => (1, self.weight_ppm, 0u32),
            LaneMass::Split {
                human_ppm,
                delegated_ppm,
            } => (2, human_ppm, delegated_ppm),
        };
        (
            self.start_ms,
            self.end_ms,
            self.project,
            self.weight_ppm,
            tag,
            a,
            b,
            self.reason.code(),
            self.release_digest.as_deref(),
        )
    }
}

fn check_release(digest: &str) -> Result<(), WeightedError> {
    if digest.len() > RELEASE_DIGEST_MAX {
        return Err(WeightedError::ReleaseDigestTooLong {
            length: digest.len(),
            limit: RELEASE_DIGEST_MAX,
        });
    }
    Ok(())
}

/// `floor(len * weight_ppm / PPM_SCALE)` in `i128`. `len` is non-negative and, for a validated segment, at most the
/// segment's own length, so the quotient always fits an `i64`.
fn scaled(len: i128, weight_ppm: u32) -> i64 {
    let q = len * i128::from(weight_ppm) / i128::from(PPM_SCALE);
    debug_assert!(
        i64::try_from(q).is_ok(),
        "a validated segment keeps its prefix inside i64"
    );
    q as i64
}

/// A range's worth of weighted credit. `human_ms + delegated_ms == credit_ms` always, and `credit_ms <=
/// owned_ms <= window length`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeightedTotals {
    /// The official figure: credited ms from the prefix integral.
    pub credit_ms: i64,
    /// The human part of `credit_ms`.
    pub human_ms: i64,
    /// The delegated part of `credit_ms`.
    pub delegated_ms: i64,
    /// Elapsed ms inside owned segments in the range. The denominator of an eligible fraction, not credit.
    pub owned_ms: i64,
}

impl WeightedTotals {
    /// Compatibility seconds: the millisecond total floored once, per query. A display value. Two halves of a range
    /// can each floor down and so sum to one second less than the whole, which is why milliseconds are the additive
    /// unit (spec 7.3: pin the rounding contract, do not claim additive floored seconds).
    pub fn seconds(&self) -> i64 {
        self.credit_ms / 1000
    }

    /// The same floor applied to each lane, for display only. `human_seconds + delegated_seconds` can fall one
    /// short of `seconds()`; `human_ms + delegated_ms` cannot fall short of `credit_ms`.
    pub fn lane_seconds(&self) -> (i64, i64) {
        (self.human_ms / 1000, self.delegated_ms / 1000)
    }
}

/// One user's owned, weighted segments: canonically ordered, non-overlapping even across projects, duplicates
/// folded out, nothing at or after the cutoff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeightedLedger {
    pub user: Uuid,
    /// The horizon of the frozen release these segments came from.
    pub cutoff_ms: i64,
    /// In canonical order (see [`WeightedSpan::sort_key`]). No two overlap.
    pub spans: Vec<WeightedSpan>,
}

impl WeightedLedger {
    /// Validates, orders, and folds exact duplicates. Anything else that shares an instant with another segment is
    /// [`WeightedError::Overlap`], whichever two projects it names.
    pub fn new(
        user: Uuid,
        cutoff_ms: i64,
        spans: impl IntoIterator<Item = WeightedSpan>,
    ) -> Result<Self, WeightedError> {
        let mut list: Vec<WeightedSpan> = Vec::new();
        for span in spans {
            span.validate()?;
            if span.start_ms >= cutoff_ms {
                return Err(WeightedError::PastCutoff {
                    start_ms: span.start_ms,
                    cutoff_ms,
                });
            }
            list.push(span);
        }
        list.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        list.dedup_by(|a, b| a.sort_key() == b.sort_key());

        let ledger = WeightedLedger {
            user,
            cutoff_ms,
            spans: list,
        };
        ledger.check_extent()?;
        ledger.check_disjoint()?;
        Ok(ledger)
    }

    /// The old contiguous ledger as a weighted one: every credited span at `weight_ppm = 1_000_000`, human lane for
    /// direct and inferred kinds, delegated lane for a policy allowance, reason carried across unchanged. Totals,
    /// per-project totals and daily totals then read the same as [`Ledger::totals`] and [`Ledger::daily`]
    /// (acceptance M45).
    pub fn from_legacy(user: Uuid, legacy: &Ledger) -> Result<Self, WeightedError> {
        let spans = legacy
            .spans
            .iter()
            .map(|credit| WeightedSpan {
                start_ms: credit.span.start,
                end_ms: credit.span.end,
                project: credit.project,
                weight_ppm: PPM_SCALE,
                lane: match credit.kind {
                    Kind::Direct | Kind::Inferred => LaneMass::Human,
                    Kind::WaitingAllowance | Kind::DelegationAllowance => LaneMass::Delegated,
                },
                reason: credit.reason,
                release_digest: None,
            })
            .collect::<Vec<_>>();
        Self::new(user, legacy.cutoff_ms, spans)
    }

    /// The whole extent has to fit an `i64` millisecond count, which makes every prefix and every sum of prefixes
    /// over these segments infallible.
    fn check_extent(&self) -> Result<(), WeightedError> {
        let (Some(first), Some(last)) = (self.spans.first(), self.spans.last()) else {
            return Ok(());
        };
        if last.end_ms.checked_sub(first.start_ms).is_none() {
            return Err(WeightedError::ExtentTooLong {
                start_ms: first.start_ms,
                end_ms: last.end_ms,
            });
        }
        Ok(())
    }

    fn check_disjoint(&self) -> Result<(), WeightedError> {
        let mut reach: Option<(i64, Uuid)> = None;
        for span in &self.spans {
            if let Some((farthest, owner)) = reach {
                if span.start_ms < farthest {
                    return Err(WeightedError::Overlap {
                        start_ms: span.start_ms,
                        end_ms: farthest.min(span.end_ms),
                        first: owner,
                        second: span.project,
                    });
                }
            }
            reach = match reach {
                Some((farthest, owner)) if farthest >= span.end_ms => Some((farthest, owner)),
                _ => Some((span.end_ms, span.project)),
            };
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// The owned elapsed intervals, joined where they touch. Overlaps are refused by validation, so this is the
    /// elapsed ms the credit is a fraction of.
    pub fn owned_union(&self) -> Vec<Span> {
        union(self.spans.iter().map(WeightedSpan::span))
    }

    /// Every segment of one project, in canonical order.
    pub fn for_project(&self, project: Uuid) -> Vec<&WeightedSpan> {
        self.spans.iter().filter(|s| s.project == project).collect()
    }

    /// Credit for `[window.start, window.end)`, restricted to one project when `project` is `Some`. Summed from the
    /// prefix integral, so any split of the window adds up to this exactly.
    pub fn totals(&self, project: Option<Uuid>, window: Span) -> WeightedTotals {
        let mut out = WeightedTotals::default();
        for span in self
            .spans
            .iter()
            .filter(|s| project.is_none_or(|want| s.project == want))
        {
            let part = span.credit(window);
            out.credit_ms += part.credit_ms;
            out.human_ms += part.human_ms;
            out.delegated_ms += part.delegated_ms;
            out.owned_ms += part.owned_ms;
        }
        out
    }

    /// Totals per UTC day inside the window, keyed by day index (`start_ms / DAY_MS` floored; multiply by
    /// [`crate::DAY_MS`] for a day's first instant). Days with nothing are left out, as in [`Ledger::daily`].
    ///
    /// A segment that crosses midnight is not split to reset a rate: each day takes `F(v) - F(u)` over its own
    /// slice, so the days sum back to [`WeightedLedger::totals`] for the whole window exactly (acceptance M38).
    pub fn daily(&self, project: Option<Uuid>, window: Span) -> BTreeMap<i64, WeightedTotals> {
        let mut days = BTreeMap::new();
        let mut day = window.start.div_euclid(DAY_MS);
        while day * DAY_MS < window.end {
            if let Some(part) = Span::new(day * DAY_MS, (day + 1) * DAY_MS).clip(window) {
                let totals = self.totals(project, part);
                if totals != WeightedTotals::default() {
                    days.insert(day, totals);
                }
            }
            day += 1;
        }
        days
    }

    /// Totals per project inside the window, projects with nothing left out. The one place a caller should read a
    /// per-project figure from, so no project can be shown a total that another project already holds.
    pub fn by_project(&self, window: Span) -> BTreeMap<Uuid, WeightedTotals> {
        let mut out: BTreeMap<Uuid, WeightedTotals> = BTreeMap::new();
        for span in &self.spans {
            let part = span.credit(window);
            if part.credit_ms == 0 && part.owned_ms == 0 {
                continue;
            }
            let entry = out.entry(span.project).or_default();
            entry.credit_ms += part.credit_ms;
            entry.human_ms += part.human_ms;
            entry.delegated_ms += part.delegated_ms;
            entry.owned_ms += part.owned_ms;
        }
        out
    }

    /// The encoding behind [`WeightedLedger::digest`]: fixed-width big-endian fields, a length prefix on every
    /// string, canonical segment order, and no dependence on Rust layout or serde. Field by field:
    ///
    /// ```text
    /// "tandem-weighted-ledger-v1" 0x00
    /// user            16 bytes
    /// cutoff_ms       i64
    /// span count      u64
    /// per span:
    ///   start_ms      i64
    ///   end_ms        i64
    ///   project       16 bytes
    ///   weight_ppm    u32
    ///   lane tag      u8    0 human, 1 delegated, 2 split
    ///   human_ppm     u32, delegated_ppm u32    (tag 2 only)
    ///   reason        u16 length, then the ASCII code from Reason::code()
    ///   release       u8 0 absent | u8 1 present, then u16 length and the bytes
    /// ```
    ///
    /// `weight_ppm` is hashed even though validation ties it to the lane parts, so a stored row whose two
    /// disagree cannot keep the digest of a consistent one.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(WEIGHTED_FORMAT.as_bytes());
        out.push(0);
        out.extend_from_slice(self.user.as_bytes());
        out.extend_from_slice(&self.cutoff_ms.to_be_bytes());
        out.extend_from_slice(&(self.spans.len() as u64).to_be_bytes());
        for span in &self.spans {
            out.extend_from_slice(&span.start_ms.to_be_bytes());
            out.extend_from_slice(&span.end_ms.to_be_bytes());
            out.extend_from_slice(span.project.as_bytes());
            out.extend_from_slice(&span.weight_ppm.to_be_bytes());
            match span.lane {
                LaneMass::Human | LaneMass::Delegated => {
                    out.push(if span.lane == LaneMass::Human { 0 } else { 1 });
                }
                LaneMass::Split {
                    human_ppm,
                    delegated_ppm,
                } => {
                    out.push(2);
                    out.extend_from_slice(&human_ppm.to_be_bytes());
                    out.extend_from_slice(&delegated_ppm.to_be_bytes());
                }
            }
            push_bounded(&mut out, span.reason.code().as_bytes());
            match &span.release_digest {
                None => out.push(0),
                Some(digest) => {
                    out.push(1);
                    push_bounded(&mut out, digest.as_bytes());
                }
            }
        }
        out
    }

    /// An integrity reference over this exact set of weighted segments. The same segments in any arrival order, and
    /// the same segments replayed, give the same string (acceptance M32, M34, M41).
    pub fn digest(&self) -> String {
        format!("sha256:{:x}", Sha256::digest(self.canonical_bytes()))
    }
}

/// A length-prefixed field. Every input to it is bounded by validation, so no truncation can happen.
fn push_bounded(out: &mut Vec<u8>, bytes: &[u8]) {
    debug_assert!(
        bytes.len() <= u16::MAX as usize,
        "canonical fields stay bounded"
    );
    let len = bytes.len().min(u16::MAX as usize);
    out.extend_from_slice(&(len as u16).to_be_bytes());
    out.extend_from_slice(&bytes[..len]);
}

/// Which masses a policy may turn into credit (spec 7.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanePolicy {
    /// Only eligible human mass contributes. The `strict-v1` shape.
    Strict,
    /// Eligible human mass and policy-eligible delegated mass both contribute, still at most one whole per
    /// instant.
    DelegationInclusive,
}

/// A model's joint masses over one observed interval: what it says is eligible human time, eligible delegated time,
/// and unknown. The three are mutually exclusive ppm of this interval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EstimateSegment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub project: Uuid,
    pub eligible_human_ppm: u32,
    pub eligible_delegated_ppm: u32,
    /// Mass the model cannot place. It is never credited; it only widens uncertainty.
    pub unknown_ppm: u32,
    /// Why this mass exists, from the closed vocabulary.
    pub reason: Reason,
}

impl EstimateSegment {
    pub fn new(
        start_ms: i64,
        end_ms: i64,
        project: Uuid,
        eligible_human_ppm: u32,
        eligible_delegated_ppm: u32,
        unknown_ppm: u32,
        reason: Reason,
    ) -> Result<Self, WeightedError> {
        let estimate = EstimateSegment {
            start_ms,
            end_ms,
            project,
            eligible_human_ppm,
            eligible_delegated_ppm,
            unknown_ppm,
            reason,
        };
        estimate.validate()?;
        Ok(estimate)
    }

    /// The interval is real and the three masses are exclusive: they sum to at most one whole of it.
    pub fn validate(&self) -> Result<(), WeightedError> {
        let len = self
            .end_ms
            .checked_sub(self.start_ms)
            .ok_or(WeightedError::SpanTooLong {
                start_ms: self.start_ms,
                end_ms: self.end_ms,
            })?;
        if len <= 0 {
            return Err(WeightedError::EmptySpan {
                start_ms: self.start_ms,
                end_ms: self.end_ms,
            });
        }
        for &ppm in &[
            self.eligible_human_ppm,
            self.eligible_delegated_ppm,
            self.unknown_ppm,
        ] {
            if ppm > PPM_SCALE {
                return Err(WeightedError::WeightOutOfRange { weight_ppm: ppm });
            }
        }
        let sum = self
            .eligible_human_ppm
            .checked_add(self.eligible_delegated_ppm)
            .and_then(|h| h.checked_add(self.unknown_ppm));
        if sum.is_none_or(|sum| sum > PPM_SCALE) {
            return Err(WeightedError::MassSumExceeded {
                human_ppm: self.eligible_human_ppm,
                delegated_ppm: self.eligible_delegated_ppm,
                unknown_ppm: self.unknown_ppm,
            });
        }
        Ok(())
    }

    pub fn span(&self) -> Span {
        Span::new(self.start_ms, self.end_ms)
    }

    pub fn contains(&self, t: i64) -> bool {
        self.start_ms <= t && t < self.end_ms
    }

    /// How much of this segment the policy may credit, before ownership is decided.
    pub fn credited_ppm(&self, policy: LanePolicy) -> u32 {
        match policy {
            LanePolicy::Strict => self.eligible_human_ppm,
            LanePolicy::DelegationInclusive => self
                .eligible_human_ppm
                .saturating_add(self.eligible_delegated_ppm),
        }
    }

    fn sort_key(&self) -> (i64, i64, Uuid, u32, u32, u32, &'static str) {
        (
            self.start_ms,
            self.end_ms,
            self.project,
            self.eligible_human_ppm,
            self.eligible_delegated_ppm,
            self.unknown_ppm,
            self.reason.code(),
        )
    }
}

/// A model mass given as a fraction in `0..=1`, the way an inference layer reports it. NaN, an infinity, a negative
/// or a value above one is refused rather than clamped, so an illegal mass cannot reach a ledger (acceptance M40).
/// Rounding is to nearest, because a calibrated `0.7` should be `700_000` ppm and not `699_999`.
pub fn mass_to_ppm(fraction: f64) -> Result<u32, WeightedError> {
    if !fraction.is_finite() || fraction < 0.0 || fraction > 1.0 {
        return Err(WeightedError::InvalidMass {
            value: format_f64(fraction),
        });
    }
    Ok((fraction * f64::from(PPM_SCALE)).round() as u32)
}

fn format_f64(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value.is_infinite() {
        if value > 0.0 {
            "inf".to_owned()
        } else {
            "-inf".to_owned()
        }
    } else {
        format!("{value}")
    }
}

/// Evidence that outranks a model output when an instant is claimed (spec 7.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateKind {
    /// A known lock or suspend: no local human engagement in the interval. It zeroes the human mass of every claim
    /// here and leaves delegated mass to its own policy. It names no project because it is user-global.
    KnownAbsence,
    /// Direct evidence of activity on `project`, so the interval is occupied and no other project may credit any
    /// part of it, human or delegated (spec 7.2, 7.4 rule 2).
    OccupiedElsewhere,
    /// Independently linked ownership evidence: `project` owns the interval. This is the one gate that can carry
    /// human mass through a local absence, because a lock is not evidence that remote work stopped (7.4 rule 1).
    Ownership,
}

/// A hard gate over an interval: not a model opinion, something the recorder knows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardGate {
    pub start_ms: i64,
    pub end_ms: i64,
    pub kind: GateKind,
    /// Required by the two evidence kinds, refused by a known absence.
    pub project: Option<Uuid>,
}

impl HardGate {
    pub fn new(
        start_ms: i64,
        end_ms: i64,
        kind: GateKind,
        project: Option<Uuid>,
    ) -> Result<Self, WeightedError> {
        let gate = HardGate {
            start_ms,
            end_ms,
            kind,
            project,
        };
        gate.validate()?;
        Ok(gate)
    }

    /// A known lock or suspend over `[start_ms, end_ms)`.
    pub fn absence(start_ms: i64, end_ms: i64) -> Result<Self, WeightedError> {
        Self::new(start_ms, end_ms, GateKind::KnownAbsence, None)
    }

    /// Direct activity on `project` occupies `[start_ms, end_ms)`.
    pub fn occupied(start_ms: i64, end_ms: i64, project: Uuid) -> Result<Self, WeightedError> {
        Self::new(start_ms, end_ms, GateKind::OccupiedElsewhere, Some(project))
    }

    /// Ownership evidence assigns `[start_ms, end_ms)` to `project`.
    pub fn owned_by(start_ms: i64, end_ms: i64, project: Uuid) -> Result<Self, WeightedError> {
        Self::new(start_ms, end_ms, GateKind::Ownership, Some(project))
    }

    pub fn validate(&self) -> Result<(), WeightedError> {
        if self.end_ms <= self.start_ms {
            return Err(WeightedError::EmptySpan {
                start_ms: self.start_ms,
                end_ms: self.end_ms,
            });
        }
        let needs_project = matches!(self.kind, GateKind::OccupiedElsewhere | GateKind::Ownership);
        if needs_project != self.project.is_some() {
            return Err(WeightedError::GateProject {
                start_ms: self.start_ms,
                end_ms: self.end_ms,
            });
        }
        Ok(())
    }

    pub fn span(&self) -> Span {
        Span::new(self.start_ms, self.end_ms)
    }

    pub fn contains(&self, t: i64) -> bool {
        self.start_ms <= t && t < self.end_ms
    }

    fn sort_key(&self) -> (i64, i64, u8, Option<Uuid>) {
        let tag = match self.kind {
            GateKind::KnownAbsence => 0u8,
            GateKind::OccupiedElsewhere => 1,
            GateKind::Ownership => 2,
        };
        (self.start_ms, self.end_ms, tag, self.project)
    }
}

/// Why an instant did not go where a claim wanted it to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// Claims of equal standing covered the instant, so nobody was credited for it (acceptance M06, M39).
    UnresolvedOwnership,
    /// Two gates disagreed about the instant, so nothing was credited for it.
    ContradictoryGates,
    /// A delegated claim lost the instant to human evidence on another project. Its runtime stays analytics.
    DelegatedSuperseded,
    /// A claim lost the instant to gate evidence, so nothing was credited to it.
    BlockedByEvidence,
}

impl ConflictKind {
    /// Whether the instant ended with no credit at all, rather than credit a caller can report.
    pub fn blocks_credit(self) -> bool {
        matches!(
            self,
            ConflictKind::UnresolvedOwnership | ConflictKind::ContradictoryGates
        )
    }
}

/// A stretch of time the allocator had to decide about, with the projects involved in canonical order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllocationConflict {
    pub span: Span,
    pub kind: ConflictKind,
    /// Every project with a stake in the stretch, sorted and deduplicated.
    pub projects: Vec<Uuid>,
}

/// What [`allocate`] produced: a valid ledger, plus the analytics that ledger deliberately refuses to credit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allocation {
    pub ledger: WeightedLedger,
    /// Adjacent stretches with the same decision and the same projects folded together, in time order.
    pub conflicts: Vec<AllocationConflict>,
    /// Wall-clock union of the intervals that carried delegated mass, per project. Four parallel agents over one
    /// hour give one hour here, never four (acceptance M05).
    pub agent_wall: BTreeMap<Uuid, Vec<Span>>,
    /// The same intervals summed without the union: machine time, with each estimate segment counted once.
    /// Analytics only, never added to a credit total.
    pub machine_ms: i64,
    /// Elapsed ms the model left unknown, weighted per project. Diagnostics: not credit, not a verdict.
    pub unknown_ms: BTreeMap<Uuid, i64>,
}

impl Allocation {
    /// Credit summed over every project inside `window`. Never more than the window's own length.
    pub fn total(&self, window: Span) -> WeightedTotals {
        self.ledger.totals(None, window)
    }

    /// ms inside `window` that was claimed but credited to nobody.
    pub fn unallocated_ms(&self, window: Span) -> i64 {
        self.conflicts
            .iter()
            .filter(|c| c.kind.blocks_credit())
            .filter_map(|c| c.span.clip(window))
            .map(|part| part.len())
            .sum()
    }
}

/// Build a weighted ledger from model estimates plus hard gates, resolving every claim to one instant globally
/// before any project or range filter (spec 7.3: reconcile all projects first, or two applications can each see the
/// same time).
///
/// The contract:
///
/// * Every estimate and gate is clipped to `..cutoff_ms`. Nothing at or past the cutoff is allocated.
/// * Masses are validated before use: each within `0..=PPM_SCALE`, the three of one segment exclusive, no NaN, no
///   negative, no overflow (acceptance M40).
/// * Several estimates over the same instant on the **same** project become one claim, the one with the largest
///   creditable mass, so N parallel agents over an hour are one hour of credit (acceptance M05).
/// * A gate names the project that takes the instant and every other claim there is dropped and reported as
///   [`ConflictKind::BlockedByEvidence`]. Two gates that name different projects, or a gate that names one while a
///   known absence covers it, contradict each other: the instant gets nothing and comes back as
///   [`ConflictKind::ContradictoryGates`].
/// * Without a gate, an instant claimed by two projects at the same standing stays unallocated and comes back as
///   [`ConflictKind::UnresolvedOwnership`]. Eligible human mass outranks delegated mass on another project, which
///   then comes back as [`ConflictKind::DelegatedSuperseded`] (acceptance M04, M06).
/// * [`LanePolicy::Strict`] credits human mass only. [`LanePolicy::DelegationInclusive`] credits human plus
///   eligible delegated mass of the same segment, which is at most one whole because the input masses are
///   exclusive.
/// * A known absence zeroes human mass throughout its interval, unless an [`GateKind::Ownership`] gate names the
///   same project there. It never zeroes delegated mass, because a lock is not evidence that a run stopped.
/// * The output ledger has no overlaps and the credit summed over projects is at most the length of any range.
///   Only estimates decide what time exists and gates only take it away, so no interval appears outside an observed
///   segment and no gap is filled (acceptance M36).
pub fn allocate(
    user: Uuid,
    cutoff_ms: i64,
    policy: LanePolicy,
    release_digest: Option<&str>,
    estimates: &[EstimateSegment],
    gates: &[HardGate],
) -> Result<Allocation, WeightedError> {
    if let Some(digest) = release_digest {
        check_release(digest)?;
    }
    let release = release_digest.map(str::to_owned);

    // Validate, clip to the cutoff, drop what the cutoff removes, then order canonically so the result cannot
    // depend on arrival order. Exact duplicates fold, so a replay is not a second observation.
    let mut claims: Vec<EstimateSegment> = Vec::with_capacity(estimates.len());
    for estimate in estimates {
        estimate.validate()?;
        let mut clipped = estimate.clone();
        clipped.end_ms = clipped.end_ms.min(cutoff_ms);
        if clipped.end_ms > clipped.start_ms {
            claims.push(clipped);
        }
    }
    claims.sort_by_key(|e| e.sort_key());
    claims.dedup_by(|a, b| a.sort_key() == b.sort_key());

    let mut gate_list: Vec<HardGate> = Vec::with_capacity(gates.len());
    for gate in gates {
        gate.validate()?;
        let mut clipped = gate.clone();
        clipped.end_ms = clipped.end_ms.min(cutoff_ms);
        if clipped.end_ms > clipped.start_ms {
            gate_list.push(clipped);
        }
    }
    gate_list.sort_by_key(|g| g.sort_key());
    gate_list.dedup_by(|a, b| a.sort_key() == b.sort_key());

    let mut edges: Vec<i64> = Vec::with_capacity((claims.len() + gate_list.len()) * 2);
    for claim in &claims {
        edges.push(claim.start_ms);
        edges.push(claim.end_ms);
    }
    for gate in &gate_list {
        edges.push(gate.start_ms);
        edges.push(gate.end_ms);
    }
    edges.sort_unstable();
    edges.dedup();

    let mut by_start: Vec<usize> = (0..claims.len()).collect();
    by_start.sort_by_key(|&i| (claims[i].start_ms, claims[i].sort_key()));
    let mut gates_by_start: Vec<usize> = (0..gate_list.len()).collect();
    gates_by_start.sort_by_key(|&i| (gate_list[i].start_ms, gate_list[i].sort_key()));

    let mut active: Vec<usize> = Vec::new();
    let mut active_gates: Vec<usize> = Vec::new();
    let mut next_claim = 0usize;
    let mut next_gate = 0usize;

    let mut spans: Vec<WeightedSpan> = Vec::new();
    let mut conflicts: Vec<AllocationConflict> = Vec::new();
    let mut delegated_runs: Vec<(Uuid, Span)> = Vec::new();
    let mut machine_ms: i64 = 0;
    let mut unknown_ms: BTreeMap<Uuid, i64> = BTreeMap::new();

    for pair in edges.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        if to <= from {
            continue;
        }
        while next_claim < by_start.len() && claims[by_start[next_claim]].start_ms <= from {
            active.push(by_start[next_claim]);
            next_claim += 1;
        }
        active.retain(|&i| claims[i].end_ms > from);
        while next_gate < gates_by_start.len()
            && gate_list[gates_by_start[next_gate]].start_ms <= from
        {
            active_gates.push(gates_by_start[next_gate]);
            next_gate += 1;
        }
        active_gates.retain(|&i| gate_list[i].end_ms > from);

        // Machine time is what ran, whether or not anything is credited for it: every estimate segment that
        // carried delegated mass, counted once over each elementary instant it covers.
        for &index in &active {
            let claim = &claims[index];
            if claim.eligible_delegated_ppm > 0 {
                delegated_runs.push((claim.project, Span::new(from, to)));
                machine_ms += to - from;
            }
        }

        // One claim per project: the largest creditable mass wins. Iteration is canonical, so the first of equal
        // size wins and arrival order cannot change the outcome.
        let mut best: BTreeMap<Uuid, usize> = BTreeMap::new();
        for &index in &active {
            let claim = &claims[index];
            let take = match best.get(&claim.project) {
                None => true,
                Some(&held) => claim.credited_ppm(policy) > claims[held].credited_ppm(policy),
            };
            if take {
                best.insert(claim.project, index);
            }
        }

        let absent = active_gates
            .iter()
            .any(|&i| gate_list[i].kind == GateKind::KnownAbsence);
        let mut named: BTreeMap<Uuid, GateKind> = BTreeMap::new();
        for &index in &active_gates {
            let gate = &gate_list[index];
            if let (kind, Some(project)) = (gate.kind, gate.project) {
                if kind == GateKind::Ownership {
                    named.insert(project, kind);
                } else {
                    named.entry(project).or_insert(kind);
                }
            }
        }
        let claimed: BTreeSet<Uuid> = best
            .iter()
            .filter(|entry| claims[*entry.1].credited_ppm(policy) > 0)
            .map(|(&project, _)| project)
            .collect();
        for &index in best.values() {
            let claim = &claims[index];
            *unknown_ms.entry(claim.project).or_default() +=
                scaled(i128::from(to - from), claim.unknown_ppm);
        }

        // Ownership evidence must be consistent before it can decide anything.
        let contradiction = named.len() > 1
            || (absent
                && named
                    .values()
                    .any(|kind| *kind == GateKind::OccupiedElsewhere));
        if contradiction {
            let mut involved: BTreeSet<Uuid> = named.keys().copied().collect();
            involved.extend(claimed.iter().copied());
            push_conflict(
                &mut conflicts,
                Span::new(from, to),
                ConflictKind::ContradictoryGates,
                involved,
            );
            continue;
        }

        let namer = named.iter().next().map(|(&project, _)| project);
        // A human claim is a claim that the person was here, so an absence that nothing links through cancels it.
        let human_backed = |project: Uuid| -> bool {
            let Some(&index) = best.get(&project) else {
                return false;
            };
            let carried = !absent || matches!(named.get(&project), Some(GateKind::Ownership));
            carried && claims[index].eligible_human_ppm > 0
        };
        let human_projects: BTreeSet<Uuid> = claimed
            .iter()
            .copied()
            .filter(|&p| human_backed(p))
            .collect();
        let delegated_projects: BTreeSet<Uuid> = claimed
            .iter()
            .copied()
            .filter(|&p| {
                best.get(&p)
                    .is_some_and(|&i| claims[i].eligible_delegated_ppm > 0)
            })
            .collect();

        let mut credited_by_evidence = false;
        let owner = match namer {
            // Evidence names the owner, so no model output can argue with it.
            Some(project) => {
                credited_by_evidence = true;
                Some(project)
            }
            None if human_projects.len() >= 2 => None,
            None if human_projects.len() == 1 => human_projects.iter().next().copied(),
            None if delegated_projects.len() == 1 => delegated_projects.iter().next().copied(),
            None => None,
        };

        match owner {
            Some(project) => {
                let loser_kind = if credited_by_evidence {
                    ConflictKind::BlockedByEvidence
                } else {
                    // Only a delegated claim can lose this way: a second human claim would have made the
                    // stretch unresolved instead.
                    ConflictKind::DelegatedSuperseded
                };
                for loser in claimed.iter().copied().filter(|&p| p != project) {
                    push_conflict(&mut conflicts, Span::new(from, to), loser_kind, [loser]);
                }
                let Some(&index) = best.get(&project) else {
                    // Evidence alone does not mint time: with no observed segment here nobody is credited.
                    continue;
                };
                let claim = &claims[index];
                let human_ppm = if human_backed(project) {
                    claim.eligible_human_ppm
                } else {
                    0
                };
                let delegated_ppm = match policy {
                    LanePolicy::Strict => 0,
                    LanePolicy::DelegationInclusive => claim.eligible_delegated_ppm,
                };
                let weight_ppm = human_ppm + delegated_ppm;
                if weight_ppm == 0 {
                    continue;
                }
                let lane = if human_ppm == 0 {
                    LaneMass::Delegated
                } else if delegated_ppm == 0 {
                    LaneMass::Human
                } else {
                    LaneMass::Split {
                        human_ppm,
                        delegated_ppm,
                    }
                };
                let span = WeightedSpan {
                    start_ms: from,
                    end_ms: to,
                    project,
                    weight_ppm,
                    lane,
                    reason: claim.reason,
                    release_digest: release.clone(),
                };
                // Adjacent elementary intervals with the same owner, masses and reason are one segment.
                match spans.last_mut() {
                    Some(last)
                        if last.end_ms == from
                            && last.project == project
                            && last.lane == lane
                            && last.reason == claim.reason
                            && last.weight_ppm == weight_ppm =>
                    {
                        last.end_ms = to;
                    }
                    _ => spans.push(span),
                }
            }
            None => {
                if !claimed.is_empty() {
                    push_conflict(
                        &mut conflicts,
                        Span::new(from, to),
                        ConflictKind::UnresolvedOwnership,
                        claimed.clone(),
                    );
                }
            }
        }
    }

    let ledger = WeightedLedger::new(user, cutoff_ms, spans)?;

    let mut agent_wall: BTreeMap<Uuid, Vec<Span>> = BTreeMap::new();
    for (project, span) in delegated_runs {
        agent_wall.entry(project).or_default().push(span);
    }
    for wall in agent_wall.values_mut() {
        *wall = union(wall.drain(..));
    }

    Ok(Allocation {
        ledger,
        conflicts,
        agent_wall,
        machine_ms,
        unknown_ms,
    })
}

/// Record a decision about a stretch, joining it to the previous one when the same kind over the same projects
/// runs on without a gap. The projects are sorted and deduplicated, so arrival order cannot show through.
fn push_conflict(
    conflicts: &mut Vec<AllocationConflict>,
    span: Span,
    kind: ConflictKind,
    projects: impl IntoIterator<Item = Uuid>,
) {
    let list: Vec<Uuid> = projects
        .into_iter()
        .collect::<BTreeSet<Uuid>>()
        .into_iter()
        .collect();
    match conflicts.last_mut() {
        Some(last) if last.kind == kind && last.projects == list && last.span.end == span.start => {
            last.span.end = span.end;
        }
        _ => conflicts.push(AllocationConflict {
            span,
            kind,
            projects: list,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn prefix_matches_the_reference_arithmetic() {
        // Appendix A: a 3 ms segment at 500000 ppm credits 1 ms, however the range is cut.
        let span = WeightedSpan::human(0, 3, project(1), 500_000, Reason::HumanActivity).unwrap();
        assert_eq!(span.prefix(3), 1);
        assert_eq!(span.credit(Span::new(0, 3)).credit_ms, 1);
        let parts: i64 = (0..3)
            .map(|i| span.credit(Span::new(i, i + 1)).credit_ms)
            .sum();
        assert_eq!(parts, 1);
        // The one credited millisecond lands in the second interval, because floor keeps it there, and no cut of
        // the range can produce it twice.
        assert_eq!(span.credit(Span::new(1, 2)).credit_ms, 1);
        assert_eq!(span.credit(Span::new(2, 3)).credit_ms, 0);
        assert_eq!(span.credit(Span::new(0, 1)).credit_ms, 0);
        assert_eq!(span.credit(Span::new(-5, 8)).credit_ms, 1);
    }

    #[test]
    fn validation_refuses_illegal_segments() {
        assert_eq!(
            WeightedSpan::human(5, 5, project(1), PPM_SCALE, Reason::HumanActivity),
            Err(WeightedError::EmptySpan {
                start_ms: 5,
                end_ms: 5
            })
        );
        assert_eq!(
            WeightedSpan::human(0, 1, project(1), PPM_SCALE + 1, Reason::HumanActivity),
            Err(WeightedError::WeightOutOfRange {
                weight_ppm: PPM_SCALE + 1
            })
        );
        assert_eq!(
            WeightedSpan::human(0, 1, project(1), u32::MAX, Reason::HumanActivity),
            Err(WeightedError::WeightOutOfRange {
                weight_ppm: u32::MAX
            })
        );
        // A split whose parts do not sum to the weight cannot survive validation.
        let broken = WeightedSpan {
            start_ms: 0,
            end_ms: 10,
            project: project(1),
            weight_ppm: 900_000,
            lane: LaneMass::Split {
                human_ppm: 600_000,
                delegated_ppm: 400_000,
            },
            reason: Reason::HumanActivity,
            release_digest: None,
        };
        assert_eq!(
            broken.validate(),
            Err(WeightedError::LaneMassSum {
                human_ppm: 600_000,
                delegated_ppm: 400_000,
                weight_ppm: 900_000
            })
        );
        // Two masses that cannot fit one whole are refused at construction.
        assert_eq!(
            WeightedSpan::split(0, 10, project(1), 600_000, 600_000, Reason::HumanActivity),
            Err(WeightedError::WeightOutOfRange {
                weight_ppm: 1_200_000
            })
        );
        let long = "sha256:".to_owned() + &"a".repeat(200);
        assert!(matches!(
            WeightedSpan::human(0, 10, project(1), PPM_SCALE, Reason::HumanActivity)
                .unwrap()
                .with_release(Some(long)),
            Err(WeightedError::ReleaseDigestTooLong { .. })
        ));
    }

    #[test]
    fn lanes_apportion_one_integral_exactly() {
        let span =
            WeightedSpan::split(0, 11, project(1), 600_000, 300_000, Reason::HumanEdit).unwrap();
        assert_eq!(span.weight_ppm, 900_000);
        let whole = span.credit(Span::new(0, 11));
        assert_eq!(whole.credit_ms, 9);
        assert_eq!(whole.human_ms, 6);
        assert_eq!(whole.delegated_ms, 3);
        // The apportionment holds for every clipped range, and the lanes cannot drift from the total.
        for u in 0..=11 {
            for v in u..=11 {
                let part = span.credit(Span::new(u, v));
                assert_eq!(part.human_ms + part.delegated_ms, part.credit_ms);
                assert!(part.credit_ms <= v - u);
                assert!(part.owned_ms <= v - u);
            }
        }
    }

    #[test]
    fn seconds_floor_the_total_and_are_display_only() {
        let span =
            WeightedSpan::split(0, 2500, project(1), 400_000, 400_000, Reason::HumanEdit).unwrap();
        let totals = span.credit(Span::new(0, 2500));
        assert_eq!(totals.credit_ms, 2000);
        assert_eq!(totals.human_ms, 1000);
        assert_eq!(totals.seconds(), 2);
        // 999 ms of one lane and 1001 of the other still floor to one second each way at most.
        let halves = totals.lane_seconds();
        assert!(halves.0 + halves.1 <= totals.seconds() + 1);
    }

    #[test]
    fn overlap_is_rejected_across_projects() {
        let a = WeightedSpan::human(0, 100, project(1), PPM_SCALE, Reason::HumanActivity).unwrap();
        let b = WeightedSpan::human(50, 150, project(2), PPM_SCALE, Reason::HumanActivity).unwrap();
        assert_eq!(
            WeightedLedger::new(project(9), 200, [a.clone(), b.clone()]).unwrap_err(),
            WeightedError::Overlap {
                start_ms: 50,
                end_ms: 100,
                first: project(1),
                second: project(2),
            }
        );
        // A segment nested inside another is still an overlap.
        let inner =
            WeightedSpan::human(20, 30, project(3), PPM_SCALE, Reason::HumanActivity).unwrap();
        assert_eq!(
            WeightedLedger::new(project(9), 200, [a.clone(), inner]).unwrap_err(),
            WeightedError::Overlap {
                start_ms: 20,
                end_ms: 30,
                first: project(1),
                second: project(3),
            }
        );
        // Touching is not overlapping.
        let c =
            WeightedSpan::human(100, 200, project(2), PPM_SCALE, Reason::HumanActivity).unwrap();
        let ledger = WeightedLedger::new(project(9), 300, [a, c]).unwrap();
        assert_eq!(ledger.totals(None, Span::new(0, 300)).credit_ms, 200);
        assert_eq!(ledger.spans[1].project, project(2));
    }

    #[test]
    fn duplicates_fold_and_order_cannot_matter() {
        let one = WeightedSpan::human(0, 10, project(1), 250_000, Reason::HumanActivity).unwrap();
        let two =
            WeightedSpan::delegated(10, 40, project(2), 800_000, Reason::PolicyDelegation).unwrap();
        let once = WeightedLedger::new(project(9), 40, [one.clone(), two.clone()]).unwrap();
        let twice =
            WeightedLedger::new(project(9), 40, [two.clone(), one.clone(), two.clone()]).unwrap();
        assert_eq!(twice.spans.len(), 2);
        assert_eq!(once.digest(), twice.digest());
        assert_eq!(
            once.totals(None, Span::new(0, 40)),
            twice.totals(None, Span::new(0, 40))
        );
        assert_eq!(once.canonical_bytes(), twice.canonical_bytes());
    }

    #[test]
    fn nothing_survives_past_the_cutoff() {
        let late =
            WeightedSpan::human(50, 60, project(1), PPM_SCALE, Reason::HumanActivity).unwrap();
        assert_eq!(
            WeightedLedger::new(project(9), 50, [late]),
            Err(WeightedError::PastCutoff {
                start_ms: 50,
                cutoff_ms: 50
            })
        );
    }

    #[test]
    fn mass_from_a_fraction_is_a_closed_domain() {
        assert_eq!(mass_to_ppm(0.7).unwrap(), 700_000);
        assert_eq!(mass_to_ppm(0.0).unwrap(), 0);
        assert_eq!(mass_to_ppm(1.0).unwrap(), PPM_SCALE);
        assert_eq!(mass_to_ppm(1.0 / 3.0).unwrap(), 333_333);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.1, 1.000_1] {
            assert!(matches!(
                mass_to_ppm(bad),
                Err(WeightedError::InvalidMass { .. })
            ));
        }
    }

    #[test]
    fn digest_is_stable_and_covers_every_field() {
        let ledger = WeightedLedger::new(
            project(9),
            1_700_000_000_000,
            [
                WeightedSpan::split(0, 10, project(1), 400_000, 300_000, Reason::HumanEdit)
                    .unwrap(),
            ],
        )
        .unwrap();
        assert_eq!(ledger.digest(), ledger.clone().digest());
        // A different mass, lane split, reason, user or cutoff is a different digest.
        let variants: Vec<WeightedLedger> = [
            WeightedSpan::split(0, 10, project(1), 400_000, 300_001, Reason::HumanEdit).unwrap(),
            WeightedSpan::split(0, 10, project(1), 350_000, 350_000, Reason::HumanEdit).unwrap(),
            WeightedSpan::human(0, 10, project(1), 700_000, Reason::HumanEdit).unwrap(),
            WeightedSpan::split(0, 10, project(1), 400_000, 300_000, Reason::HumanTest).unwrap(),
        ]
        .into_iter()
        .map(|span| WeightedLedger::new(project(9), 1_700_000_000_000, [span]).unwrap())
        .collect();
        for variant in &variants {
            assert_ne!(ledger.digest(), variant.digest());
        }
        // A stored row whose `weight_ppm` contradicts its lane parts is a different record, not a silent re-read.
        let mut lying = ledger.clone();
        lying.spans[0].weight_ppm -= 1;
        assert_ne!(ledger.digest(), lying.digest());
        let other_user =
            WeightedLedger::new(project(8), 1_700_000_000_000, ledger.spans.clone()).unwrap();
        assert_ne!(ledger.digest(), other_user.digest());
        let other_cutoff =
            WeightedLedger::new(project(9), 1_699_999_999_999, ledger.spans.clone()).unwrap();
        assert_ne!(ledger.digest(), other_cutoff.digest());
    }

    #[test]
    fn allocator_unions_parallel_agents() {
        // Four agents on one project, all running inside the same hour and starting together.
        let four: Vec<EstimateSegment> = [3_600_000i64, 3_000_000, 2_400_000, 1_800_000]
            .into_iter()
            .map(|end| {
                EstimateSegment::new(
                    0,
                    end,
                    project(1),
                    0,
                    PPM_SCALE,
                    0,
                    Reason::PolicyDelegation,
                )
                .unwrap()
            })
            .collect();
        let out = allocate(
            project(9),
            i64::MAX,
            LanePolicy::DelegationInclusive,
            None,
            &four,
            &[],
        )
        .unwrap();
        let window = Span::new(0, 3_600_000);
        // One hour of wall time is credited, never four, and it comes back as one segment.
        assert_eq!(out.ledger.totals(None, window).credit_ms, 3_600_000);
        assert_eq!(out.ledger.spans.len(), 1);
        assert_eq!(out.agent_wall[&project(1)], vec![window]);
        // Machine time is the separate analytics figure: the sum of what each agent ran.
        assert_eq!(
            out.machine_ms,
            3_600_000 + 3_000_000 + 2_400_000 + 1_800_000
        );

        // The same estimate delivered more than once is one observation, so a replay adds no machine time and
        // no credit (acceptance M32).
        let replay = allocate(
            project(9),
            i64::MAX,
            LanePolicy::DelegationInclusive,
            None,
            &[four[0].clone(), four[0].clone(), four[0].clone()],
            &[],
        )
        .unwrap();
        let single = allocate(
            project(9),
            i64::MAX,
            LanePolicy::DelegationInclusive,
            None,
            &[four[0].clone()],
            &[],
        )
        .unwrap();
        assert_eq!(replay.machine_ms, 3_600_000);
        assert_eq!(replay.agent_wall, single.agent_wall);
        assert_eq!(replay.ledger.digest(), single.ledger.digest());
        assert_eq!(replay.conflicts, single.conflicts);
    }

    #[test]
    fn equal_claims_stay_unresolved_and_nothing_is_double_allocated() {
        let estimates = [
            EstimateSegment::new(0, 1000, project(1), 900_000, 0, 0, Reason::HumanEdit).unwrap(),
            EstimateSegment::new(0, 1000, project(2), 900_000, 0, 0, Reason::HumanEdit).unwrap(),
            EstimateSegment::new(
                500,
                1500,
                project(3),
                0,
                800_000,
                200_000,
                Reason::PolicyDelegation,
            )
            .unwrap(),
        ];
        let out = allocate(
            project(9),
            i64::MAX,
            LanePolicy::DelegationInclusive,
            None,
            &estimates,
            &[],
        )
        .unwrap();
        let window = Span::new(-10, 2000);
        let totals = out.ledger.totals(None, window);
        assert!(totals.credit_ms <= window.len());
        // [0,1000) is contested between two equal human claims, so neither project gets any of it.
        assert_eq!(totals.credit_ms, 400);
        assert_eq!(totals.human_ms, 0);
        assert_eq!(totals.delegated_ms, 400);
        assert_eq!(
            out.conflicts.first(),
            Some(&AllocationConflict {
                span: Span::new(0, 500),
                kind: ConflictKind::UnresolvedOwnership,
                projects: vec![project(1), project(2)],
            })
        );
        assert_eq!(out.unallocated_ms(window), 1000);
        assert_eq!(out.unknown_ms[&project(3)], 200);
        // A project that was refused the instant does not appear as a total at all, so no second application can
        // show the same hour.
        let by_project = out.ledger.by_project(window);
        assert_eq!(by_project.len(), 1);
        assert_eq!(by_project[&project(3)].credit_ms, 400);
    }

    #[test]
    fn human_work_elsewhere_beats_delegation_here() {
        // 60 min of manual work on B while an agent runs on A: B owns the time, A keeps analytics (M04).
        let hour = 3_600_000;
        let estimates = [
            EstimateSegment::new(
                0,
                hour,
                project(1),
                0,
                PPM_SCALE,
                0,
                Reason::PolicyDelegation,
            )
            .unwrap(),
            EstimateSegment::new(0, hour, project(2), PPM_SCALE, 0, 0, Reason::HumanEdit).unwrap(),
        ];
        let out = allocate(
            project(9),
            i64::MAX,
            LanePolicy::DelegationInclusive,
            None,
            &estimates,
            &[],
        )
        .unwrap();
        let window = Span::new(0, hour);
        assert_eq!(out.ledger.totals(Some(project(2)), window).credit_ms, hour);
        assert_eq!(out.ledger.totals(Some(project(1)), window).credit_ms, 0);
        assert_eq!(out.agent_wall[&project(1)], vec![window]);
        assert_eq!(out.machine_ms, hour);
        assert_eq!(
            out.conflicts,
            vec![AllocationConflict {
                span: window,
                kind: ConflictKind::DelegatedSuperseded,
                projects: vec![project(1)],
            }]
        );
    }

    #[test]
    fn gates_take_time_away_and_never_mint_it() {
        let occupied = HardGate::occupied(0, 1000, project(2)).unwrap();
        let estimates = [EstimateSegment::new(
            0,
            1000,
            project(1),
            0,
            PPM_SCALE,
            0,
            Reason::PolicyDelegation,
        )
        .unwrap()];
        let out = allocate(
            project(9),
            i64::MAX,
            LanePolicy::DelegationInclusive,
            None,
            &estimates,
            &[occupied.clone()],
        )
        .unwrap();
        assert_eq!(out.ledger.totals(None, Span::new(0, 1000)).credit_ms, 0);
        assert_eq!(
            out.conflicts,
            vec![AllocationConflict {
                span: Span::new(0, 1000),
                kind: ConflictKind::BlockedByEvidence,
                projects: vec![project(1)],
            }]
        );
        // The same gate with no estimate for its own project credits nobody: no time is minted from a gap.
        let empty = allocate(
            project(9),
            i64::MAX,
            LanePolicy::DelegationInclusive,
            None,
            &[],
            &[occupied],
        )
        .unwrap();
        assert!(empty.ledger.is_empty());
        assert!(empty.conflicts.is_empty());
    }

    #[test]
    fn linked_ownership_survives_a_local_absence() {
        let gates = [
            HardGate::absence(0, 1000).unwrap(),
            HardGate::owned_by(0, 1000, project(1)).unwrap(),
        ];
        let estimates =
            [
                EstimateSegment::new(0, 1000, project(1), 800_000, 0, 200_000, Reason::HumanEdit)
                    .unwrap(),
            ];
        let out = allocate(
            project(9),
            i64::MAX,
            LanePolicy::Strict,
            None,
            &estimates,
            &gates,
        )
        .unwrap();
        assert_eq!(out.ledger.totals(None, Span::new(0, 1000)).human_ms, 800);

        // An unlinked local absence zeroes the human mass and credits nothing under a strict policy.
        let alone = allocate(
            project(9),
            i64::MAX,
            LanePolicy::Strict,
            None,
            &estimates,
            &[HardGate::absence(0, 1000).unwrap()],
        )
        .unwrap();
        assert!(alone.ledger.is_empty());
    }

    #[test]
    fn known_absence_zeroes_human_mass_only() {
        let estimates =
            [
                EstimateSegment::new(0, 1000, project(1), 800_000, 200_000, 0, Reason::HumanEdit)
                    .unwrap(),
            ];
        let out = allocate(
            project(9),
            i64::MAX,
            LanePolicy::DelegationInclusive,
            None,
            &estimates,
            &[HardGate::absence(0, 1000).unwrap()],
        )
        .unwrap();
        let totals = out.ledger.totals(None, Span::new(0, 1000));
        assert_eq!(totals.credit_ms, 200);
        assert_eq!(totals.human_ms, 0);
        assert_eq!(totals.delegated_ms, 200);
    }

    #[test]
    fn strict_policy_credits_human_mass_only() {
        let estimates =
            [
                EstimateSegment::new(0, 1000, project(1), 600_000, 400_000, 0, Reason::HumanEdit)
                    .unwrap(),
            ];
        let out = allocate(
            project(9),
            i64::MAX,
            LanePolicy::Strict,
            None,
            &estimates,
            &[],
        )
        .unwrap();
        let totals = out.ledger.totals(None, Span::new(0, 1000));
        assert_eq!(
            (totals.credit_ms, totals.human_ms, totals.delegated_ms),
            (600, 600, 0)
        );
        // The runtime is still recorded even though the policy credits none of it.
        assert_eq!(out.agent_wall[&project(1)], vec![Span::new(0, 1000)]);
        assert_eq!(out.machine_ms, 1000);
    }

    #[test]
    fn contradictory_gates_credit_nobody() {
        let gates = [
            HardGate::occupied(0, 1000, project(1)).unwrap(),
            HardGate::owned_by(0, 1000, project(2)).unwrap(),
        ];
        let estimates = [
            EstimateSegment::new(0, 1000, project(1), PPM_SCALE, 0, 0, Reason::HumanEdit).unwrap(),
            EstimateSegment::new(0, 1000, project(2), PPM_SCALE, 0, 0, Reason::HumanEdit).unwrap(),
        ];
        let out = allocate(
            project(9),
            i64::MAX,
            LanePolicy::Strict,
            None,
            &estimates,
            &gates,
        )
        .unwrap();
        assert!(out.ledger.is_empty());
        assert_eq!(out.conflicts[0].kind, ConflictKind::ContradictoryGates);
        assert_eq!(out.unallocated_ms(Span::new(0, 1000)), 1000);
    }

    #[test]
    fn cutoff_bounds_the_allocation() {
        let estimates = [
            EstimateSegment::new(0, 10_000, project(1), PPM_SCALE, 0, 0, Reason::HumanEdit)
                .unwrap(),
            EstimateSegment::new(
                20_000,
                30_000,
                project(2),
                PPM_SCALE,
                0,
                0,
                Reason::HumanEdit,
            )
            .unwrap(),
        ];
        let out = allocate(
            project(9),
            4000,
            LanePolicy::Strict,
            Some("sha256:release"),
            &estimates,
            &[],
        )
        .unwrap();
        assert_eq!(out.ledger.spans.len(), 1);
        assert_eq!(out.ledger.spans[0].end_ms, 4000);
        assert_eq!(
            out.ledger.spans[0].release_digest.as_deref(),
            Some("sha256:release")
        );
        assert_eq!(
            out.ledger.totals(None, Span::new(0, 30_000)).credit_ms,
            4000
        );
        assert_eq!(out.ledger.cutoff_ms, 4000);
    }

    #[test]
    fn illegal_masses_are_refused_before_any_ledger_exists() {
        let bad_sum =
            EstimateSegment::new(0, 10, project(1), 600_000, 600_000, 0, Reason::HumanEdit);
        assert_eq!(
            bad_sum,
            Err(WeightedError::MassSumExceeded {
                human_ppm: 600_000,
                delegated_ppm: 600_000,
                unknown_ppm: 0
            })
        );
        let bad_ppm =
            EstimateSegment::new(0, 10, project(1), PPM_SCALE + 1, 0, 0, Reason::HumanEdit);
        assert!(matches!(
            bad_ppm,
            Err(WeightedError::WeightOutOfRange { .. })
        ));
        assert!(matches!(
            mass_to_ppm(f64::NAN),
            Err(WeightedError::InvalidMass { .. })
        ));
        // A gate that forgets the project it names is refused.
        assert_eq!(
            HardGate::new(0, 10, GateKind::Ownership, None),
            Err(WeightedError::GateProject {
                start_ms: 0,
                end_ms: 10
            })
        );
        assert_eq!(
            HardGate::new(0, 10, GateKind::KnownAbsence, Some(project(1))),
            Err(WeightedError::GateProject {
                start_ms: 0,
                end_ms: 10
            })
        );
    }

    #[test]
    fn allocator_output_is_always_a_valid_ledger() {
        let estimates = [
            EstimateSegment::new(0, 100, project(1), 500_000, 500_000, 0, Reason::HumanEdit)
                .unwrap(),
            EstimateSegment::new(
                40,
                140,
                project(1),
                0,
                900_000,
                100_000,
                Reason::PolicyDelegation,
            )
            .unwrap(),
            EstimateSegment::new(90, 200, project(2), 700_000, 0, 300_000, Reason::HumanTest)
                .unwrap(),
        ];
        let gates = [HardGate::absence(120, 200).unwrap()];
        let out = allocate(
            project(9),
            500,
            LanePolicy::DelegationInclusive,
            None,
            &estimates,
            &gates,
        )
        .unwrap();
        // Validation would have refused an overlap, so reaching a ledger is the assertion.
        let window = Span::new(-1000, 1000);
        let totals = out.ledger.totals(None, window);
        assert!(totals.credit_ms <= window.len());
        assert_eq!(totals.human_ms + totals.delegated_ms, totals.credit_ms);
        for span in &out.ledger.spans {
            span.validate().unwrap();
        }
    }
}

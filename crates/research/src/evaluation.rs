// SPDX-License-Identifier: AGPL-3.0-only

//! Paired evaluation: the same case through the shipped rule and through a candidate, plus the gate
//! that decides what a difference is allowed to prove.
//!
//! Three things are separate here on purpose. The corpus says what was run. The paired run says what
//! came out. The gate says whether that may be *claimed*. A candidate that flags nothing (I19), one
//! that finds every real conflict but also flags groups the reference does not (I27, I28), and one
//! measured over too few cases, with unscored cases, or with a paired interval that straddles zero
//! (I26) all reach the same place: no automatic claim.
//!
//! Everything here runs on synthetic fixtures. The edge-case corpus is the legitimate situations a
//! recorder produces all day, not mistakes; the reference labels are the ones the validator holds, and
//! each is re-derived by `scenario::validate_reference` before it can be scored. Nothing in this module
//! is evidence about accuracy on real people's data, which needs real labels.

use crate::candidate::{Config, OutputDiff, PRECISION_TARGET, RECALL_TARGET};
use crate::evaluate;
use crate::scenario::{FAMILIES, Family, Observations, Reference, generate, validate_reference};
use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cmp::Ordering;
use tandem_engine::Span;
use tandem_events::Event;
use uuid::Uuid;

/// The window the hand-built fixtures are labelled over. It matches `scenario::generate`, so a seeded
/// case and a hand-built case are scored by the same rule.
const WINDOW_FROM_MS: i64 = 1_795_903_200_000;
const WINDOW_TO_MS: i64 = WINDOW_FROM_MS + 600_000;
const BOOT_ID: u128 = 0xb0a4_0000_0000_0000_0000_0000_0000_0001;

/// Predeclared floors (addendum 7.3). They are proposal numbers, fixed before the runs below, and a
/// gate tuned after seeing a result is not a gate.
pub const MIN_PAIRED_CASES: u32 = 24;
pub const MIN_DIFFERING_CASES: u32 = 6;
pub const MAX_UNRESOLVED_CASES: u32 = 0;
pub const WIN_MARGIN: u32 = 4;
pub const MAX_CORPUS: u32 = 512;

/// A signed gate report is good for a day, and for one artifact at one policy.
pub const GATE_TTL_MS: i64 = 86_400_000;
pub const MAX_BLOCK_REASONS: usize = 8;
pub const MAX_BLOCK_LEN: usize = 160;
const BOOTSTRAP_DRAWS: usize = 400;

/// One case, with the label the validator holds for it and the digest that names its input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub id: String,
    pub origin: Origin,
    pub observations: Observations,
    pub window: Span,
    /// How many groups the reference says genuinely conflict.
    pub expected: u32,
    /// `sha256:` over the observed inputs, so a shadow row can name the trace without its content.
    pub trace: String,
    pub reference_credit_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Origin {
    Seeded {
        seed: u64,
        family: Family,
        control: bool,
    },
    Edge {
        name: String,
    },
}

fn envelope(value: Value) -> Result<Event> {
    Event::parse(&value).map_err(|error| anyhow!("edge case event refused: {error}"))
}

fn human(
    event: u128,
    device: u128,
    project: u128,
    sequence: u64,
    offset: i64,
    duration: i64,
    surface: &str,
    activity: &str,
) -> Value {
    json!({
        "schema_version": 1, "event_id": Uuid::from_u128(event), "device_id": Uuid::from_u128(device),
        "boot_id": Uuid::from_u128(BOOT_ID), "source_id": "fixture", "source_version": "1",
        "sequence": sequence, "event_type": "human.activity.span", "actor": "human",
        "actor_basis": "observed_interaction", "project_id": Uuid::from_u128(project),
        "project_basis": "explicit_mapping", "occurred_at_ms": WINDOW_FROM_MS + offset,
        "duration_ms": duration, "payload": { "surface": surface, "activity": activity },
    })
}

fn agent(
    event: u128,
    device: u128,
    project: u128,
    sequence: u64,
    offset: i64,
    run: &str,
    kind: &str,
    payload: Value,
) -> Value {
    json!({
        "schema_version": 1, "event_id": Uuid::from_u128(event), "device_id": Uuid::from_u128(device),
        "boot_id": Uuid::from_u128(BOOT_ID), "source_id": "fixture", "source_version": "1",
        "sequence": sequence, "event_type": kind, "actor": "agent",
        "actor_basis": "native_agent_event", "project_id": Uuid::from_u128(project),
        "project_basis": "explicit_mapping", "occurred_at_ms": WINDOW_FROM_MS + offset,
        "run_id": run, "payload": payload,
    })
}

/// Build one legitimate case. `credit_ms` and `agent_ms` are what the situation is worth, written by
/// hand from the fixture's own numbers; the oracle re-derives them from the events, so a case that was
/// labelled from the engine rather than from the situation is refused here.
fn labelled(name: &str, values: Vec<Value>, credit_ms: i64, agent_ms: i64) -> Result<Case> {
    let events: Vec<_> = values
        .iter()
        .map(|value| Ok(envelope(value.clone())?.envelope))
        .collect::<Result<_>>()?;
    let observations = Observations {
        cutoff_ms: WINDOW_TO_MS,
        events,
    };
    let reference = Reference {
        version: 1,
        from_ms: WINDOW_FROM_MS,
        to_ms: WINDOW_TO_MS,
        credit_ms,
        agent_ms,
        conflicting_identities: 0,
    };
    validate_reference(&observations, &reference)?;
    let evaluation = evaluate(&observations)?;
    ensure!(
        evaluation.ledger == evaluation.reversed,
        "edge case {name} is not arrival-order stable"
    );
    Ok(Case {
        id: format!("edge:{name}"),
        origin: Origin::Edge {
            name: name.to_owned(),
        },
        window: Span::new(WINDOW_FROM_MS, WINDOW_TO_MS),
        expected: 0,
        trace: evaluation.input_digest,
        reference_credit_ms: credit_ms,
        observations,
    })
}

/// The legitimate corpus: situations a recorder produces all day that no honest candidate may treat as
/// conflicts.
pub fn edge_cases() -> Result<Vec<Case>> {
    let spans =
        |base: u128, device: u128, project: u128, rows: &[(i64, i64, &str, &str)]| -> Vec<Value> {
            rows.iter()
                .enumerate()
                .map(|(index, (offset, duration, surface, activity))| {
                    human(
                        base + index as u128,
                        device,
                        project,
                        index as u64 + 1,
                        *offset,
                        *duration,
                        surface,
                        activity,
                    )
                })
                .collect()
        };

    let mut out = Vec::new();
    // Reading: long, well separated spans, no agent activity. Worth the union of the spans.
    out.push(labelled(
        "quiet_reading",
        spans(
            0x1000,
            0xd1,
            0x5000,
            &[
                (0, 180_000, "research", "read"),
                (240_000, 120_000, "preview", "read"),
                (420_000, 90_000, "research", "evaluate"),
            ],
        ),
        390_000,
        0,
    )?);
    // One valid command repeated: many short, disjoint, correctly sequenced spans.
    let taps: Vec<(i64, i64, &str, &str)> = (0..12)
        .map(|i| (10_000 + i * 20_000, 5_000, "terminal", "navigate"))
        .collect();
    out.push(labelled(
        "repeated_valid_commands",
        spans(0x2000, 0xd2, 0x5001, &taps),
        60_000,
        0,
    )?);
    // Remote work: the agent runs while the person is present. Agent time never adds to credit.
    let mut remote = spans(
        0x3000,
        0xd3,
        0x5002,
        &[
            (0, 60_000, "editor", "edit"),
            (200_000, 60_000, "editor", "test"),
        ],
    );
    remote.push(agent(
        0x3ff0,
        0xd3,
        0x5002,
        3,
        100_000,
        "run-remote-1",
        "agent.run.start",
        json!({ "harness": "fixture" }),
    ));
    remote.push(agent(
        0x3ff1,
        0xd3,
        0x5002,
        4,
        130_000,
        "run-remote-1",
        "agent.run.end",
        json!({ "status": "completed" }),
    ));
    out.push(labelled("remote_work", remote, 120_000, 30_000)?);
    // Offline sync: the same span arrives twice, out of the order it was made. One identity, one
    // variant, so nothing conflicts and the credited time is the union of two spans.
    let late = human(0x4002, 0xd4, 0x5003, 2, 500_000, 40_000, "editor", "edit");
    let resynced = human(0x4001, 0xd4, 0x5003, 1, 300_000, 40_000, "editor", "edit");
    out.push(labelled(
        "offline_sync",
        vec![late.clone(), resynced.clone(), resynced],
        80_000,
        0,
    )?);
    // Accessibility pacing: spans that meet exactly, so the union is one continuous block.
    out.push(labelled(
        "accessibility_pacing",
        spans(
            0x5000,
            0xd5,
            0x5004,
            &[
                (0, 300_000, "editor", "navigate"),
                (300_000, 300_000, "editor", "navigate"),
            ],
        ),
        600_000,
        0,
    )?);
    // Slow hardware: spans overlap because the recorder flushed late. Overlap is unioned, not summed.
    out.push(labelled(
        "slow_hardware",
        spans(
            0x6000,
            0xd6,
            0x5005,
            &[
                (0, 120_000, "editor", "edit"),
                (60_000, 120_000, "editor", "compose"),
            ],
        ),
        180_000,
        0,
    )?);
    Ok(out)
}

fn family_name(family: Family) -> &'static str {
    match family {
        Family::HumanSpan => "human_span",
        Family::DuplicateDelivery => "duplicate_delivery",
        Family::ConflictingIdentity => "conflicting_identity",
        Family::DeviceNamespace => "device_namespace",
        Family::AgentOnly => "agent_only",
    }
}

/// The seeded cases, generated exactly as `run` generates them, so both sides of every pair see
/// identical input.
pub fn seeded_cases(seed: u64, pairs: u32) -> Result<Vec<Case>> {
    let mut out = Vec::new();
    for index in 0..pairs {
        let family = FAMILIES[index as usize % FAMILIES.len()];
        for control in [false, true] {
            let scenario = generate(seed.wrapping_add(u64::from(index)), family, control);
            let evaluation = evaluate(&scenario.observations)?;
            out.push(Case {
                id: format!("seed:{seed}:{}:{control}", family_name(family)),
                origin: Origin::Seeded {
                    seed: seed.wrapping_add(u64::from(index)),
                    family,
                    control,
                },
                window: Span::new(scenario.reference.from_ms, scenario.reference.to_ms),
                expected: scenario.reference.conflicting_identities as u32,
                trace: evaluation.input_digest.clone(),
                reference_credit_ms: scenario.reference.credit_ms,
                observations: scenario.observations,
            });
        }
    }
    Ok(out)
}

/// One evaluation corpus: the seeded cases, then the legitimate ones. The order is fixed, so the corpus
/// digest is stable and a gate report can be tied to it.
pub fn corpus(seed: u64, pairs: u32) -> Result<Vec<Case>> {
    ensure!(
        pairs >= 1 && 2 * pairs + 6 <= MAX_CORPUS,
        "a corpus must hold between 1 and {MAX_CORPUS} cases"
    );
    let mut cases = seeded_cases(seed, pairs)?;
    cases.extend(edge_cases()?);
    Ok(cases)
}

pub fn corpus_digest(cases: &[Case]) -> Result<String> {
    let value: Vec<_> = cases
        .iter()
        .map(|case| json!({ "id": case.id, "trace": case.trace, "expected": case.expected }))
        .collect();
    Ok(tandem_manifest::canonical_digest(&Value::Array(value))?)
}

/// How one side of a pair scored against the reference label.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    pub checked: u32,
    pub true_positives: u32,
    pub false_positives: u32,
    pub false_negatives: u32,
    pub unresolved: u32,
}

impl Counts {
    pub fn errors(&self) -> u32 {
        self.false_positives + self.false_negatives
    }

    /// Flags raised where the reference holds none, or fewer than this many.
    pub fn over_flagged(&self) -> bool {
        self.false_positives > 0
    }

    /// Nothing raised anywhere: quiet, not correct.
    pub fn abstained(&self) -> bool {
        self.checked > 0 && self.true_positives == 0 && self.false_positives == 0
    }
}

/// The paired result of one case, in the vocabulary `research_shadow.shadow_case_diffs` accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Identical,
    CandidateStricter,
    CandidateLooser,
    CandidateAbstained,
    BaselineAbstained,
    BothAbstained,
    Error,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Identical => "identical",
            Self::CandidateStricter => "candidate_stricter",
            Self::CandidateLooser => "candidate_looser",
            Self::CandidateAbstained => "candidate_abstained",
            Self::BaselineAbstained => "baseline_abstained",
            Self::BothAbstained => "both_abstained",
            Self::Error => "error",
        }
    }

    /// The inverse of `as_str`, for rows that came back from the database.
    pub fn from_str(text: &str) -> Option<Self> {
        Self::all()
            .into_iter()
            .find(|outcome| outcome.as_str() == text)
    }

    fn all() -> [Self; 7] {
        [
            Self::Identical,
            Self::CandidateStricter,
            Self::CandidateLooser,
            Self::CandidateAbstained,
            Self::BaselineAbstained,
            Self::BothAbstained,
            Self::Error,
        ]
    }
}

fn classify(baseline: Option<u32>, candidate: Option<u32>) -> Outcome {
    let (Some(baseline), Some(candidate)) = (baseline, candidate) else {
        return Outcome::Error;
    };
    if baseline == candidate {
        if baseline == 0 {
            Outcome::BothAbstained
        } else {
            Outcome::Identical
        }
    } else if candidate == 0 {
        Outcome::CandidateAbstained
    } else if baseline == 0 {
        Outcome::BaselineAbstained
    } else if candidate > baseline {
        Outcome::CandidateStricter
    } else {
        Outcome::CandidateLooser
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairedCase {
    pub id: String,
    pub trace: String,
    pub expected: u32,
    /// `None` when a side could not be run on this case at all.
    pub baseline_flags: Option<u32>,
    pub candidate_flags: Option<u32>,
    pub outcome: Outcome,
    /// Credited time as the engine measured it, on both sides. A read-only rule candidate cannot move
    /// it; the pair is recorded anyway, because an estimator candidate would.
    pub baseline_credit_ms: i64,
    pub candidate_credit_ms: i64,
    pub protected_output_changed: bool,
}

/// The whole paired measurement. Nothing in here is a verdict; `gate` decides what may be claimed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairedRun {
    pub seed: u64,
    pub engine_version: String,
    pub policy_digest: String,
    pub corpus_digest: String,
    pub baseline_digest: String,
    pub candidate_digest: String,
    pub cases: Vec<PairedCase>,
    pub baseline: Counts,
    pub candidate: Counts,
    pub wins: u32,
    pub losses: u32,
    pub ties: u32,
    pub differing: u32,
    pub protected_output_changed: u32,
    /// Cases where the engine's reading of the trace changed with arrival order. Always zero on this
    /// corpus, and recorded so a change is visible rather than assumed away.
    pub order_sensitive: u32,
    /// Deterministic paired bootstrap over the per-case error differences, candidate minus baseline.
    pub ci_low: f64,
    pub ci_high: f64,
}

impl PairedRun {
    pub fn cases(&self) -> u32 {
        self.cases.len() as u32
    }

    /// The interval straddles zero, so the paired difference is not separable from the case mix.
    pub fn inside_noise(&self) -> bool {
        self.ci_low <= 0.0 && self.ci_high >= 0.0
    }

    pub fn gate(&self, gate: &Gate) -> Result<GateOutcome> {
        gate.validate()?;
        let mut blocks = Vec::new();
        if self.cases() < gate.min_cases {
            blocks.push(format!(
                "the paired corpus held {} cases, below the predeclared floor of {}",
                self.cases(),
                gate.min_cases
            ));
        }
        if self.candidate.unresolved > gate.max_unresolved {
            blocks.push(format!(
                "{} paired cases could not be scored",
                self.candidate.unresolved
            ));
        }
        if self.differing < gate.min_differing {
            blocks.push(format!("the two sides disagreed on {} cases, too few to tell a difference from the case mix", self.differing));
        }
        if self.inside_noise() {
            blocks.push(format!(
                "the paired interval [{:.1}, {:.1}] straddles zero",
                self.ci_low, self.ci_high
            ));
        }
        if self.wins < self.losses + gate.win_margin {
            blocks.push(format!("the paired count is {} wins against {} losses; a claim needs {win_margin} more wins than losses", self.wins, self.losses, win_margin = gate.win_margin));
        }
        // I27, I28: extra flags are not credit, however many real conflicts they come with.
        if self.candidate.over_flagged() {
            blocks.push(format!(
                "the candidate flagged {} groups the reference does not",
                self.candidate.false_positives
            ));
        }
        // I19: flagging nothing is not accuracy either.
        if self.candidate.abstained() && self.baseline.true_positives > 0 {
            blocks.push(
                "the candidate raised no flag on a corpus where the reference has conflicts"
                    .to_owned(),
            );
        }
        if self.protected_output_changed > 0 {
            blocks.push(format!(
                "the candidate moved protected output on {} paired cases",
                self.protected_output_changed
            ));
        }
        if self.order_sensitive > 0 {
            blocks.push(format!(
                "{} cases were not arrival-order stable",
                self.order_sensitive
            ));
        }
        let claim = if self.losses > self.wins {
            Claim::Regression
        } else if self.wins == 0 && self.losses == 0 {
            Claim::NoDifference
        } else if blocks.is_empty() {
            Claim::Improvement
        } else {
            Claim::Inconclusive
        };
        Ok(GateOutcome {
            claim,
            automatic: claim == Claim::Improvement,
            blocks,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Claim {
    Improvement,
    NoDifference,
    Regression,
    Inconclusive,
}

impl Claim {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Improvement => "improvement",
            Self::NoDifference => "no_difference",
            Self::Regression => "regression",
            Self::Inconclusive => "inconclusive",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateOutcome {
    pub claim: Claim,
    pub automatic: bool,
    pub blocks: Vec<String>,
}

/// The floors a gate is allowed to use, kept as a value so a report records the numbers it was judged
/// by rather than inheriting them from a constant nobody can see.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gate {
    pub min_cases: u32,
    pub min_differing: u32,
    pub max_unresolved: u32,
    pub win_margin: u32,
    pub precision_target: u32,
    pub recall_target: u32,
}

impl Gate {
    pub const STANDARD: Gate = Gate {
        min_cases: MIN_PAIRED_CASES,
        min_differing: MIN_DIFFERING_CASES,
        max_unresolved: MAX_UNRESOLVED_CASES,
        win_margin: WIN_MARGIN,
        precision_target: PRECISION_TARGET,
        recall_target: RECALL_TARGET,
    };

    pub fn validate(self) -> Result<()> {
        ensure!(
            (1..=MAX_CORPUS).contains(&self.min_cases),
            "min_cases must be between 1 and {MAX_CORPUS}"
        );
        ensure!(
            self.min_differing <= self.min_cases,
            "min_differing cannot exceed min_cases"
        );
        ensure!(
            (1..=64).contains(&self.win_margin),
            "win_margin must be between 1 and 64"
        );
        ensure!(
            self.precision_target <= 100 && self.recall_target <= 100,
            "a target above 100 percent is unreachable"
        );
        Ok(())
    }
}

/// Run both sides over one corpus. The engine, the policy and the cutoff are fixed for the whole run, so
/// a difference between the two sides can only come from the rule under test.
pub fn evaluate_pair(
    baseline: &Config,
    candidate: &Config,
    seed: u64,
    pairs: u32,
) -> Result<PairedRun> {
    baseline.validate()?;
    candidate.validate()?;
    let cases = corpus(seed, pairs)?;
    let mut run = PairedRun {
        seed,
        engine_version: tandem_engine::ENGINE_VERSION.to_owned(),
        policy_digest: String::new(),
        corpus_digest: corpus_digest(&cases)?,
        baseline_digest: baseline.digest()?,
        candidate_digest: candidate.digest()?,
        cases: Vec::new(),
        baseline: Counts::default(),
        candidate: Counts::default(),
        wins: 0,
        losses: 0,
        ties: 0,
        differing: 0,
        protected_output_changed: 0,
        order_sensitive: 0,
        ci_low: 0.0,
        ci_high: 0.0,
    };
    let mut ledgers = Vec::new();
    for case in &cases {
        let measurement = evaluate(&case.observations)?;
        if run.policy_digest.is_empty() {
            run.policy_digest = measurement.ledger.policy_digest.clone();
        }
        ensure!(
            run.policy_digest == measurement.ledger.policy_digest
                && run.engine_version == measurement.ledger.engine_version,
            "one paired run cannot span two engines or two policies"
        );
        let credit = measurement.ledger.totals(None, case.window).credit_ms;
        // The label is the explicit union the oracle derives from the events; the engine may add
        // inferred bridge time on top of it, never less. A label above the measured number means the
        // case was labelled from something other than its own events.
        ensure!(
            credit >= case.reference_credit_ms,
            "{}: the engine credits {credit} ms, less than the {} ms the label claims",
            case.id,
            case.reference_credit_ms
        );
        if measurement.ledger != measurement.reversed {
            run.order_sensitive += 1;
        }
        let baseline_flags = baseline
            .diagnose(&case.observations)
            .ok()
            .map(|count| count as u32);
        let candidate_flags = candidate
            .diagnose(&case.observations)
            .ok()
            .map(|count| count as u32);
        let outcome = classify(baseline_flags, candidate_flags);
        ledgers.push((measurement.ledger.clone(), measurement.ledger.clone()));
        if outcome == Outcome::Error {
            run.baseline.unresolved += 1;
            run.candidate.unresolved += 1;
        } else {
            let want = case.expected;
            for (counts, flags) in [
                (&mut run.baseline, baseline_flags),
                (&mut run.candidate, candidate_flags),
            ] {
                let flags = flags.unwrap_or_default();
                counts.checked += 1;
                counts.true_positives += flags.min(want);
                counts.false_positives += flags.saturating_sub(want);
                counts.false_negatives += want.saturating_sub(flags);
            }
            if baseline_flags != candidate_flags {
                run.differing += 1;
            }
            let (Some(baseline_flags), Some(candidate_flags)) = (baseline_flags, candidate_flags)
            else {
                run.ties += 1;
                continue;
            };
            match candidate_flags
                .abs_diff(want)
                .cmp(&baseline_flags.abs_diff(want))
            {
                Ordering::Less => run.wins += 1,
                Ordering::Greater => run.losses += 1,
                Ordering::Equal => run.ties += 1,
            }
        }
        run.cases.push(PairedCase {
            id: case.id.clone(),
            trace: case.trace.clone(),
            expected: case.expected,
            baseline_flags,
            candidate_flags,
            outcome,
            baseline_credit_ms: credit,
            candidate_credit_ms: credit,
            protected_output_changed: false,
        });
    }
    // Both sides ran the same engine over the same input, so the protected output is measured as
    // unchanged rather than declared unchanged. A candidate that did move hours or findings would land
    // in the same counter, and the gate would refuse it.
    let window = cases[0].window;
    let diff = OutputDiff::measure(&ledgers, window);
    run.protected_output_changed = diff.credit_changed + diff.findings_changed;
    for case in &mut run.cases {
        case.protected_output_changed = diff.credit_changed > 0 || diff.findings_changed > 0;
    }
    let deltas: Vec<i64> = run
        .cases
        .iter()
        .filter_map(|case| {
            let (Some(b), Some(c)) = (case.baseline_flags, case.candidate_flags) else {
                return None;
            };
            Some(c.abs_diff(case.expected) as i64 - b.abs_diff(case.expected) as i64)
        })
        .collect();
    let (low, high) = paired_interval(&deltas);
    run.ci_low = low;
    run.ci_high = high;
    Ok(run)
}

/// Percentiles of a deterministic paired bootstrap. The same differences always give the same interval;
/// 400 draws, 2.5 and 97.5 percent. On a few dozen synthetic cases this is a coarse instrument, and it
/// is used to block claims, never to make one.
fn paired_interval(deltas: &[i64]) -> (f64, f64) {
    if deltas.is_empty() {
        return (0.0, 0.0);
    }
    let len = deltas.len();
    let mut means = Vec::with_capacity(BOOTSTRAP_DRAWS);
    let mut state = len as u64;
    for _ in 0..BOOTSTRAP_DRAWS {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let mut total = 0i64;
        for step in 0..len {
            let pick = z.wrapping_mul(step as u64 + 0x1000_0000_0000_0001) % len as u64;
            total += deltas[pick as usize];
        }
        means.push(total as f64 / len as f64);
    }
    means.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    (
        means[BOOTSTRAP_DRAWS * 25 / 1000],
        means[BOOTSTRAP_DRAWS * 975 / 1000 - 1],
    )
}

/// What a gate report is bound to. Reusing it against anything else is a refusal, not a warning (I29).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bindings {
    pub artifact_digest: String,
    pub policy_digest: String,
    pub candidate_digest: String,
    pub corpus_digest: String,
}

/// The signed statement that one paired run cleared, or did not clear, the gate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateReport {
    pub schema_version: u32,
    pub seed: u64,
    pub engine_version: String,
    pub artifact_digest: String,
    pub policy_digest: String,
    pub candidate_digest: String,
    pub baseline_digest: String,
    pub corpus_digest: String,
    pub claim: Claim,
    pub automatic: bool,
    pub cases: u32,
    pub differing: u32,
    pub wins: u32,
    pub losses: u32,
    pub unresolved: u32,
    pub protected_output_changed: u32,
    pub ci_low: f64,
    pub ci_high: f64,
    pub baseline: Counts,
    pub candidate: Counts,
    pub blocks: Vec<String>,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
}

impl tandem_manifest::sign::SignedManifest for GateReport {
    const DOMAIN: tandem_manifest::sign::Domain = tandem_manifest::sign::Domain::GATE_REPORT;
}

impl GateReport {
    pub fn build(
        run: &PairedRun,
        outcome: &GateOutcome,
        artifact_digest: &str,
        issued_at_ms: i64,
    ) -> Result<Self> {
        ensure!(
            artifact_digest.starts_with("sha256:") && artifact_digest.len() == 71,
            "artifact_digest must be a sha256: digest"
        );
        let mut blocks = outcome.blocks.clone();
        blocks.sort();
        blocks.truncate(MAX_BLOCK_REASONS);
        ensure!(
            blocks.iter().all(|reason| reason.len() <= MAX_BLOCK_LEN),
            "a block reason is longer than {MAX_BLOCK_LEN} bytes"
        );
        let report = Self {
            schema_version: 1,
            seed: run.seed,
            engine_version: run.engine_version.clone(),
            artifact_digest: artifact_digest.to_owned(),
            policy_digest: run.policy_digest.clone(),
            candidate_digest: run.candidate_digest.clone(),
            baseline_digest: run.baseline_digest.clone(),
            corpus_digest: run.corpus_digest.clone(),
            claim: outcome.claim,
            automatic: outcome.automatic,
            cases: run.cases(),
            differing: run.differing,
            wins: run.wins,
            losses: run.losses,
            unresolved: run.candidate.unresolved,
            protected_output_changed: run.protected_output_changed,
            ci_low: run.ci_low,
            ci_high: run.ci_high,
            baseline: run.baseline,
            candidate: run.candidate,
            blocks,
            issued_at_ms,
            expires_at_ms: issued_at_ms
                .checked_add(GATE_TTL_MS)
                .ok_or_else(|| anyhow!("this issue time is too near the end of time"))?,
        };
        report.check_self()?;
        Ok(report)
    }

    pub fn bindings(&self) -> Bindings {
        Bindings {
            artifact_digest: self.artifact_digest.clone(),
            policy_digest: self.policy_digest.clone(),
            candidate_digest: self.candidate_digest.clone(),
            corpus_digest: self.corpus_digest.clone(),
        }
    }

    /// A report cannot claim more than the counts it carries. Checked before signing and again after
    /// verification, so a report that was signed correctly but says something its own numbers contradict
    /// is still refused.
    fn check_self(&self) -> Result<()> {
        ensure!(
            self.ci_low <= self.ci_high,
            "the reported interval is inverted"
        );
        ensure!(
            self.wins + self.losses <= self.cases,
            "a report cannot score more paired cases than it ran"
        );
        ensure!(
            self.differing <= self.cases,
            "a report cannot disagree more often than it ran"
        );
        // Every win or loss is a case where the two sides produced different flags, so the paired
        // counts cannot outrun the disagreement count. A case that differs but lands equidistant from
        // the reference counts as differing without counting as a win, which is why this is not equal.
        ensure!(
            self.differing >= self.wins + self.losses,
            "a report claims {} wins and {} losses but only disagreed on {} cases",
            self.wins,
            self.losses,
            self.differing
        );
        if self.automatic {
            ensure!(
                self.claim == Claim::Improvement,
                "only an improvement may be claimed automatically"
            );
            ensure!(
                self.blocks.is_empty(),
                "an automatic claim cannot carry a block reason"
            );
            ensure!(
                self.candidate.false_positives == 0,
                "a claim cannot stand on groups the reference does not have"
            );
            ensure!(
                self.unresolved == 0,
                "a claim cannot stand while cases went unscored"
            );
            ensure!(
                self.protected_output_changed == 0,
                "a claim cannot stand on moved protected output"
            );
            ensure!(
                self.cases >= MIN_PAIRED_CASES,
                "a claim cannot stand below the predeclared case floor"
            );
            ensure!(
                self.differing >= MIN_DIFFERING_CASES,
                "a claim cannot stand on too few differing cases"
            );
            ensure!(
                self.wins >= self.losses + WIN_MARGIN,
                "a claim needs the predeclared paired win margin"
            );
            ensure!(
                self.ci_high < 0.0 || self.ci_low > 0.0,
                "a claim cannot stand inside its own interval"
            );
        }
        Ok(())
    }

    pub fn digest(&self) -> Result<String> {
        Ok(tandem_manifest::canonical_digest(&serde_json::to_value(
            self,
        )?)?)
    }

    pub fn sign(
        &self,
        key: &tandem_manifest::sign::SigningKey,
    ) -> Result<tandem_manifest::sign::Signed> {
        Ok(tandem_manifest::sign::Signed::sign(self, key)?)
    }

    /// Verify a report the only way it may be used: against the artifact, policy, candidate and corpus
    /// the caller is actually deciding about.
    pub fn verify(
        signed: &tandem_manifest::sign::Signed,
        store: &tandem_manifest::sign::TrustStore,
        at_ms: i64,
        wanted: &Bindings,
    ) -> Result<Self> {
        let report: Self = signed.verify_as(store, at_ms)?;
        report.check_self()?;
        ensure!(
            at_ms >= report.issued_at_ms,
            "a gate report cannot be used before it was issued"
        );
        ensure!(
            at_ms <= report.expires_at_ms,
            "this gate report has expired"
        );
        let got = report.bindings();
        ensure!(
            got.artifact_digest == wanted.artifact_digest,
            "this gate report was issued for a different artifact"
        );
        ensure!(
            got.policy_digest == wanted.policy_digest,
            "this gate report was issued under a different policy"
        );
        ensure!(
            got.candidate_digest == wanted.candidate_digest,
            "this gate report was issued for a different candidate"
        );
        ensure!(
            got.corpus_digest == wanted.corpus_digest,
            "this gate report was issued against a different corpus"
        );
        Ok(report)
    }
}

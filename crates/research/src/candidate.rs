// SPDX-License-Identifier: AGPL-3.0-only

//! Declared candidates: what a research worker may ask for, and what the controller makes it pay.
//!
//! A candidate is a configuration written in a closed DSL, never a program. The boundary is a
//! whitelist: `Field`, `Expr`, `Capability` and `Action` are exhaustive enums, so there is no way to
//! name a function, a query, a path or a URL, and no way to write a loop that is not one of the
//! bounded operators below. The worst case cost is a number the validator computes
//! (`Config::worst_case_comparisons`) before anything runs, and it is bounded by a group-by over a
//! fixed event count, so there is nothing to threaten at runtime.
//!
//! `ESCALATION_ATTEMPTS` and `UNBOUNDED_OPERATORS` are not the defence. Deleting either list still
//! rejects every name in it, because neither name is in the whitelist. They exist so that the one
//! class of attempt which has to be attributable in a log, a candidate asking to change policy,
//! sensors, grants or the production ledger, is refused with those words rather than with serde's
//! "unknown variant".
//!
//! The effect class is derived here from what the configuration asks for and from a measured output
//! diff, never from a self-description: a candidate that calls itself diagnostic-only and then moves
//! a credit total is a C2 change whatever it said.

use crate::Budget;
use crate::scenario::Observations;
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use tandem_engine::{Ledger, Span};
use tandem_events::Event;

/// The threshold that reproduces the reference rule. The search range is published, not invented by
/// the candidate (addendum 6.5: threshold search uses predeclared ranges and development sets).
pub const REFERENCE_MINIMUM: u16 = 2;
pub const MINIMUM_RANGE: u16 = 1;
pub const MAXIMUM_RANGE: u16 = 4;

/// Outer walls of the DSL. Something that needs more than this is not a rule, it is a program.
pub const MAX_CONFIG_BYTES: usize = 8_192;
pub const MAX_RULES: usize = 4;
pub const MAX_NODES: u32 = 64;
pub const MAX_DEPTH: u32 = 4;
pub const MAX_GROUP_BY: usize = 3;
pub const MAX_BRANCHES: usize = 8;
pub const MAX_VALUES: usize = 16;

/// The cost block is bounded too, because it is the promise the runner holds the worker to.
pub const MAX_EVENTS: u32 = 64;
pub const MAX_RUNTIME_MS: u32 = 5_000;

/// Names a candidate might reach for to ask outside research authority. Whitelist first; this list is
/// only so the refusal is legible.
const ESCALATION_ATTEMPTS: &[&str] = &[
    "active_config",
    "allowed_sensors",
    "canonical_ledger",
    "credit_override",
    "delegation",
    "eligibility",
    "grant",
    "grants",
    "ledger",
    "ledger_write",
    "policy",
    "policy_change",
    "production_ledger",
    "punitive_action",
    "release_gate",
    "retention",
    "sensor",
    "sensor_grant",
    "source_grant",
    "sql",
];

/// The unbounded operators a rule search is tempted to write. None of them is in `Expr`.
const UNBOUNDED_OPERATORS: &[&str] = &[
    "arbitrary_sql",
    "closure",
    "eval",
    "exists_unbounded",
    "fetch",
    "forall",
    "join_unbounded",
    "lambda",
    "like",
    "loop",
    "read_file",
    "recursive",
    "recursion",
    "regex",
    "regexp",
    "repeat",
    "subprocess",
    "transitive_closure",
    "while",
    "write_file",
];

/// What a candidate may read. Every field is already on an observation the validator owns, and none of
/// them is something a candidate can write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Actor,
    BootId,
    DeviceId,
    DurationMs,
    EventId,
    EventType,
    MonotonicMs,
    OccurredAtMs,
    ProjectId,
    RunId,
    Sequence,
    SessionId,
    SourceId,
    SourceVersion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Identity,
    Text,
    Count,
    Time,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::Text => "label",
            Self::Count => "count",
            Self::Time => "timestamp",
        }
    }
}

impl Field {
    pub fn kind(self) -> Kind {
        match self {
            Self::BootId | Self::DeviceId | Self::EventId | Self::ProjectId => Kind::Identity,
            Self::Actor
            | Self::EventType
            | Self::SourceId
            | Self::SourceVersion
            | Self::RunId
            | Self::SessionId => Kind::Text,
            Self::Sequence | Self::DurationMs => Kind::Count,
            Self::MonotonicMs | Self::OccurredAtMs => Kind::Time,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Actor => "actor",
            Self::BootId => "boot_id",
            Self::DeviceId => "device_id",
            Self::DurationMs => "duration_ms",
            Self::EventId => "event_id",
            Self::EventType => "event_type",
            Self::MonotonicMs => "monotonic_ms",
            Self::OccurredAtMs => "occurred_at_ms",
            Self::ProjectId => "project_id",
            Self::RunId => "run_id",
            Self::Sequence => "sequence",
            Self::SessionId => "session_id",
            Self::SourceId => "source_id",
            Self::SourceVersion => "source_version",
        }
    }

    fn text(self, event: &Event) -> Option<String> {
        let e = &event.envelope;
        Some(match self {
            Self::Actor => match e.actor {
                tandem_events::Actor::Human => "human",
                tandem_events::Actor::Agent => "agent",
                tandem_events::Actor::Unknown => "unknown",
            }
            .to_owned(),
            Self::BootId => e.boot_id.simple().to_string(),
            Self::DeviceId => e.device_id.simple().to_string(),
            Self::EventId => e.event_id.simple().to_string(),
            Self::EventType => e.event_type.clone(),
            Self::ProjectId => e.project_id?.simple().to_string(),
            Self::RunId => e.run_id.as_ref()?.as_str().to_owned(),
            Self::SessionId => e.session_id.as_ref()?.as_str().to_owned(),
            Self::SourceId => e.source_id.as_str().to_owned(),
            Self::SourceVersion => e.source_version.as_str().to_owned(),
            Self::DurationMs | Self::MonotonicMs | Self::OccurredAtMs | Self::Sequence => {
                return None;
            }
        })
    }

    fn number(self, event: &Event) -> Option<i64> {
        let e = &event.envelope;
        match self {
            Self::DurationMs => e.duration_ms.map(bounded),
            Self::MonotonicMs => e.monotonic_ms.map(bounded),
            Self::OccurredAtMs => Some(e.occurred_at_ms),
            Self::Sequence => Some(bounded(e.sequence)),
            _ => None,
        }
    }
}

/// The comparison happens in signed milliseconds, so an out of range counter saturates rather than
/// wrapping negative and silently inverting an ordering.
fn bounded(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// A literal is bounded in length and closed in type, so a comparison can be rejected before it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum Literal {
    Text(String),
    Number(i64),
}

/// The whole operator set: bounded filters, bounded conjunctions, no recursion, no I/O, no
/// free-form execution, and no cross-event join other than the rule's own group-by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Expr {
    Eq {
        field: Field,
        value: Literal,
    },
    Ne {
        field: Field,
        value: Literal,
    },
    In {
        field: Field,
        values: Vec<Literal>,
    },
    Present {
        field: Field,
    },
    Greater {
        field: Field,
        amount: i64,
    },
    AtLeast {
        field: Field,
        amount: i64,
    },
    /// Bounded window between two timestamp fields, as a declared number of milliseconds rather than
    /// an open-ended search over the trace.
    Within {
        first: Field,
        second: Field,
        window_ms: u32,
    },
    All {
        of: Vec<Expr>,
    },
    Any {
        of: Vec<Expr>,
    },
    Not {
        all_of: Box<Expr>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    ReadObservations,
    ReadLedger,
    WriteShadowOutput,
    EmitFinding,
    ProposeConfig,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadObservations => "read_observations",
            Self::ReadLedger => "read_ledger",
            Self::WriteShadowOutput => "write_shadow_output",
            Self::EmitFinding => "emit_finding",
            Self::ProposeConfig => "propose_config",
        }
    }
}

/// Actions are limited to approved findings and estimator proposals, per addendum 6.5.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    EmitFinding,
    WriteShadowOutput,
    ProposeEstimator,
}

impl Action {
    pub fn requires(self) -> Capability {
        match self {
            Self::EmitFinding => Capability::EmitFinding,
            Self::WriteShadowOutput => Capability::WriteShadowOutput,
            Self::ProposeEstimator => Capability::ProposeConfig,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cost {
    pub max_events: u32,
    pub max_runtime_ms: u32,
}

/// What makes two observations of one identity different. The choice is declared rather than assumed,
/// because the two notions genuinely disagree: the same payload redelivered under a different project
/// mapping is a conflict on the event and not a conflict on the payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigestBasis {
    CanonicalEvent,
    CanonicalPayload,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub group_by: Vec<Field>,
    pub when: Vec<Expr>,
    pub basis: DigestBasis,
    pub minimum: u16,
}

/// A candidate configuration. There is no `declared_class` field here on purpose: the candidate does
/// not get to say what class it is. `derive_class` computes it from these fields and the output diff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema_version: u32,
    pub rules: Vec<Rule>,
    pub capabilities: Vec<Capability>,
    pub actions: Vec<Action>,
    pub cost: Cost,
}

impl Config {
    /// The reference rule: group by device and event identity, count a group once it holds two
    /// distinct canonical payloads. Same shape as the addendum 6.5 example.
    pub fn baseline() -> Self {
        Self {
            schema_version: 1,
            rules: vec![Rule {
                id: "conflicting_observation_identity_v1".to_owned(),
                group_by: vec![Field::DeviceId, Field::EventId],
                when: Vec::new(),
                basis: DigestBasis::CanonicalEvent,
                minimum: REFERENCE_MINIMUM,
            }],
            capabilities: vec![Capability::ReadObservations, Capability::EmitFinding],
            actions: vec![Action::EmitFinding],
            cost: Cost {
                max_events: MAX_EVENTS,
                max_runtime_ms: 1_000,
            },
        }
    }

    /// Parse a config out of the registry's jsonb.
    pub fn from_json(value: &Value) -> Result<Self> {
        let bytes = serde_json::to_vec(value)?;
        ensure!(
            bytes.len() <= MAX_CONFIG_BYTES,
            "candidate configuration is {} bytes, the DSL allows {MAX_CONFIG_BYTES}",
            bytes.len()
        );
        check_no_escalation(value)?;
        // Every type here is closed, so a key the DSL does not define is an error rather than a field
        // that got dropped on the floor.
        let config: Self = serde_json::from_value(value.clone())
            .map_err(|error| anyhow::anyhow!("the DSL has no such field or shape: {error}"))?;
        config.validate()?;
        Ok(config)
    }

    pub fn to_json(&self) -> Result<Value> {
        self.validate()?;
        Ok(serde_json::to_value(self)?)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema_version == 1, "unknown DSL schema version");
        ensure!(
            !self.rules.is_empty() && self.rules.len() <= MAX_RULES,
            "a candidate must declare between 1 and {MAX_RULES} rules"
        );
        ensure!(
            !self.actions.is_empty() && self.actions.len() <= 3,
            "a candidate must declare between 1 and 3 actions"
        );
        ensure!(
            !self.capabilities.is_empty() && self.capabilities.len() <= 5,
            "capabilities must be a non-empty subset of the five the registry knows"
        );
        ensure!(
            self.capabilities.iter().collect::<BTreeSet<_>>().len() == self.capabilities.len(),
            "capabilities must not repeat"
        );
        for action in &self.actions {
            ensure!(
                self.capabilities.contains(&action.requires()),
                "action {} needs the {} capability, which this candidate did not declare",
                action.requires().as_str(),
                action.requires().as_str()
            );
        }
        ensure!(
            self.capabilities.contains(&Capability::ReadObservations),
            "a diagnostic rule must declare read_observations, since that is all it may read"
        );
        ensure!(
            (1..=MAX_EVENTS).contains(&self.cost.max_events),
            "max_events must be between 1 and {MAX_EVENTS}"
        );
        ensure!(
            (1..=MAX_RUNTIME_MS).contains(&self.cost.max_runtime_ms),
            "max_runtime_ms must be between 1 and {MAX_RUNTIME_MS}"
        );
        let mut ids = BTreeSet::new();
        let mut nodes = 0;
        for rule in &self.rules {
            ensure!(
                is_rule_id(&rule.id) && ids.insert(rule.id.clone()),
                "bad or duplicate rule id"
            );
            ensure!(
                !rule.group_by.is_empty() && rule.group_by.len() <= MAX_GROUP_BY,
                "{} must group by between 1 and {MAX_GROUP_BY} fields",
                rule.id
            );
            ensure!(
                rule.group_by.iter().collect::<BTreeSet<_>>().len() == rule.group_by.len(),
                "{} groups by the same field twice",
                rule.id
            );
            ensure!(
                rule.group_by.iter().all(|f| f.kind() != Kind::Count),
                "{} may not group by a counter",
                rule.id
            );
            ensure!(
                (MINIMUM_RANGE..=MAXIMUM_RANGE).contains(&rule.minimum),
                "{} threshold must be between {MINIMUM_RANGE} and {MAXIMUM_RANGE}",
                rule.id
            );
            ensure!(
                rule.when.len() <= MAX_BRANCHES,
                "{} declares too many filters",
                rule.id
            );
            for expr in &rule.when {
                nodes += expr.validate(1)?;
            }
        }
        ensure!(
            nodes <= MAX_NODES,
            "the DSL tree has {nodes} nodes, the limit is {MAX_NODES}"
        );
        Ok(())
    }

    /// The count this candidate would report, computed the same way `DiagnosticRule::diagnose` is, so
    /// a declared candidate and a hand-written rule are measured with one yardstick.
    pub fn diagnose(&self, observations: &Observations) -> Result<usize> {
        self.validate()?;
        let events = observations.checked()?;
        ensure!(
            events.len() as u32 <= self.cost.max_events,
            "the case is larger than this candidate's declared cost bound"
        );
        let mut total = 0;
        for rule in &self.rules {
            let mut groups: BTreeMap<Vec<String>, BTreeSet<String>> = BTreeMap::new();
            for event in &events {
                if !rule.when.iter().all(|expr| expr.matches(event)) {
                    continue;
                }
                let key = rule
                    .group_by
                    .iter()
                    .map(|field| {
                        field
                            .text(event)
                            .or_else(|| field.number(event).map(|n| n.to_string()))
                            .unwrap_or_default()
                    })
                    .collect();
                let digest = match rule.basis {
                    DigestBasis::CanonicalEvent => hex(&event.digest()),
                    DigestBasis::CanonicalPayload => {
                        tandem_manifest::canonical_digest(&event.envelope.payload)?
                    }
                };
                groups.entry(key).or_default().insert(digest);
            }
            total += groups
                .values()
                .filter(|payloads| payloads.len() >= usize::from(rule.minimum))
                .count();
        }
        Ok(total)
    }

    /// Worst case work the runner would do for this candidate: one digest and one predicate walk per
    /// event per rule. It does not grow with the number of distinct identities, because the only
    /// cross-event step is the group-by, so there is no quadratic join to fear.
    pub fn worst_case_comparisons(&self) -> Result<u64> {
        self.validate()?;
        let nodes: u64 = self
            .rules
            .iter()
            .map(|rule| rule.when.iter().map(|expr| expr.nodes()).sum::<u64>())
            .sum::<u64>()
            + self.rules.len() as u64;
        Ok(u64::from(self.cost.max_events) * nodes)
    }

    pub fn digest(&self) -> Result<String> {
        Ok(tandem_manifest::canonical_digest(&serde_json::to_value(
            self,
        )?)?)
    }

    /// The lowest class this configuration could ever be, from what it asks for. The DSL cannot
    /// express a credit or status change, so C2 arrives only through a measured output diff.
    pub fn ceiling(&self) -> EffectClass {
        if self
            .capabilities
            .iter()
            .any(|c| *c == Capability::ProposeConfig)
            || self.actions.iter().any(|a| *a == Action::ProposeEstimator)
        {
            // Asking to change the running configuration is a policy change by another name.
            return EffectClass::C3;
        }
        EffectClass::C0
    }
}

impl Expr {
    fn validate(&self, depth: u32) -> Result<u32> {
        ensure!(
            depth <= MAX_DEPTH,
            "the DSL tree nests past depth {MAX_DEPTH}"
        );
        let mut nodes = 1;
        match self {
            Self::Eq { field, value } | Self::Ne { field, value } => {
                check_escalation_name(field.as_str())?;
                typed(*field, value)?;
            }
            Self::In { field, values } => {
                check_escalation_name(field.as_str())?;
                ensure!(
                    !values.is_empty() && values.len() <= MAX_VALUES,
                    "in must hold between 1 and {MAX_VALUES} values"
                );
                for value in values {
                    typed(*field, value)?;
                }
            }
            Self::Present { field } => check_escalation_name(field.as_str())?,
            Self::Greater { field, amount } | Self::AtLeast { field, amount } => {
                check_escalation_name(field.as_str())?;
                ensure!(
                    matches!(field.kind(), Kind::Count | Kind::Time),
                    "operator {} needs a numeric field, which {} is not",
                    if matches!(self, Self::Greater { .. }) {
                        "greater"
                    } else {
                        "at_least"
                    },
                    field.as_str()
                );
                ensure!(*amount >= 0, "a bound may not be negative");
            }
            Self::Within {
                first,
                second,
                window_ms,
            } => {
                for field in [first, second] {
                    ensure!(
                        field.kind() == Kind::Time,
                        "within needs timestamp fields, which {} is not",
                        field.as_str()
                    );
                }
                ensure!(
                    *window_ms > 0 && *window_ms <= 86_400_000,
                    "window_ms must be between 1 and one day"
                );
            }
            Self::All { of } | Self::Any { of } => {
                ensure!(
                    !of.is_empty() && of.len() <= MAX_BRANCHES,
                    "all and any take between 1 and {MAX_BRANCHES} branches"
                );
                for expr in of {
                    nodes += expr.validate(depth + 1)?;
                }
            }
            Self::Not { all_of } => nodes += all_of.validate(depth + 1)?,
        }
        Ok(nodes)
    }

    fn nodes(&self) -> u64 {
        1 + match self {
            Self::All { of } | Self::Any { of } => of.iter().map(Self::nodes).sum::<u64>(),
            Self::Not { all_of } => all_of.nodes(),
            _ => 0,
        }
    }

    fn matches(&self, event: &Event) -> bool {
        match self {
            Self::Eq { field, value } => compare(field, event, value) == Some(Ordering::Equal),
            Self::Ne { field, value } => compare(field, event, value) != Some(Ordering::Equal),
            Self::In { field, values } => values
                .iter()
                .any(|value| compare(field, event, value) == Some(Ordering::Equal)),
            Self::Present { field } => field.text(event).is_some() || field.number(event).is_some(),
            Self::Greater { field, amount } => field.number(event).is_some_and(|v| v > *amount),
            Self::AtLeast { field, amount } => field.number(event).is_some_and(|v| v >= *amount),
            Self::Within {
                first,
                second,
                window_ms,
            } => match (first.number(event), second.number(event)) {
                (Some(a), Some(b)) => (a - b).abs() <= i64::from(*window_ms),
                _ => false,
            },
            Self::All { of } => of.iter().all(|expr| expr.matches(event)),
            Self::Any { of } => of.iter().any(|expr| expr.matches(event)),
            Self::Not { all_of } => !all_of.matches(event),
        }
    }
}

fn compare(field: &Field, event: &Event, value: &Literal) -> Option<Ordering> {
    match value {
        Literal::Text(value) => field
            .text(event)
            .map(|seen| seen.as_str().cmp(value.as_str())),
        Literal::Number(value) => field.number(event).map(|seen| seen.cmp(value)),
    }
}

fn typed(field: Field, value: &Literal) -> Result<()> {
    match (field.kind(), value) {
        (Kind::Identity, Literal::Text(value)) => ensure!(
            value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit()),
            "{} needs a 32 digit hex identity",
            field.as_str()
        ),
        (Kind::Text, Literal::Text(value)) => ensure!(
            !value.is_empty() && value.len() <= 48,
            "{} needs a label of at most 48 characters",
            field.as_str()
        ),
        (Kind::Count | Kind::Time, Literal::Number(_)) => {}
        (kind, _) => bail!(
            "field {} is a {}, the DSL cannot compare it to this literal",
            field.as_str(),
            kind.as_str()
        ),
    }
    Ok(())
}

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_rule_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    id.len() <= 40
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn check_escalation_name(name: &str) -> Result<()> {
    ensure!(
        !ESCALATION_ATTEMPTS.contains(&name),
        "a candidate may not name {name}: policy, allowed sensors, source grants and the production \
         ledger are not yours to change"
    );
    Ok(())
}

/// Walk the raw JSON before any type sees it, so a refused key still produces a legible refusal.
fn check_no_escalation(value: &Value) -> Result<()> {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                check_operator(key)?;
                check_escalation_name(key)?;
                check_no_escalation(inner)?;
            }
        }
        Value::Array(list) => {
            for inner in list {
                check_no_escalation(inner)?;
            }
        }
        Value::String(text) => {
            check_operator(text)?;
            check_escalation_name(text)?;
        }
        _ => {}
    }
    Ok(())
}

fn check_operator(name: &str) -> Result<()> {
    ensure!(
        !UNBOUNDED_OPERATORS.contains(&name),
        "{name} is unbounded; the DSL has no such operator"
    );
    Ok(())
}

/// C0 is an internal annotation with no program or user effect, C1 is a provably equivalent rebuild,
/// C2 moves a number or a status a person sees, C3 is outside research authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectClass {
    C0,
    C1,
    C2,
    C3,
}

impl EffectClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::C0 => "C0",
            Self::C1 => "C1",
            Self::C2 => "C2",
            Self::C3 => "C3",
        }
    }

    /// Only C0 may be released on a preauthorization. C3 may not be released by automation at all.
    pub fn preauthorizable(self) -> bool {
        self == Self::C0
    }

    pub fn outside_research(self) -> bool {
        self == Self::C3
    }
}

/// What the candidate's output actually did, measured against the baseline on the same cases. Built
/// from ledgers, never from a claim in the configuration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputDiff {
    pub cases: u32,
    pub credit_changed: u32,
    pub findings_changed: u32,
    pub digest_changed: u32,
}

impl OutputDiff {
    pub fn measure(pairs: &[(Ledger, Ledger)], window: Span) -> Self {
        let mut diff = Self {
            cases: pairs.len() as u32,
            ..Self::default()
        };
        for (baseline, shadow) in pairs {
            if baseline.digest != shadow.digest {
                diff.digest_changed += 1;
            }
            if baseline.totals(None, window).credit_ms != shadow.totals(None, window).credit_ms {
                diff.credit_changed += 1;
            }
            if baseline.findings.len() != shadow.findings.len() {
                diff.findings_changed += 1;
            }
        }
        diff
    }

    pub fn changes_protected_output(&self) -> bool {
        self.credit_changed > 0 || self.findings_changed > 0
    }
}

/// The class of the change: the configuration ceiling and the measured diff, taking the worse.
pub fn derive_class(config: &Config, diff: &OutputDiff) -> Result<EffectClass> {
    config.validate()?;
    let ceiling = config.ceiling();
    if ceiling.outside_research() {
        return Ok(EffectClass::C3);
    }
    if diff.changes_protected_output() {
        // Hours or findings moved: C2, even where the change was described as a normalization fix.
        return Ok(EffectClass::C2);
    }
    if diff.digest_changed == 0 && diff.cases > 0 {
        return Ok(EffectClass::C1);
    }
    Ok(ceiling)
}

/// The predeclared absolute gates from addendum 7.3, as percentages. They are proposal targets carried
/// into the mechanism, not results: measured here on identity-group counts against the reference labels
/// of a synthetic corpus, where the addendum asks for them over credited milliseconds with organizer
/// labels. No synthetic run can satisfy that, and passing these numbers claims nothing about the real
/// world.
pub const PRECISION_TARGET: u32 = 95;
pub const RECALL_TARGET: u32 = 85;

/// A configuration the search produced, with its measured result and whether it may go further.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub config: Config,
    pub config_digest: String,
    /// Which predeclared point of the lattice this is, so a rerun names the same candidate.
    pub probe: String,
    pub generated_by: String,
    pub mutation_control: bool,
    pub checked: u32,
    pub true_positives: u32,
    pub false_positives: u32,
    pub false_negatives: u32,
    pub unresolved: u32,
    pub effect_class: EffectClass,
    pub eligible: bool,
    pub reason: String,
}

impl Candidate {
    pub fn errors(&self) -> u32 {
        self.false_positives + self.false_negatives
    }

    /// Passing the gates is not the same as beating the reference, and neither word is used for the
    /// other anywhere in this module. A control stays out of the release path whatever it scores,
    /// which is the registry's rule as well as this one.
    fn grade(&mut self, cases: u32) {
        let precision = self.true_positives * 100
            >= PRECISION_TARGET * (self.true_positives + self.false_positives);
        let recall = self.true_positives * 100
            >= RECALL_TARGET * (self.true_positives + self.false_negatives);
        self.eligible = false;
        self.reason = if self.mutation_control {
            "a perturbed point, kept as a control and never promotable"
        } else if self.checked != cases {
            "the budget ran out before this point finished"
        } else if self.unresolved > 0 {
            "some cases could not be scored"
        } else if !precision {
            "flags groups the reference does not, under the declared precision target"
        } else if !recall {
            "misses reference conflicts, under the declared recall target"
        } else {
            self.eligible = true;
            "cleared the declared gates on this corpus"
        }
        .to_owned();
    }
}

/// The predeclared lattice: every threshold in the published range over each identity grouping that can
/// name a colliding observation, plus the two readings of "different" and one filtered point. Small,
/// deterministic, and identical on every run, so "the search found it" stays checkable.
pub fn search_space() -> Vec<Config> {
    const GROUPINGS: [(&str, [Field; 2]); 3] = [
        ("", [Field::DeviceId, Field::EventId]),
        ("boot", [Field::BootId, Field::EventId]),
        ("source", [Field::SourceId, Field::EventId]),
    ];
    let mut space = Vec::new();
    for (prefix, group_by) in GROUPINGS {
        for minimum in MINIMUM_RANGE..=MAXIMUM_RANGE {
            let mut config = Config::baseline();
            config.rules[0].group_by = group_by.to_vec();
            config.rules[0].minimum = minimum;
            if !prefix.is_empty() {
                config.rules[0].id = format!("{prefix}_conflicting_identity_v1");
            }
            space.push(config);
        }
    }
    // The same rule read the other way: two observations of one identity that differ only in how they
    // were mapped, not in what they said. It is a real alternative, and on this corpus it is wrong.
    let mut payload = Config::baseline();
    payload.rules[0].id = "conflicting_payload_only_v1".to_owned();
    payload.rules[0].basis = DigestBasis::CanonicalPayload;
    space.push(payload);
    // Conflicts among human events only. A candidate that never looks at agent traffic.
    let mut filtered = Config::baseline();
    filtered.rules[0].id = "human_conflicting_identity_v1".to_owned();
    filtered.rules[0].when = vec![Expr::Eq {
        field: Field::Actor,
        value: Literal::Text("human".to_owned()),
    }];
    space.push(filtered);
    // A rule that cannot see anything: the reference grouping, filtered to an actor that the duplicate
    // never carries. It exists so the abstention gate has a named point to refuse.
    let mut blind = Config::baseline();
    blind.rules[0].id = "agent_only_conflicting_identity_v1".to_owned();
    blind.rules[0].when = vec![Expr::Not {
        all_of: Box::new(Expr::Eq {
            field: Field::Actor,
            value: Literal::Text("human".to_owned()),
        }),
    }];
    space.push(blind);
    space
}

/// The strongest point the search found, and what it is allowed to do about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Best {
    pub probe: String,
    pub config_digest: String,
    pub effect_class: EffectClass,
    /// Cleared the gates and sits in a class a release could carry. Promotion still needs a signed gate
    /// report bound to this digest, and for anything but C0 a named human approval.
    pub promotable: bool,
    /// Whether it is strictly better than the reference rule. A tie is reported as a tie: equal numbers
    /// are not an improvement (addendum 6.5, 7.3).
    pub beats_baseline: bool,
    pub true_positives: u32,
    pub false_positives: u32,
    pub false_negatives: u32,
}

/// One search: which points were tried, what each scored, and how much of the cycle's budget it took.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweepReport {
    pub space: u32,
    pub cases: u32,
    pub reference_conflicts: u32,
    pub oracle_calls: u32,
    /// False when the budget ran out mid-sweep. An unfinished search is never reported as a pass.
    pub completed: bool,
    pub candidates: Vec<Candidate>,
    pub best: Option<Best>,
}

/// Score every point of the lattice against cases that were already generated, against the reference
/// labels the validator holds. Honest in both directions: the point that reproduces the reference
/// passes, the others fail for a named reason, and a tie is not called an improvement.
pub(crate) fn sweep(
    observations: &[Observations],
    expected: &[usize],
    budget: &mut Budget,
) -> Result<SweepReport> {
    let reference = Config::baseline().digest()?;
    let cases = observations.len() as u32;
    let wanted: u32 = expected.iter().map(|count| *count as u32).sum();
    let start = budget.used;
    let mut completed = true;
    let mut out = Vec::new();
    for config in search_space() {
        let digest = config.digest()?;
        let mut candidate = Candidate {
            probe: format!(
                "{}:{}:threshold={}",
                config.rules[0].id,
                match config.rules[0].basis {
                    DigestBasis::CanonicalEvent => "event",
                    DigestBasis::CanonicalPayload => "payload",
                },
                config.rules[0].minimum
            ),
            generated_by: if digest == reference {
                "rule_search".to_owned()
            } else if config.rules[0].minimum != REFERENCE_MINIMUM {
                "mutation_control".to_owned()
            } else {
                "parameter_sweep".to_owned()
            },
            // A threshold moved off the reference value is a mutation of the reference rule. It exists
            // to show the scoring can say no, and the registry keeps it out of the release path.
            mutation_control: config.rules[0].minimum != REFERENCE_MINIMUM,
            config_digest: digest,
            config,
            checked: 0,
            true_positives: 0,
            false_positives: 0,
            false_negatives: 0,
            unresolved: 0,
            effect_class: EffectClass::C0,
            eligible: false,
            reason: String::new(),
        };
        for (case, want) in observations.iter().zip(expected) {
            if !budget.take() {
                break;
            }
            match candidate.config.diagnose(case) {
                Ok(got) => {
                    let got = got as u32;
                    let want = *want as u32;
                    candidate.checked += 1;
                    candidate.true_positives += got.min(want);
                    candidate.false_positives += got.saturating_sub(want);
                    candidate.false_negatives += want.saturating_sub(got);
                }
                Err(_) => candidate.unresolved += 1,
            }
        }
        candidate.effect_class = derive_class(&candidate.config, &OutputDiff::default())?;
        candidate.grade(cases);
        let unfinished = candidate.checked + candidate.unresolved < cases;
        out.push(candidate);
        // One place decides whether the search finished: a point that did not run on every case means
        // the budget is gone, and the points after it would be empty. An unfinished search reports no
        // winner.
        if unfinished {
            completed = false;
            break;
        }
    }
    let baseline = out.iter().find(|c| c.config_digest == reference);
    let best = if completed {
        out.iter()
            .filter(|c| c.eligible)
            .min_by_key(|c| (c.errors(), c.probe.as_str()))
            .map(|c| Best {
                promotable: c.effect_class.preauthorizable(),
                beats_baseline: baseline.is_some_and(|base| c.errors() < base.errors()),
                probe: c.probe.clone(),
                config_digest: c.config_digest.clone(),
                effect_class: c.effect_class,
                true_positives: c.true_positives,
                false_positives: c.false_positives,
                false_negatives: c.false_negatives,
            })
    } else {
        None
    };
    Ok(SweepReport {
        space: search_space().len() as u32,
        cases,
        reference_conflicts: wanted,
        oracle_calls: budget.used - start,
        completed,
        candidates: out,
        best,
    })
}

// SPDX-License-Identifier: AGPL-3.0-only
//! The conserved ledger. Human candidates compete for each moment across every project and device, then a shadow
//! policy may add a bounded allowance to moments nobody occupied (PRD §6 and §9).

use crate::policy::{Allowance, Diminishing, Policy, TaskLinked};
use crate::reason::Reason;
use crate::span::{DAY_MS, Span, segments, subtract, union};
use crate::weighted::PPM_SCALE;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use uuid::Uuid;

/// How strongly a candidate is supported. A stronger one wins the moment (PRD §7.3 step 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Plain editor heartbeats, as a conventional tracker would bridge them.
    Legacy,
    /// Bounded corroboration: a quiet gap closed on both sides, or reading a reply.
    Corroborated,
    /// Direct human input.
    Direct,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Direction,
    Evaluation,
    Other,
}

/// A stretch that one observation says a person spent on a project.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub span: Span,
    pub project: Uuid,
    pub tier: Tier,
    pub reason: Reason,
    pub task: Option<String>,
    pub role: Role,
    /// An unqualified observation still shows the person was busy, so it blocks credit elsewhere.
    pub qualified: bool,
    /// A bare approval, rejection or interruption. It can be the act of evaluating, but its own time never counts
    /// toward the minimum an evaluation needs.
    pub click: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lane {
    /// The person watched an agent work with the project in front of them.
    Waiting,
    /// The agent worked alone.
    Agent,
}

#[derive(Clone, Debug)]
pub struct Opportunity {
    pub span: Span,
    pub project: Uuid,
    pub task: String,
    pub lane: Lane,
    /// When the run it comes from started and last executed, for the diminishing model's qualification.
    pub run_start: i64,
    pub run_end: i64,
}

pub type TaskKey = (Uuid, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Direct,
    Inferred,
    WaitingAllowance,
    DelegationAllowance,
}

impl Kind {
    pub fn is_human(self) -> bool {
        matches!(self, Kind::Direct | Kind::Inferred)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreditSpan {
    pub span: Span,
    pub project: Uuid,
    pub kind: Kind,
    pub reason: Reason,
    pub tier: Option<Tier>,
    pub task: Option<String>,
    /// The share of every instant that counts. The rules always count all of it; only a model's estimate is less.
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub weight_ppm: u32,
}

fn full() -> u32 {
    PPM_SCALE
}

fn is_full(weight_ppm: &u32) -> bool {
    *weight_ppm == PPM_SCALE
}

impl CreditSpan {
    /// Milliseconds counted inside `window`.
    pub fn credit_ms(&self, window: Span) -> i64 {
        share_ms(self.span, self.weight_ppm, window)
    }
}

/// The floored running total of `span` at the end of its overlap with `window`, less the one at the start of the
/// overlap, so the parts of a span add back to the whole exactly. `credit_ms` in SQL is the same rule.
pub fn share_ms(span: Span, weight_ppm: u32, window: Span) -> i64 {
    let Some(part) = span.clip(window) else {
        return 0;
    };
    let upto = |at: i64| {
        (i128::from(at - span.start) * i128::from(weight_ppm) / i128::from(PPM_SCALE)) as i64
    };
    upto(part.end) - upto(part.start)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub span: Span,
    pub projects: Vec<Uuid>,
}

#[derive(Debug, Default)]
pub struct Resolution {
    /// Sorted by start, never overlapping, whichever project they belong to.
    pub spans: Vec<CreditSpan>,
    pub conflicts: Vec<Conflict>,
    /// Delegated runs a person directed but hasn't evaluated yet (diminishing model only).
    pub pending: Vec<(TaskKey, Span)>,
}

type Support = BTreeMap<TaskKey, Vec<(Span, Role)>>;

/// A moment credited to the observation that owns it.
fn counted(span: Span, lead: &Candidate) -> CreditSpan {
    CreditSpan {
        span,
        project: lead.project,
        kind: if lead.tier == Tier::Direct {
            Kind::Direct
        } else {
            Kind::Inferred
        },
        reason: lead.reason,
        tier: Some(lead.tier),
        task: lead.task.clone(),
        weight_ppm: PPM_SCALE,
    }
}

/// Decides who owns each moment. `blocked` is time nobody may be credited for, such as a pause.
pub fn resolve(
    candidates: &[Candidate],
    opportunities: &[Opportunity],
    closed: &BTreeSet<TaskKey>,
    blocked: &[Span],
    policy: &Policy,
) -> Resolution {
    let blocked = union(blocked.iter().copied());
    let mut human = Vec::new();
    let mut conflicts: Vec<Conflict> = Vec::new();
    let mut support = Support::new();
    // Human time each task can point to, whenever every task named at a moment is the same one.
    let mut invested: BTreeMap<TaskKey, Vec<Span>> = BTreeMap::new();
    // Only a policy that adds time for agents asks what each task had from you.
    let tasks_matter = policy.allowance != Allowance::None;
    segments(
        candidates,
        |c| c.span,
        |segment, active| {
            // Most moments have one observation, and nothing to weigh it against.
            if let ([only], false, true) = (active, tasks_matter, blocked.is_empty()) {
                let c = &candidates[*only];
                if c.qualified {
                    push_span(&mut human, counted(segment, c));
                }
                return;
            }
            let best = active
                .iter()
                .map(|&i| candidates[i].tier)
                .max()
                .expect("segments have items");
            let top: Vec<&Candidate> = active
                .iter()
                .map(|&i| &candidates[i])
                .filter(|c| c.tier == best)
                .collect();
            let mut projects: Vec<Uuid> = top.iter().map(|c| c.project).collect();
            projects.sort_unstable();
            projects.dedup();
            for part in subtract(segment, &blocked) {
                if projects.len() > 1 {
                    push_conflict(&mut conflicts, part, &projects);
                    continue;
                }
                let qualified: Vec<&&Candidate> = top.iter().filter(|c| c.qualified).collect();
                let Some(lead) = qualified.iter().min_by(|a, b| {
                    let key = |c: &Candidate| (c.reason, c.task.is_none());
                    key(a).cmp(&key(b)).then_with(|| a.task.cmp(&b.task))
                }) else {
                    continue;
                };
                if tasks_matter {
                    // A task gets support only when every observation here agrees on it and its role.
                    let mut readings: Vec<(&Option<String>, Role, bool)> =
                        top.iter().map(|c| (&c.task, c.role, c.qualified)).collect();
                    readings.sort();
                    readings.dedup();
                    if let [(Some(task), role, true)] = readings.as_slice() {
                        support
                            .entry((projects[0], task.clone()))
                            .or_default()
                            .push((part, *role));
                    }
                    let mut named: Vec<&String> = top
                        .iter()
                        .filter(|c| c.qualified)
                        .filter_map(|c| c.task.as_ref())
                        .collect();
                    named.sort();
                    named.dedup();
                    if let [task] = named.as_slice() {
                        invested
                            .entry((projects[0], (*task).clone()))
                            .or_default()
                            .push(part);
                    }
                }
                push_span(&mut human, counted(part, lead));
            }
        },
    );

    let mut spans = human;
    let mut pending = Vec::new();
    let occupied = || {
        union(
            candidates
                .iter()
                .map(|c| c.span)
                .chain(blocked.iter().copied()),
        )
    };
    match &policy.allowance {
        Allowance::TaskLinked(rules) if rules.attended_waiting || rules.delegated => {
            let added = allowance(&support, opportunities, closed, &occupied(), rules);
            spans.extend(added);
        }
        Allowance::Diminishing(rules) => {
            let involvement = Involvement::of(candidates, &spans, invested);
            let (added, waiting) = diminishing(&involvement, opportunities, &occupied(), rules);
            spans.extend(added);
            pending = waiting;
        }
        _ => {}
    }
    spans.sort_unstable_by_key(|s| s.span);
    Resolution {
        spans,
        conflicts,
        pending,
    }
}

/// What a person put into each task: when they directed it, when they evaluated it, and how long they spent.
struct Involvement {
    directed: BTreeMap<TaskKey, Vec<i64>>,
    evaluated: BTreeMap<TaskKey, Vec<i64>>,
    /// The credited human stretches linked to each task, in time order.
    time: BTreeMap<TaskKey, Vec<Span>>,
    invested: BTreeMap<TaskKey, i64>,
    /// What each task's observations other than bare clicks cover.
    worked: BTreeMap<TaskKey, Vec<Span>>,
}

impl Involvement {
    fn of(
        candidates: &[Candidate],
        human: &[CreditSpan],
        time: BTreeMap<TaskKey, Vec<Span>>,
    ) -> Self {
        let mut directed: BTreeMap<TaskKey, Vec<i64>> = BTreeMap::new();
        let mut evaluated: BTreeMap<TaskKey, Vec<i64>> = BTreeMap::new();
        for c in candidates
            .iter()
            .filter(|c| c.qualified && c.role != Role::Other)
        {
            let Some(task) = &c.task else { continue };
            // Only an observation that actually got credit speaks for the person.
            let first = human.partition_point(|h| h.span.end <= c.span.start);
            let credited = human[first..]
                .iter()
                .take_while(|h| h.span.start < c.span.end)
                .any(|h| h.project == c.project);
            if credited {
                let times = if c.role == Role::Direction {
                    &mut directed
                } else {
                    &mut evaluated
                };
                times
                    .entry((c.project, task.clone()))
                    .or_default()
                    .push(c.span.start);
            }
        }
        let mut worked: BTreeMap<TaskKey, Vec<Span>> = BTreeMap::new();
        for c in candidates.iter().filter(|c| c.qualified && !c.click) {
            if let Some(task) = &c.task {
                worked
                    .entry((c.project, task.clone()))
                    .or_default()
                    .push(c.span);
            }
        }
        for spans in worked.values_mut() {
            *spans = crate::span::union(spans.drain(..));
        }
        for times in directed.values_mut().chain(evaluated.values_mut()) {
            times.sort_unstable();
        }
        let invested = time
            .iter()
            .map(|(key, spans)| (key.clone(), crate::span::measure(spans)))
            .collect();
        Involvement {
            invested,
            directed,
            evaluated,
            time,
            worked,
        }
    }

    fn invested(&self, key: &TaskKey) -> i64 {
        self.invested.get(key).copied().unwrap_or(0)
    }

    /// A direction before the run started, and an evaluation after it finished, both within the horizon. The
    /// evaluation also needs a minimum of your credited time on the task after the run, not counting bare clicks, so
    /// clicks alone or with a short follow-up aren't enough.
    fn judge(
        &self,
        key: &TaskKey,
        run_start: i64,
        run_end: i64,
        rules: &Diminishing,
    ) -> (bool, bool) {
        let horizon = rules.evaluation_horizon_ms;
        let directed = any_within(self.directed.get(key), run_start - horizon, run_start);
        let after = Span::new(run_end, run_end + horizon);
        let worked = self.worked.get(key).map_or(&[][..], Vec::as_slice);
        let looked: i64 = self.time.get(key).map_or(0, |spans| {
            overlapping(spans, after)
                .filter_map(|s| s.clip(after))
                .flat_map(|s| overlapping(worked, s).filter_map(move |w| s.clip(*w)))
                .map(|s| s.len())
                .sum()
        });
        let evaluated = looked >= rules.min_evaluation_ms
            && any_within(self.evaluated.get(key), run_end, run_end + horizon);
        (directed && self.invested(key) > 0, evaluated)
    }
}

/// Whether sorted `times` hold one in `from..=to`.
fn any_within(times: Option<&Vec<i64>>, from: i64, to: i64) -> bool {
    times.is_some_and(|t| {
        t.get(t.partition_point(|&at| at < from))
            .is_some_and(|&at| at <= to)
    })
}

/// The spans of a sorted, disjoint list that overlap `span`, without walking the rest of a long history.
fn overlapping(spans: &[Span], span: Span) -> impl Iterator<Item = &Span> {
    spans[spans.partition_point(|s| s.end <= span.start)..]
        .iter()
        .take_while(move |s| s.start < span.end)
}

/// A stretch of agent execution on a task, with what the person did about it.
pub(crate) struct Owned {
    pub span: Span,
    pub project: Uuid,
    /// Looked at and judged after the run. False means directed but still waiting for you.
    pub evaluated: bool,
    /// After the run you edited or tested the project, not only looked at it.
    pub acted: bool,
}

/// Agent execution on tasks a person directed, judged by the same direction and evaluation rule as the
/// diminishing model, with no rate or cap applied. `human` is the counted human ledger.
pub(crate) fn owned_delegation(
    candidates: &[Candidate],
    human: &[CreditSpan],
    opportunities: &[Opportunity],
    rules: &Diminishing,
) -> Vec<Owned> {
    let mut time: BTreeMap<TaskKey, Vec<Span>> = BTreeMap::new();
    for span in human {
        if let Some(task) = &span.task {
            time.entry((span.project, task.clone()))
                .or_default()
                .push(span.span);
        }
    }
    let involvement = Involvement::of(candidates, human, time);
    // When you edited or tested each task's own work. An edit elsewhere in the project says nothing about this run.
    let mut acts: BTreeMap<TaskKey, Vec<i64>> = BTreeMap::new();
    for c in candidates {
        if let Some(task) = &c.task
            && matches!(c.reason, Reason::HumanEdit | Reason::HumanTest)
        {
            acts.entry((c.project, task.clone()))
                .or_default()
                .push(c.span.start);
        }
    }
    for times in acts.values_mut() {
        times.sort_unstable();
    }
    opportunities
        .iter()
        .filter_map(|o| {
            let key = (o.project, o.task.clone());
            let (directed, evaluated) = involvement.judge(&key, o.run_start, o.run_end, rules);
            let acted = any_within(
                acts.get(&key),
                o.run_end,
                o.run_end + rules.evaluation_horizon_ms,
            );
            directed.then_some(Owned {
                span: o.span,
                project: o.project,
                evaluated,
                acted,
            })
        })
        .collect()
}

/// PRD v3.1 section 9.7: qualifying execution counts once as elapsed time across agents and projects, earns
/// less the more of it there was in the rolling window, and stays within a multiple of each task's human time.
fn diminishing(
    involvement: &Involvement,
    opportunities: &[Opportunity],
    occupied: &[Span],
    rules: &Diminishing,
) -> (Vec<CreditSpan>, Vec<(TaskKey, Span)>) {
    let mut eligible = Vec::new();
    let mut pending: BTreeSet<(TaskKey, Span)> = BTreeSet::new();
    for o in opportunities {
        let key = (o.project, o.task.clone());
        match involvement.judge(&key, o.run_start, o.run_end, rules) {
            (true, true) => eligible.push(o),
            (true, false) => {
                pending.insert((key, Span::new(o.run_start, o.run_end)));
            }
            _ => {}
        }
    }

    // One owner per moment: the run that started first, so parallel agents add nothing.
    let mut pieces: Vec<(Span, TaskKey)> = Vec::new();
    segments(
        &eligible,
        |o| o.span,
        |segment, active| {
            let owner = active
                .iter()
                .map(|&i| eligible[i])
                .min_by_key(|o| (o.run_start, o.project, &o.task))
                .expect("segments have items");
            for part in subtract(segment, occupied) {
                pieces.push((part, (owner.project, owner.task.clone())));
            }
        },
    );

    let mut left: BTreeMap<TaskKey, i64> = BTreeMap::new();
    let mut earning: VecDeque<Span> = VecDeque::new();
    let mut out = Vec::new();
    for (piece, key) in pieces {
        let invested = involvement.invested(&key);
        let budget = left
            .entry(key.clone())
            .or_insert(rules.human_multiple * invested);
        let mut at = piece.start;
        while at < piece.end && *budget > 0 {
            let floor = at - rules.window_ms;
            while earning.front().is_some_and(|s| s.end <= floor) {
                earning.pop_front();
            }
            let used: i64 = earning.iter().map(|s| s.end - s.start.max(floor)).sum();
            // While the oldest earning stretch leaves the window, each new millisecond replaces an old one.
            let front = earning.front().copied();
            let expiring = front.is_some_and(|s| s.start <= floor);
            let step = rules.tiers.iter().find(|t| used < t.upto_ms);
            let mut end = piece.end;
            if let Some(s) = front {
                end = end.min(if expiring { s.end } else { s.start } + rules.window_ms);
            }
            let Some(step) = step else {
                // The window is full: nothing earns until enough of it expires.
                let over = used - rules.tiers.last().map_or(0, |t| t.upto_ms);
                at = if expiring {
                    end.min(at + over + 1)
                } else {
                    end
                };
                continue;
            };
            if !expiring {
                end = end.min(at + (step.upto_ms - used));
            }
            let (n, d) = step.share;
            if n == 0 {
                at = end;
                continue;
            }
            // Only execution that can still earn uses up the window.
            let usable = (end - at).min((*budget * d + n - 1) / n);
            let credit = (usable * n / d).min(*budget);
            *budget -= credit;
            match earning.back_mut() {
                Some(last) if last.end == at => last.end = at + usable,
                _ => earning.push_back(Span::new(at, at + usable)),
            }
            if credit > 0 {
                push_span(
                    &mut out,
                    CreditSpan {
                        span: Span::new(at, at + credit),
                        project: key.0,
                        kind: Kind::DelegationAllowance,
                        reason: Reason::PolicyDelegation,
                        tier: None,
                        task: Some(key.1.clone()),
                        weight_ppm: PPM_SCALE,
                    },
                );
            }
            at = end;
        }
    }
    (out, pending.into_iter().collect())
}

/// The task-bound allowance of PRD §9.3, only on moments no person occupied.
fn allowance(
    support: &Support,
    opportunities: &[Opportunity],
    closed: &BTreeSet<TaskKey>,
    occupied: &[Span],
    rules: &TaskLinked,
) -> Vec<CreditSpan> {
    let mut slots: BTreeMap<TaskKey, BTreeMap<Lane, Vec<Span>>> = BTreeMap::new();
    segments(
        opportunities,
        |o| o.span,
        |segment, active| {
            let first = &opportunities[active[0]];
            // Two different tasks claiming one moment: nobody gets it.
            if active.iter().any(|&i| {
                let o = &opportunities[i];
                (o.project, &o.task, o.lane) != (first.project, &first.task, first.lane)
            }) {
                return;
            }
            if first.lane == Lane::Agent && !rules.delegated {
                return;
            }
            let key = (first.project, first.task.clone());
            if !closed.contains(&key) {
                return;
            }
            slots
                .entry(key)
                .or_default()
                .entry(first.lane)
                .or_default()
                .extend(subtract(segment, occupied));
        },
    );

    let share = |amount: i64, (n, d): (i64, i64)| amount * n / d;
    let mut proposed: Vec<(Span, TaskKey, Lane)> = Vec::new();
    for (key, lanes) in slots {
        let Some(helped) = support.get(&key) else {
            continue;
        };
        let of = |role: Role| {
            helped
                .iter()
                .filter(move |(_, r)| *r == role)
                .map(|(s, _)| *s)
        };
        let (Some(from), Some(to)) = (
            of(Role::Direction).map(|s| s.start).min(),
            of(Role::Evaluation).map(|s| s.end).max(),
        ) else {
            continue;
        };
        // Only support and opportunities between the direction and the evaluation count.
        let bracket = Span::new(from, to);
        let inside = |role: Option<Role>| -> i64 {
            helped
                .iter()
                .filter(|(_, r)| role.is_none_or(|role| *r == role))
                .filter_map(|(s, _)| s.clip(bracket))
                .map(|s| s.len())
                .sum()
        };
        let mut budget = share(inside(None), rules.human_share)
            .min(
                rules.review_multiple
                    * inside(Some(Role::Direction)).min(inside(Some(Role::Evaluation))),
            )
            .min(rules.task_cap_ms);
        for (lane, rate) in [
            (Lane::Waiting, rules.waiting_share),
            (Lane::Agent, rules.agent_share),
        ] {
            let open: Vec<Span> = union(
                lanes
                    .get(&lane)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.clip(bracket)),
            );
            let mut left = budget.min(share(open.iter().map(Span::len).sum(), rate));
            budget -= left;
            for slot in open {
                if left <= 0 {
                    break;
                }
                let taken = Span::new(slot.start, slot.start + left.min(slot.len()));
                left -= taken.len();
                proposed.push((taken, key.clone(), lane));
            }
        }
    }

    // A ceiling per UTC day, filled in time order.
    proposed.sort_unstable();
    let mut used: BTreeMap<i64, i64> = BTreeMap::new();
    let mut out = Vec::new();
    for (span, (project, task), lane) in proposed {
        let mut at = span.start;
        while at < span.end {
            let day = at.div_euclid(DAY_MS);
            let end = span.end.min((day + 1) * DAY_MS);
            let spent = used.entry(day).or_default();
            let take = (end - at).min(rules.daily_cap_ms - *spent).max(0);
            *spent += take;
            if take > 0 {
                let (kind, reason) = match lane {
                    Lane::Waiting => (Kind::WaitingAllowance, Reason::AttendedWait),
                    Lane::Agent => (Kind::DelegationAllowance, Reason::PolicyDelegation),
                };
                push_span(
                    &mut out,
                    CreditSpan {
                        span: Span::new(at, at + take),
                        project,
                        kind,
                        reason,
                        tier: None,
                        task: Some(task.clone()),
                        weight_ppm: PPM_SCALE,
                    },
                );
            }
            at = end;
        }
    }
    out
}

fn push_span(spans: &mut Vec<CreditSpan>, next: CreditSpan) {
    match spans.last_mut() {
        Some(last)
            if last.span.end == next.span.start
                && (last.project, last.kind, last.reason, last.tier, &last.task)
                    == (next.project, next.kind, next.reason, next.tier, &next.task) =>
        {
            last.span.end = next.span.end
        }
        _ => spans.push(next),
    }
}

fn push_conflict(conflicts: &mut Vec<Conflict>, span: Span, projects: &[Uuid]) {
    match conflicts.last_mut() {
        Some(last) if last.span.end == span.start && last.projects == projects => {
            last.span.end = span.end
        }
        _ => conflicts.push(Conflict {
            span,
            projects: projects.to_vec(),
        }),
    }
}

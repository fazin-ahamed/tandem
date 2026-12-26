// SPDX-License-Identifier: AGPL-3.0-only
//! Run with cargo run -p tandem-engine --example context_shadow -- --synthetic
mod guard;
mod receipts;
#[cfg(test)]
mod returns;

use guard::{Binding, Epoch, Evidence, Sample, Scope, Surface};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tandem_engine::{DAY_MS, Ledger, Policy, Span, compute};
use tandem_events::{EDITOR_TYPING_MS, Event};
use uuid::Uuid;

const DAY: i64 = 20_700 * DAY_MS;
const END: i64 = DAY + 150_000;
const WINDOW: Span = Span {
    start: DAY,
    end: END,
};
const A: Uuid = Uuid::from_u128(10);
const B: Uuid = Uuid::from_u128(11);
const EPOCH: Epoch = Epoch {
    grant: 1,
    device: Uuid::from_u128(7),
    boot: Uuid::from_u128(8),
    instance: 1,
};
const REVIEW: Scope = Scope {
    project: A,
    task: Some(1),
    surface: Surface::Review,
};
const DOCS: Scope = Scope {
    surface: Surface::Research,
    ..REVIEW
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Edit,
    FinalRead,
    Research,
    OtherDocs,
    Quiet,
    Away,
    Terminal,
    Parallel,
    Locked,
    Missing,
    Agent,
    Accessible,
}
use Case::*;
const CASES: [Case; 12] = [
    Edit, FinalRead, Research, OtherDocs, Quiet, Away, Terminal, Parallel, Locked, Missing, Agent,
    Accessible,
];

#[derive(Default)]
struct Trace(Vec<Event>);

impl Trace {
    fn push(
        &mut self,
        at: i64,
        project: Uuid,
        source: &str,
        kind: &str,
        duration: Option<i64>,
        payload: Value,
    ) {
        let n = self.0.len() as u64 + 1;
        let actor = match kind {
            "presence.change" => "unknown",
            "agent.run.start" | "agent.run.end" => "agent",
            _ => "human",
        };
        let mut event = json!({
            "schema_version":1,"event_id":Uuid::from_u128(n as u128),
            "device_id":EPOCH.device,"boot_id":EPOCH.boot,"source_id":source,
            "source_version":"test","sequence":n,"event_type":kind,
            "actor":actor,"actor_basis":"observed_interaction","project_id":project,
            "project_basis":"local_root","occurred_at_ms":DAY+at,
            "duration_ms":duration,"payload":payload,
        });
        if source == "claude" {
            event["root_task_id"] = json!("t-1");
        }
        if actor == "agent" {
            event["run_id"] = json!("r-1");
        }
        self.0.push(Event::parse(&event).unwrap());
    }

    fn span(&mut self, interval: Span, project: Uuid, source: &str, surface: &str, activity: &str) {
        let mut at = interval.start;
        while at < interval.end {
            let n = (interval.end - at).min(i64::from(EDITOR_TYPING_MS));
            self.push(
                at,
                project,
                source,
                "human.activity.span",
                Some(n),
                json!({"surface":surface,"activity":activity}),
            );
            at += n;
        }
    }
}

fn binding(scope: Scope) -> Binding {
    Binding {
        epoch: EPOCH,
        scope: Some(scope),
        monotonic: Span::new(0, END - DAY),
        utc_start: DAY,
    }
}
fn sample(span: Span, evidence: Evidence) -> Sample {
    Sample {
        epoch: EPOCH,
        version: 1,
        occurrence: 1,
        monotonic: span,
        utc_end: DAY + span.end,
        evidence,
    }
}

fn fixture(case: Case, seconds: i64) -> (Trace, Trace, Binding, Sample) {
    let interval = Span::new(85_000, 85_000 + 1000 * seconds);
    let mut trace = Trace::default();
    trace.push(
        20_000,
        A,
        "claude",
        "human.prompt.submit",
        None,
        json!({"turn_id":"turn","typed_ms":20_000}),
    );
    trace.push(
        20_000,
        A,
        "claude",
        "agent.run.start",
        None,
        json!({"harness":"claude"}),
    );
    trace.push(
        if case == Agent { 145_000 } else { 85_000 },
        A,
        "claude",
        "agent.run.end",
        None,
        json!({"status":"completed","visible_words":230}),
    );
    match case {
        Edit => trace.span(interval, A, "vscode", "editor", "edit"),
        Parallel => trace.span(interval, B, "vscode", "editor", "edit"),
        Research => trace.span(
            Span::new(interval.end + 15_000, interval.end + 25_000),
            A,
            "vscode",
            "editor",
            "edit",
        ),
        Locked => trace.push(
            interval.start,
            A,
            "device",
            "presence.change",
            None,
            json!({"state":"lock"}),
        ),
        _ => {}
    }
    let mut generic = Trace(trace.0.clone());
    match case {
        Research | OtherDocs => generic.span(interval, A, "browser", "research", "read"),
        FinalRead | Terminal | Locked => generic.span(interval, A, "presence", "other", "other"),
        _ => {}
    }
    let scope = if matches!(case, Research | OtherDocs) {
        DOCS
    } else {
        REVIEW
    };
    let evidence = match case {
        Research | FinalRead => Evidence::Measured(scope),
        OtherDocs | Terminal => Evidence::Unbound,
        Quiet | Away | Agent => Evidence::Foreground,
        Locked => Evidence::Interrupted,
        Accessible => Evidence::DeviceInput,
        Edit | Parallel | Missing => Evidence::Unavailable,
    };
    let mut b = binding(scope);
    if !matches!(evidence, Evidence::Measured(_)) {
        b.scope = None;
    }
    (trace, generic, b, sample(interval, evidence))
}

type Label = (Span, Uuid);

// Labels are specified separately from both the recorder observations and the predictions.
fn truth(case: Case, seconds: i64) -> Vec<Label> {
    let mut labels = vec![(Span::new(DAY, DAY + 20_000), A)];
    let end = DAY + 85_000 + 1000 * seconds;
    match case {
        Edit | FinalRead | Research | Quiet | Accessible => {
            labels.push((Span::new(DAY + 85_000, end), A))
        }
        OtherDocs | Parallel => labels.push((Span::new(DAY + 85_000, end), B)),
        _ => {}
    }
    if case == Research {
        labels.push((Span::new(end + 15_000, end + 25_000), A));
    }
    labels
}

fn labels(ledger: &Ledger) -> Vec<Label> {
    assert!(
        ledger
            .spans
            .windows(2)
            .all(|w| w[0].span.end <= w[1].span.start)
    );
    ledger
        .spans
        .iter()
        .map(|c| {
            assert!(c.kind.is_human());
            assert_eq!(c.span.len(), c.credit_ms(WINDOW));
            (c.span, c.project)
        })
        .collect()
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
struct Metrics {
    correct: i64,
    missed: i64,
    outside: i64,
    wrong: i64,
}

impl Metrics {
    fn record(&mut self, truth: &[Label], prediction: &[Label]) {
        let mut correct = 0;
        let mut outside = 0;
        let mut wrong = 0;
        let mut spans = prediction.to_vec();
        spans.sort_unstable();
        assert!(spans.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        for (span, project) in spans {
            outside += span.len();
            for &(expected, id) in truth {
                if let Some(part) = expected.clip(span) {
                    outside -= part.len();
                    if project == id {
                        correct += part.len();
                    } else {
                        wrong += part.len();
                    }
                }
            }
        }
        self.correct += correct;
        self.missed += truth.iter().map(|x| x.0.len()).sum::<i64>() - correct;
        self.outside += outside;
        self.wrong += wrong;
    }
}

#[derive(Default)]
struct Report {
    metrics: [Metrics; 4],
    agent_wall_ms: i64,
    added: BTreeMap<Surface, i64>,
    coverage: BTreeMap<guard::Reason, i64>,
}

fn batch(durations: &[i64]) -> Report {
    let policy = Policy::strict_v5();
    let mut report = Report::default();
    for &seconds in durations {
        for case in CASES {
            let (native, generic, b, s) = fixture(case, seconds);
            let base = compute(&native.0, &policy, END);
            report.agent_wall_ms += base.totals(None, WINDOW).agent_wall_ms;
            let before = serde_json::to_vec(&base).unwrap();
            let mut mask = guard::resolve(Some(1), WINDOW, &[b], &[s]).unwrap();
            assert_eq!(
                mask,
                guard::resolve(Some(1), WINDOW, &[b], &[s, s]).unwrap()
            );
            let mut next = native.0.clone();
            next.extend(mask.candidate_events());
            let candidate = compute(&next, &policy, END);
            let addition = guard::guard(&base, &candidate, &mut mask);
            for (reason, ms) in mask.coverage_ms {
                *report.coverage.entry(reason).or_default() += ms;
            }
            let mut guarded = labels(&base);
            guarded.extend(addition.iter().map(|a| {
                assert_eq!(a.ms, a.part.len());
                *report.added.entry(a.scope.surface).or_default() += a.ms;
                (a.part, a.scope.project)
            }));
            assert_eq!(
                before,
                serde_json::to_vec(&compute(&native.0, &policy, END)).unwrap()
            );
            let expected = truth(case, seconds);
            for (m, p) in report.metrics.iter_mut().zip([
                labels(&base),
                labels(&compute(&generic.0, &policy, END)),
                labels(&candidate),
                guarded,
            ]) {
                m.record(&expected, &p);
            }
        }
    }
    report
}

fn varied() -> Vec<i64> {
    // A separate reproducible sample. The handoff didn't publish its RNG or seed.
    let mut seed = 0x20261225u32;
    (0..30)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            5 + i64::from((seed >> 8) % 36)
        })
        .collect()
}

const FIXED: [i64; 6] = [10, 15, 20, 25, 30, 35];

fn main() {
    if std::env::args_os().skip(1).ne(["--synthetic"]) {
        eprintln!("Disabled. Pass --synthetic to replay generated observations in memory.");
        return;
    }
    receipts::demo();
    for durations in [FIXED.to_vec(), varied()] {
        println!(
            "{} synthetic cases. All values in ms. Wrong project also counts as missed.",
            durations.len() * CASES.len()
        );
        let r = batch(&durations);
        let native = r.metrics[0];
        println!(
            "Native human {} ms. Proposed additions {:?} ms. Agent wall {} ms (separate).",
            native.correct + native.wrong + native.outside,
            r.added,
            r.agent_wall_ms
        );
        println!(
            "Excluded observations in ms (not estimates of work) {:?}",
            r.coverage
        );
        for (name, m) in ["Native", "Generic", "Targeted", "Guarded"]
            .iter()
            .zip(r.metrics)
        {
            println!("{name} {m:?}");
        }
    }
}

#[cfg(test)]
mod tests;

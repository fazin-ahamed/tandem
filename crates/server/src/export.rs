// SPDX-License-Identifier: AGPL-3.0-only
//! Offline work on event files, with no database: feature export for training and replay of a history. Both call
//! the code a serving pass runs, so there is no second reading of what an event means.

use crate::shadow::{compiled, compute, compute_delegated};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Instant;
use tandem_engine::{Ledger, Policy, Span};
use tandem_events::{Envelope, Event};
use tandem_inference::Feature;
use tandem_inference::segment::FEATURE_SCHEMA_VERSION;
use tandem_research::bundle::Mode;
use tandem_research::dataset::{CLASSES, Dataset, Label, ROWS_SCHEMA, Row, RowsHeader};

/// The labelled milliseconds of each class inside one segment.
fn overlap(labels: &[Label], start: i64, end: i64) -> [i64; 6] {
    let mut out = [0i64; 6];
    for label in labels {
        let shared = label.to_ms.min(end) - label.from_ms.max(start);
        if shared > 0 {
            if let Some(class) = CLASSES.iter().position(|c| *c == label.class) {
                out[class] += shared;
            }
        }
    }
    out
}

/// Writes one row per labelled segment and projection mode. Returns how many.
pub fn features(root: &Path, out: &Path) -> Result<usize> {
    let dataset = Dataset::open(root)?;
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    let header = RowsHeader {
        schema: ROWS_SCHEMA.into(),
        dataset: dataset.name.clone(),
        data: dataset.data,
        feature_schema_version: FEATURE_SCHEMA_VERSION,
        features: Feature::ALL.iter().map(|f| f.as_str().to_owned()).collect(),
        classes: CLASSES.iter().map(|c| (*c).to_owned()).collect(),
    };
    writeln!(file, "{}", serde_json::to_string(&header)?)?;
    let rules = Policy::strict();
    let mut written = 0;
    for session in &dataset.sessions {
        let loaded = dataset.session(root, session)?;
        for (mode, delegation) in [
            (Mode::Strict, None),
            (Mode::DelegationInclusive, Some(&rules)),
        ] {
            let pass = compiled(&loaded.events, session.cutoff_ms, delegation);
            for input in pass.inputs.iter().flatten().chain(&pass.quiet) {
                let shares = overlap(&loaded.labels, input.start_ms, input.end_ms);
                let weight_ms: i64 = shares.iter().sum();
                if weight_ms <= 0 {
                    continue;
                }
                let row = Row {
                    split: session.split,
                    builder: session.builder.clone(),
                    mode,
                    weight_ms,
                    x: Feature::ALL
                        .iter()
                        .map(|f| input.features.value(*f))
                        .collect(),
                    y: shares.map(|ms| ms as f64 / weight_ms as f64),
                };
                writeln!(file, "{}", serde_json::to_string(&row)?)?;
                written += 1;
            }
        }
    }
    file.flush()?;
    Ok(written)
}

fn hours(ms: i64) -> f64 {
    (ms as f64 / 36_000.0).round() / 100.0
}

/// Each UTC day from `first` up to `cutoff`.
fn days(first: i64, cutoff: i64) -> impl Iterator<Item = Span> {
    let day = tandem_engine::DAY_MS;
    (first.div_euclid(day)..=cutoff.div_euclid(day)).map(move |n| Span::new(n * day, (n + 1) * day))
}

/// What must hold of any count, said of this one. Empty is the only good answer.
fn broken(ledger: &Ledger, first: i64, cutoff: i64) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut spans: Vec<Span> = ledger.spans.iter().map(|c| c.span).collect();
    spans.sort_by_key(|s| s.start);
    if spans.windows(2).any(|w| w[1].start < w[0].end) {
        out.push("two credited spans share an instant");
    }
    if spans.iter().any(|s| s.end > cutoff || s.end <= s.start) {
        out.push("a credited span is empty or ends after the cutoff");
    }
    let everything = Span::new(first.saturating_sub(tandem_engine::DAY_MS), cutoff);
    let total = ledger.totals(None, everything);
    let projects: i64 = ledger
        .projects
        .keys()
        .map(|p| ledger.totals(Some(*p), everything).credit_ms)
        .sum();
    if projects != total.credit_ms {
        out.push("the projects do not add up to the total");
    }
    if total.direct_ms + total.inferred_ms + total.allowance_ms != total.credit_ms {
        out.push("the kinds of credit do not add up to the total");
    }
    let by_day: Vec<i64> = days(everything.start, cutoff)
        .map(|d| ledger.totals(None, d).credit_ms)
        .collect();
    if by_day.iter().any(|ms| *ms > tandem_engine::DAY_MS) {
        out.push("a day holds more than a day");
    }
    if by_day.iter().sum::<i64>() != total.credit_ms {
        out.push("the days do not add up to the total");
    }
    out
}

/// How a count compares with labelled stretches, judged only where someone said what the time was. Unlabelled time,
/// and time labelled "unknown", is neither right nor wrong.
fn judged(
    labels: &[Label],
    eligible: &[&str],
    total: i64,
    credited: impl Fn(Span) -> i64,
) -> Value {
    let (mut right, mut wrong, mut missed) = (0, 0, 0);
    for label in labels.iter().filter(|l| l.class != "unknown") {
        let got = credited(Span::new(label.from_ms, label.to_ms));
        if eligible.contains(&label.class.as_str()) {
            right += got;
            missed += (label.to_ms - label.from_ms - got).max(0);
        } else {
            wrong += got;
        }
    }
    json!({"right_ms": right, "wrong_ms": wrong, "missed_ms": missed, "unjudged_ms": (total - right - wrong).max(0)})
}

const HUMAN: &[&str] = &["eligible_human"];
const HUMAN_AND_DELEGATED: &[&str] = &["eligible_human", "eligible_delegated"];

/// Counts one person's event file every way the server would, and says how long each took. `model` is a bundle
/// folder and its trust file. With `labels`, each count is also judged against them. Without a `cutoff` it reads two
/// days past the last event, by which time nothing is still open.
pub fn replay(
    events: &Path,
    model: Option<(&Path, &Path)>,
    labels: Option<&[Label]>,
    cutoff: Option<i64>,
) -> Result<Value> {
    let started = Instant::now();
    let file =
        std::fs::File::open(events).with_context(|| format!("cannot read {}", events.display()))?;
    let mut parsed = Vec::new();
    for line in std::io::BufReader::new(file).lines() {
        let line = line?;
        if !line.trim().is_empty() {
            parsed.push(Event::check(serde_json::from_str::<Envelope>(&line)?)?);
        }
    }
    parsed.sort_by_key(|e| (e.envelope.occurred_at_ms, e.envelope.event_id));
    let first = parsed.first().context("no events")?.envelope.occurred_at_ms;
    let last = parsed.last().map_or(first, |e| e.envelope.occurred_at_ms);
    let cutoff = cutoff.unwrap_or_else(|| last.saturating_add(2 * tandem_engine::DAY_MS));
    let seconds = |from: Instant| (from.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let mut out = json!({
        "events": parsed.len(),
        "days": (last - first) / tandem_engine::DAY_MS,
        "read_seconds": seconds(started),
    });
    if let Some(labels) = labels {
        let known: i64 = labels
            .iter()
            .filter(|l| l.class != "unknown")
            .map(|l| l.to_ms - l.from_ms)
            .sum();
        // How much of the history the judgement rests on.
        out["annotation"] = json!({"labelled_ms": known, "observed_span_ms": last - first});
    }
    let mut strict_ms = 0;
    for policy in [
        Policy::strict(),
        Policy::strict_v2(),
        Policy::strict_v4(),
        Policy::strict_v5(),
        Policy::diminishing(),
    ] {
        let from = Instant::now();
        let ledger = tandem_engine::compute(&parsed, &policy, cutoff);
        // Prompt composition reaches back before the first event, so the window starts a day early.
        let window = Span::new(first.saturating_sub(tandem_engine::DAY_MS), cutoff);
        let totals = ledger.totals(None, window);
        let counted_seconds = seconds(from);
        let mut wrong = broken(&ledger, first, cutoff);
        if policy.id == Policy::strict().id {
            strict_ms = totals.credit_ms;
        } else if policy.id == Policy::diminishing().id && totals.credit_ms < strict_ms {
            wrong.push("allowing delegation counted less than not allowing it");
        }
        let busiest = days(window.start, cutoff)
            .map(|d| ledger.totals(None, d).credit_ms)
            .max()
            .unwrap_or(0);
        out[policy.id.as_str()] = json!({
            "counted_hours": hours(totals.credit_ms),
            "busiest_utc_day_hours": hours(busiest),
            "agent_runs": ledger.runs.len(),
            "seconds": counted_seconds,
            "broken": wrong,
        });
        if let Some(labels) = labels {
            let eligible = if policy.id == Policy::diminishing().id {
                HUMAN_AND_DELEGATED
            } else {
                HUMAN
            };
            out[policy.id.as_str()]["against_labels"] =
                judged(labels, eligible, totals.credit_ms, |span| {
                    ledger.totals(None, span).credit_ms
                });
        }
    }
    let Some((dir, trust)) = model else {
        return Ok(out);
    };
    let bundle = tandem_research::bundle::load(
        dir,
        &crate::models::trusted(trust)?,
        chrono::Utc::now().timestamp_millis(),
    )?;
    out["model"] = json!({"name": bundle.name, "synthetic": bundle.synthetic(), "representative": bundle.representative()});
    let rules = Policy::strict();
    for delegation in [false, true] {
        let from = Instant::now();
        let model = bundle.model.as_ref();
        let pass = if delegation {
            compute_delegated(uuid::Uuid::nil(), &parsed, cutoff, model, &rules)?
        } else {
            compute(uuid::Uuid::nil(), &parsed, cutoff, Some(model))?
        };
        let totals = pass.shadow.totals();
        let mut wrong = Vec::new();
        if totals.human_ms + totals.delegated_ms != totals.credit_ms {
            wrong.push("human and delegated do not add up to the total");
        }
        if totals.credit_ms > totals.owned_ms {
            wrong.push("more is credited than the time it covers");
        }
        if !delegation && totals.delegated_ms != 0 {
            wrong.push("the human-only pass credits delegated work");
        }
        if days(first.saturating_sub(tandem_engine::DAY_MS), cutoff)
            .any(|d| pass.shadow.ledger.totals(None, d).credit_ms > tandem_engine::DAY_MS)
        {
            wrong.push("a day holds more than a day");
        }
        let name = if delegation {
            "learned_delegated"
        } else {
            "learned_human"
        };
        out[name] = json!({
            "status": pass.shadow.status,
            "fallback": pass.shadow.fallback_reason.map(|r| r.as_str()),
            "credit_hours": hours(totals.credit_ms),
            "human_hours": hours(totals.human_ms),
            "delegated_hours": hours(totals.delegated_ms),
            "seconds": seconds(from),
            "broken": wrong,
        });
        if let Some(labels) = labels {
            let eligible = if delegation {
                HUMAN_AND_DELEGATED
            } else {
                HUMAN
            };
            out[name]["against_labels"] = judged(labels, eligible, totals.credit_ms, |span| {
                pass.shadow.ledger.totals(None, span).credit_ms
            });
        }
    }
    Ok(out)
}

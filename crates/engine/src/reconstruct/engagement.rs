// SPDX-License-Identifier: AGPL-3.0-only
//! V5 adds only uncovered time. Each measured direction can sponsor one
//! follow-up on its own device, even when runs or their output overlap.
use super::*;

struct Turn<'a> {
    project: Uuid,
    source: &'a str,
    task: &'a str,
    sent: i64,
    effort: i64,
    run: Option<&'a str>,
    revisions: BTreeSet<&'a str>,
    checked: Option<i64>,
    reply: Option<(i64, i64, i64)>,
}

fn varied(event: &Event) -> i64 {
    let [flag] = event.envelope.coverage.as_slice() else {
        return 0;
    };
    tandem_events::ENGAGEMENT
        .into_iter()
        .find(|(_, name)| *name == flag.as_str())
        .map_or(0, |(secs, _)| i64::from(secs) * 1000)
}

// A sustained transition between two different kinds of work can support
// a longer pause. A page in front alone cannot vouch for both ends.
pub(super) fn transition(prev: &Anchor, next: &Anchor, device: &Device) -> i64 {
    let (from, to) = (prev.span.end, next.span.start);
    let Some((first, _)) = prev.strong else {
        return 0;
    };
    let Some((second, _)) = next.strong else {
        return 0;
    };
    let effort = prev.span.len().min(next.span.len());
    if first == second
        || prev.task.is_some()
        || prev.unplaced
        || next.unplaced
        || effort < SUSTAINED_MS
        || prev.grade == Grade::Presence
        || next.grade == Grade::Presence
        || (prev.grade != Grade::Act && next.grade != Grade::Act)
        || next.present_from > from
        || (next.task.is_some() && next.present_from == i64::MIN)
        || device.left(prev.project, from - 1, to)
        || since(&device.submissions, |s| s.0, from)
            .first()
            .is_some_and(|s| s.0 < to)
    {
        return 0;
    }
    60_000 + effort.min(30_000)
}

pub(super) fn extend(
    events: &[&Event],
    devices: &BTreeMap<Uuid, Device>,
    busy: &BTreeMap<Uuid, Vec<Span>>,
    cap: i64,
    candidates: &mut Vec<Candidate>,
) {
    let mut turns = BTreeMap::<Uuid, Turn>::new();
    let mut reserved = None;
    for event in events {
        if !matches!(
            event.payload,
            Payload::Prompt(_)
                | Payload::RunStart(_)
                | Payload::RunEnd(_)
                | Payload::ArtifactChange(_)
                | Payload::Test(_)
                | Payload::Build(_)
        ) {
            continue;
        }
        let e = &event.envelope;
        let at = e.occurred_at_ms;
        let prior = if matches!(event.payload, Payload::Prompt(_)) {
            turns.remove(&e.device_id)
        } else {
            None
        };
        let (Some(project), Some(task)) = (e.project_id, e.root_task_id.as_ref()) else {
            continue;
        };
        let task = task.as_str();
        let source = e.source_id.as_str();
        let same = |t: &Turn| t.project == project && t.task == task && t.source == source;
        let device = &devices[&e.device_id];
        if let Payload::Prompt(p) = &event.payload {
            let Some(ms) = p
                .typed_ms
                .map(i64::from)
                .filter(|ms| (SUSTAINED_MS..=600_000).contains(ms))
            else {
                continue;
            };
            let to = at - ms;
            if e.actor != Actor::Human
                || source == tandem_events::PRESENCE_SOURCE
                || scoped::effort(p) != Some(ms)
                || touches(&device.absent, to, at)
            {
                continue;
            }
            turns.insert(
                e.device_id,
                Turn {
                    project,
                    task,
                    source,
                    sent: at,
                    effort: ms,
                    run: None,
                    revisions: BTreeSet::new(),
                    checked: None,
                    reply: None,
                },
            );
            let (Some(t), Some(present)) = (prior.filter(same), p.present_ms) else {
                continue;
            };
            let effort = ms.min(t.effort);
            // A changed revision actually examined by a check can explain a
            // decision during a run. Only observed varied input can cover it.
            let (start, quiet) = match (t.reply, t.checked) {
                (Some((end, until, words)), _) if to < until && to - end <= 120_000 => {
                    let complexity = if t.checked.is_some() {
                        30_000
                    } else {
                        (words * 100).min(15_000)
                    };
                    (end, effort.min(complexity))
                }
                (None, Some(check)) if to - check <= 90_000 => (check, 0),
                _ => continue,
            };
            if start >= to
                || at - i64::from(present) > start
                || device.focus[..device.focus.partition_point(|f| f.0 <= start)]
                    .last()
                    .is_some_and(|&(_, p, focused)| !focused || (p != project && p != ANY_PROJECT))
                || device.left(project, start - 1, at)
                || touches(&device.absent, start, at)
                || since(&device.anchors, |a| a.span.start, start - LONGEST_ANCHOR_MS)
                    .iter()
                    .take_while(|a| a.span.start < to)
                    .any(|a| a.span.end > start && !a.unplaced && a.grade > Grade::Presence)
            {
                continue;
            }
            let input = varied(event);
            let sampled = if input + ms <= i64::from(present) {
                input.min(3 * effort)
            } else {
                0
            };
            // Preserve every V4 reservation, including conflicts. The sampled
            // and silent estimates overlap, so use the larger envelope once.
            // Reply length and two prompts alone also occur across a break.
            // Require independent evidence before extending a reading budget.
            if sampled == 0 && (t.checked.is_none() || quiet == 0) {
                continue;
            }
            let (holes, reads) = reserved.get_or_insert_with(|| {
                let reads = candidates
                    .iter()
                    .filter(|c| c.reason == Reason::BoundedRead)
                    .map(|c| ((c.project, c.span.end, c.task.clone()), c.span.start))
                    .collect::<BTreeMap<_, _>>();
                (union(candidates.iter().map(|c| c.span)), reads)
            });
            let read_from = reads
                .get(&(project, to, Some(task.to_owned())))
                .copied()
                .filter(|&r| r >= start && t.reply.is_some())
                .unwrap_or(to);
            // Silent reflection needs an adjacent read on this task. Observed
            // input is already measured back from the start of composition.
            let reflection = if read_from < to { quiet } else { 0 };
            let from = start
                .max((read_from - reflection).min(to - sampled))
                .max(to - cap);
            if from >= to {
                continue;
            }
            for part in subtract(Span::new(from, to), holes) {
                let mut span = part;
                // Never infer silent thought through an executing agent.
                if let Some(wall) = busy.get(&project)
                    && let Some(last) = wall[..wall.partition_point(|s| s.start < part.end)].last()
                {
                    span.start = span.start.max(last.end.min(to - sampled));
                }
                if !span.is_empty() {
                    candidates.push(Candidate {
                        span,
                        project,
                        tier: Tier::Corroborated,
                        role: Role::Evaluation,
                        reason: if t.checked.is_some() {
                            Reason::CheckIteration
                        } else {
                            Reason::TaskReflection
                        },
                        task: Some(task.to_owned()),
                        qualified: true,
                        click: false,
                    });
                }
            }
            continue;
        }
        let Some(t) = turns.get_mut(&e.device_id).filter(|t| same(t)) else {
            continue;
        };
        let Some(id) = e
            .run_id
            .as_ref()
            .or(e.session_id.as_ref())
            .map(|r| r.as_str())
        else {
            continue;
        };
        if matches!(event.payload, Payload::RunStart(_)) && e.parent_run_id.is_none() {
            if t.run.is_some() || at - t.sent > 30_000 {
                turns.remove(&e.device_id);
            } else {
                t.run = Some(id);
            }
            continue;
        }
        if t.run != Some(id) || t.reply.is_some() {
            continue;
        }
        match &event.payload {
            Payload::ArtifactChange(change) if e.actor == Actor::Agent => {
                if let Some(rev) = &change.revision {
                    t.revisions.insert(rev.as_str());
                }
            }
            Payload::Test(c) | Payload::Build(c)
                if matches!(
                    c.outcome,
                    tandem_events::payload::Outcome::Pass | tandem_events::payload::Outcome::Fail
                ) && c.revisions.iter().any(|r| t.revisions.contains(r.as_str())) =>
            {
                t.checked.get_or_insert(at);
            }
            Payload::RunEnd(end) => {
                if let Some(&until) = device.answers.get(&e.event_id) {
                    t.reply = Some((at, until, i64::from(end.visible_words.unwrap_or_default())));
                } else {
                    turns.remove(&e.device_id);
                }
            }
            _ => {}
        }
    }
}

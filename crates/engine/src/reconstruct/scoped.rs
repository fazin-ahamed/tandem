// SPDX-License-Identifier: AGPL-3.0-only
//! A review needs a chain of evidence on one computer. Weak observations
//! never extend their own eligibility, even if they arrive without a break.
use super::*;

pub(super) fn plausible(event: &Event) -> bool {
    // Stay::step checks the five-minute limit *before* joining the next
    // input. At 299 seconds a final sample can follow 29 silent seconds.
    let max = if event.envelope.source_id.as_str() == tandem_events::PRESENCE_SOURCE {
        if !matches!(&event.payload, Payload::HumanSpan(h)
            if h.activity == Activity::Other && h.surface == Surface::Other && h.typed_ms.is_none())
        {
            return false;
        }
        329_000
    } else {
        tandem_events::EDITOR_TYPING_MS as u64
    };
    event.envelope.duration_ms.is_some_and(|ms| ms <= max)
}

pub(super) fn effort(p: &tandem_events::payload::Prompt) -> Option<i64> {
    p.typed_ms
        .or(p.composition_ms)
        .map(|ms| i64::from(ms.min(p.present_ms.unwrap_or(u32::MAX)).min(600_000)))
        .filter(|&ms| ms > 0)
}

// Support stops at the nearest lock or replay boundary on either side.
fn bounded(mut window: Span, at: i64, holes: &[Span]) -> Span {
    let i = holes.partition_point(|s| s.end <= at);
    if let Some(prev) = holes[..i].last() {
        window.start = window.start.max(prev.end);
    }
    if let Some(next) = holes.get(i) {
        window.end = window.end.min(next.start);
    }
    window
}

fn substantive(a: &Anchor) -> bool {
    a.grade == Grade::Act && !a.click && !a.unplaced && !a.span.is_empty()
}

struct Reply<'a> {
    id: Uuid,
    source: &'a str,
    run: &'a str,
    at: i64,
    task: &'a str,
    words: i64,
    effort: i64,
    until: i64,
}

/// Consume the prompt at run start, and the run at its first end. A child
/// or a stop hook cannot reuse its parent's direction.
fn replies<'a>(
    events: &[&'a Event],
    devices: &BTreeMap<Uuid, Device>,
    a: &Attention,
) -> BTreeMap<(Uuid, Uuid), Vec<Reply<'a>>> {
    let mut pending = BTreeMap::new();
    let mut running = BTreeMap::new();
    let mut out: BTreeMap<(Uuid, Uuid), Vec<Reply>> = BTreeMap::new();
    for event in events {
        let e = &event.envelope;
        let Some(project) = e.project_id else {
            continue;
        };
        let at = e.occurred_at_ms;
        // Supersede even on an unidentified completion, except when a different
        // task was interrupted without showing a reply. Never bridge that wait.
        if let Payload::RunEnd(end) = &event.payload
            && let Some(last) = out
                .get_mut(&(e.device_id, project))
                .and_then(|v| v.last_mut())
        {
            let silent = a.followup_words_per_minute.is_some()
                && end.status == tandem_events::payload::RunStatus::Interrupted
                && end.visible_words.unwrap_or(0) == 0
                && e.root_task_id
                    .as_ref()
                    .is_some_and(|task| task.as_str() != last.task);
            if !silent {
                last.until = last.until.min(at);
            }
        }
        let Some(task) = &e.root_task_id else {
            continue;
        };
        let task = task.as_str();
        let key = (e.device_id, project, e.source_id.as_str(), task);
        let run = e
            .run_id
            .as_ref()
            .or(e.session_id.as_ref())
            .map(|id| id.as_str());
        match (&event.payload, run) {
            (Payload::Prompt(p), _) => {
                pending.remove(&key);
                if e.actor == Actor::Human
                    && e.source_id.as_str() != tandem_events::PRESENCE_SOURCE
                    && let Some(ms) = effort(p)
                    && !touches(&devices[&e.device_id].absent, at - ms, at)
                {
                    pending.insert(key, (at, ms));
                }
            }
            (Payload::RunStart(_), Some(id)) if e.parent_run_id.is_none() => {
                if let Some(sent) = pending
                    .remove(&key)
                    .filter(|(t, _)| at - t <= a.reply_expiry_ms)
                {
                    running.insert((key, id), sent);
                }
            }
            (Payload::RunEnd(end), Some(id)) => {
                if let Some((_, effort)) = running
                    .remove(&(key, id))
                    .filter(|(sent, _)| at - sent <= a.reply_expiry_ms)
                    && let Some(words) = end.visible_words.filter(|&w| w > 0)
                {
                    out.entry((e.device_id, project)).or_default().push(Reply {
                        id: e.event_id,
                        source: e.source_id.as_str(),
                        run: id,
                        until: at + a.reply_expiry_ms,
                        at,
                        task,
                        words: words.into(),
                        effort,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// A project operation can corroborate the scope of a requested answer.
/// Runtime, a bare completion or another task ending simultaneously cannot.
pub(super) fn index(
    events: &[&Event],
    devices: &mut BTreeMap<Uuid, Device>,
    runs: &[Run],
    a: &Attention,
) {
    let completed: HashSet<_> = runs
        .iter()
        .filter(|r| r.ended && r.progress)
        .map(|r| (r.device, r.project, r.source.as_str(), r.run.as_str()))
        .collect();
    for ((id, project), answers) in replies(events, devices, a) {
        let device = devices.get_mut(&id).unwrap();
        for answer in answers {
            if completed.contains(&(id, project, answer.source, answer.run)) {
                device.activity.entry(project).or_default().push(answer.at);
                device.answers.insert(answer.id, answer.until);
            }
        }
    }
}

/// Select the most recent reply once per following action. A lock, project
/// switch or overlapping agent can shorten the inferred tail, never extend it.
fn reviews(
    device: &Device,
    replies: &[Reply<'_>],
    acts: &[&Anchor],
    busy: &[Span],
    rules: &Evidence,
    multiple: i64,
    candidates: &mut Vec<Candidate>,
) {
    let mut remaining = replies;
    for act in acts {
        let to = act.span.start;
        let n = remaining.partition_point(|r| r.at <= to);
        let (prior, rest) = remaining.split_at(n);
        remaining = rest;
        let Some(reply) = prior.last() else { continue };
        if to >= reply.until || act.task.as_deref().is_some_and(|t| t != reply.task) {
            continue;
        }
        let budget = rules
            .reading_cap_ms
            .min(rules.reading_base_ms + reply.words * 60_000 / rules.reading_words_per_minute)
            .min(act.span.len() * multiple);
        let mut from = reply.at.max(to - budget).max(act.present_from);
        for holes in [busy, &device.absent] {
            if let Some(last) = holes[..holes.partition_point(|s| s.start < to)].last() {
                from = from.max(last.end);
            }
        }
        if from >= to {
            continue;
        }
        // A lost focus without a return is not evidence of review.
        let mut away = false;
        for &(at, project, focused) in since(&device.focus, |f| f.0, reply.at)
            .iter()
            .take_while(|f| f.0 <= to)
        {
            if focused && (project == act.project || project == ANY_PROJECT) {
                if away {
                    from = from.max(at);
                }
                away = false;
            } else if focused || project == act.project || project == ANY_PROJECT {
                away = true;
            }
        }
        if away {
            continue;
        }
        for other in since(&device.anchors, |x| x.span.start, from - LONGEST_ANCHOR_MS)
            .iter()
            .take_while(|x| x.span.start < to)
        {
            if other.project != act.project && !other.unplaced {
                from = from.max(other.span.end);
            }
        }
        if from < to {
            candidates.push(Candidate {
                span: Span::new(from, to),
                project: act.project,
                tier: Tier::Corroborated,
                reason: Reason::BoundedRead,
                task: Some(reply.task.to_owned()),
                role: Role::Evaluation,
                qualified: true,
                click: false,
            });
        }
    }
}

pub(super) fn trim(devices: &mut BTreeMap<Uuid, Device>) {
    for device in devices.values_mut() {
        let copies = replays(device);
        if !copies.is_empty() {
            device.absent = union(device.absent.drain(..).chain(copies));
        }
        // Cut samples before using them to corroborate other observations.
        if !device.absent.is_empty() {
            device.anchors = device
                .anchors
                .drain(..)
                .flat_map(|x| {
                    subtract(x.span, &device.absent)
                        .into_iter()
                        .map(move |span| Anchor { span, ..x.clone() })
                })
                .collect();
            device.sort();
        }
    }
}

pub(super) fn prepare(
    events: &[&Event],
    devices: &mut BTreeMap<Uuid, Device>,
    rules: &Evidence,
    a: &Attention,
    busy: &BTreeMap<Uuid, Vec<Span>>,
    cutoff: i64,
    candidates: &mut Vec<Candidate>,
) {
    let multiple = a.review_multiple.expect("scoped evidence");
    trim(devices);
    let replies = replies(events, devices, a);
    for (&id, device) in devices {
        let mut acts = BTreeMap::<Uuid, Vec<&Anchor>>::new();
        for x in device
            .anchors
            .iter()
            .filter(|x| substantive(x) && x.span.end <= cutoff)
        {
            acts.entry(x.project).or_default().push(x);
        }
        let mut support = BTreeMap::new();
        for (project, work) in acts {
            let output = replies.get(&(id, project)).map_or(&[][..], Vec::as_slice);
            let agent = busy.get(&project).map_or(&[][..], Vec::as_slice);
            reviews(device, output, &work, agent, rules, multiple, candidates);
            // Pool only disjoint measured input inside a burst. Splitting a
            // report, or several sources describing one edit, cannot multiply it.
            let measured = union(work.iter().map(|x| x.span));
            for (grade, reach) in [
                (Grade::Navigation, a.navigation_reach_ms),
                (Grade::Presence, a.presence_reach_ms),
            ] {
                let nearby = measured
                    .chunk_by(|x, y| {
                        y.start - x.end <= rules.bridge_gap_ms
                            && !touches(&device.absent, x.end, y.start)
                            && !touches(agent, x.end, y.start)
                    })
                    .map(|burst| {
                        let radius =
                            reach.min(crate::span::measure(burst).saturating_mul(multiple));
                        bounded(
                            Span::new(burst[0].start - radius, burst.last().unwrap().end + radius),
                            burst[0].start,
                            &device.absent,
                        )
                    });
                // A requested reply can corroborate subsequent interactions,
                // never turn the preceding wait into human work.
                let response = output.iter().map(|r| {
                    bounded(
                        Span::new(r.at, r.until.min(r.at + reach.min(r.effort * multiple))),
                        r.at,
                        &device.absent,
                    )
                });
                support.insert((project, grade), union(nearby.chain(response)));
            }
        }
        let mut kept = Vec::with_capacity(device.anchors.len());
        for x in device.anchors.drain(..) {
            if x.grade == Grade::Act {
                kept.push(x);
                continue;
            }
            let Some(windows) = support.get(&(x.project, x.grade)) else {
                continue;
            };
            for window in since(windows, |w| w.end, x.span.start)
                .iter()
                .take_while(|w| w.start < x.span.end)
            {
                let Some(span) = x.span.clip(*window) else {
                    continue;
                };
                let agent = if x.grade == Grade::Presence {
                    busy.get(&x.project).map_or(&[][..], Vec::as_slice)
                } else {
                    &[]
                };
                for part in subtract(span, agent) {
                    kept.push(Anchor {
                        span: part,
                        ..x.clone()
                    });
                }
            }
        }
        device.anchors = kept;
        device.sort();
    }
}

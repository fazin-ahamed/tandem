// SPDX-License-Identifier: AGPL-3.0-only
//! The workload model. Nothing here touches the network or the database: it plans the reference month from
//! section 18 of the spec, scales it down, and produces the events. The same seed and the same arguments always
//! plan and produce the same load, so two runs are comparable and every number in a report can be reproduced.

use rand::rngs::SmallRng;
use rand::{Rng, SeedableRng};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tandem_events::payload::{
    Activity, ArtifactChange, Bucket, CheckResult, CodingCategory, CommandCategory, Empty,
    ExitStatus, FileCategory, Focus, GitRef, Heartbeat, HumanSpan, Interaction, Intervention,
    InterventionKind, Outcome, Presence, PresenceState, Prompt, RunEnd, RunStart, RunStatus,
    SourceHealth, Surface, SurfaceActivity, TerminalEnd, TerminalStart, ToolCategory, ToolEnd,
    ToolResult, ToolStart, WaitReason, WaitStart,
};
use tandem_events::{Actor, ActorBasis, Event, Label, Opaque, ProjectBasis, Slug};
use uuid::Uuid;

/// Section 18.1: the bounty's reference month, in monthly active members.
pub const REFERENCE_MEMBERS: u64 = 15_488;
/// Section 18.1: tracked hours in that month.
pub const REFERENCE_TRACKED_HOURS: u64 = 109_759;
/// One heartbeat per 30 s of work (section 18).
pub const HEARTBEAT_EVERY_SECONDS: i64 = 30;
pub const HEARTBEATS_PER_HOUR: u64 = (3_600 / HEARTBEAT_EVERY_SECONDS) as u64;
/// 109,759 h x 120 = 13,171,080, the figure in section 18.
pub const REFERENCE_HEARTBEATS: u64 = REFERENCE_TRACKED_HOURS * HEARTBEATS_PER_HOUR;
/// Tracked minutes, which is section 18's minute-level summary count.
pub const REFERENCE_MINUTES: u64 = REFERENCE_TRACKED_HOURS * 60;
/// A 30-day month, the denominator section 18 uses for its averages.
pub const MONTH_SECONDS: i64 = 30 * 24 * 3_600;
/// The events per tracked hour section 18.1's own arithmetic implies: the 13,171,080 heartbeats, which are 120 an
/// hour, plus the "4 events per minute" it adds for the recorder's other signals, which are 240 an hour.
pub const SPEC_EVENTS_PER_HOUR: u64 = HEARTBEATS_PER_HOUR + 240;
/// 109,759 h x 360 = 39,513,240, section 18.1's monthly record count.
pub const SPEC_RECORDS: u64 = REFERENCE_TRACKED_HOURS * SPEC_EVENTS_PER_HOUR;
/// The recorder uploads at most every 10 s (crates/daemon/src/local.rs:30), which sets how many requests an
/// active device makes per tracked hour.
pub const UPLOAD_EVERY_MS: i64 = 10_000;
pub const UPLOADS_PER_TRACKED_HOUR: u64 = (3_600_000 / UPLOAD_EVERY_MS) as u64;
/// Events and bytes per request, as the recorder caps them (crates/daemon/src/upload.rs:21).
pub const MAX_BATCH_EVENTS: usize = 200;
pub const MAX_BATCH_BYTES: usize = 512 * 1024;
/// The server refuses events older than 30 days (crates/server/src/ingest.rs:22), so a replay reaches 29.
pub const REPLAY_DAYS: i64 = 29;
/// The peak factors to benchmark. Section 18.1 works from "a 20x peak ~305 events/s", and section 18.3 asks for
/// "500/s sustained", which is 33 times the reference average of 15.24 uploads/s (500 / 15.24 = 32.8). Neither is
/// observed traffic: both are the spec's own load-test starting points.
pub const PEAK_FACTORS: [i64; 2] = [20, 33];
/// The API p95 target for cached common stats, from section 18.
pub const READ_P95_TARGET_MS: f64 = 300.0;

/// Events per tracked hour, by event type, at the 1x reference load. A rate marked `recorder` comes from a
/// constant in `crates/daemon`; `assumed` means the spec lists the signal (section 5.1) without a volume, and
/// this model chose one. Every rate is a planning number, not measured traffic.
pub const RATES_1X: &[(&str, u64, &str)] = &[
    ("editor.heartbeat", 120, "spec 18.1: one per 30 s of work"),
    (
        "focus.sample",
        180,
        "recorder: FOCUS_EVERY_MS is 20 s, crates/daemon/src/observe.rs:47",
    ),
    (
        "human.activity.span",
        60,
        "assumed: one editing span per minute of a session",
    ),
    ("human.prompt.submit", 12, "assumed: one prompt every 5 min"),
    ("agent.run.start", 6, "assumed: a run every 10 min"),
    ("agent.run.end", 6, "pairs with agent.run.start"),
    (
        "agent.run.liveness",
        30,
        "assumed: one per 60 s while a run is open",
    ),
    ("agent.tool.start", 30, "assumed: 5 tools per run"),
    ("agent.tool.end", 30, "pairs with agent.tool.start"),
    ("agent.wait.start", 3, "assumed: one wait per two runs"),
    ("agent.wait.end", 3, "pairs with agent.wait.start"),
    ("human.intervention", 6, "assumed: one per run"),
    (
        "artifact.change",
        20,
        "assumed: changed files per hour of agent work",
    ),
    ("terminal.run.start", 5, "assumed: one command per 12 min"),
    ("terminal.run.end", 5, "pairs with terminal.run.start"),
    ("test.result", 4, "assumed: a test run every 15 min"),
    ("build.result", 2, "assumed: a build every 30 min"),
    ("preview.activity", 5, "assumed: preview looks per hour"),
    ("research.activity", 5, "assumed: research reads per hour"),
    ("git.commit", 2, "assumed: two commits per hour"),
    (
        "presence.change",
        4,
        "assumed: lock, unlock and idle transitions, not periodic",
    ),
    (
        "source.health",
        2,
        "recorder: refreshed hourly and on resume, crates/daemon/src/local.rs:372",
    ),
];

/// The event types whose rate an agent-heavy variant multiplies. Heartbeats stay pinned at one per 30 s of
/// work, because that rate is the reference definition: more agent work means more events per tracked hour,
/// not more tracked hours.
fn scales_with_variant(kind: &str) -> bool {
    kind != "editor.heartbeat"
}

/// Events per tracked hour for one variant (1x, 2x or 4x agent-heavy).
pub fn events_per_hour(variant: u64) -> u64 {
    RATES_1X
        .iter()
        .map(|(kind, rate, _)| {
            if scales_with_variant(kind) {
                *rate * variant
            } else {
                *rate
            }
        })
        .sum()
}

/// Events per tracked hour by type, for one variant.
pub fn rates(variant: u64) -> BTreeMap<&'static str, u64> {
    RATES_1X
        .iter()
        .map(|(kind, rate, _)| {
            (
                *kind,
                if scales_with_variant(kind) {
                    *rate * variant
                } else {
                    *rate
                },
            )
        })
        .collect()
}

/// Why each rate was chosen, for the report and the docs.
pub fn rate_notes() -> Vec<(&'static str, u64, &'static str)> {
    RATES_1X.iter().copied().collect()
}

/// Split `total` whole items over `weights` with the largest-remainder method, ties broken by index. The parts
/// always add back up to `total`, and the answer never depends on anything but these two arguments.
pub fn allocate(total: u64, weights: &[u64]) -> Vec<u64> {
    if total == 0 || weights.is_empty() {
        return vec![0; weights.len()];
    }
    let sum: u128 = weights.iter().map(|w| *w as u128).sum();
    if sum == 0 {
        // Nobody worked: share it evenly, ties to the lower index.
        let base = total / weights.len() as u64;
        let extra = total % weights.len() as u64;
        return (0..weights.len() as u64)
            .map(|i| base + u64::from(i < extra))
            .collect();
    }
    let mut parts: Vec<u64> = weights
        .iter()
        .map(|w| (total as u128 * *w as u128 / sum) as u64)
        .collect();
    let left = total - parts.iter().copied().sum::<u64>();
    let mut order: Vec<(u128, usize)> = weights
        .iter()
        .enumerate()
        .map(|(i, w)| ((total as u128 * *w as u128) % sum, i))
        .collect();
    order.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, i) in order.into_iter().take(left as usize) {
        parts[i] += 1;
    }
    parts
}

/// Per second, which is what a rate test aims at.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Rate {
    pub heartbeats_per_second: f64,
    pub events_per_second: f64,
    pub uploads_per_second: f64,
}

/// The average multiplied by one of section 18's peak factors.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Peak {
    pub factor: i64,
    pub rate: Rate,
}

/// The reference month at one variant, as arithmetic only.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Reference {
    pub members: u64,
    pub tracked_hours: u64,
    pub tracked_minutes: u64,
    pub heartbeats: u64,
    pub events: u64,
    pub uploads: u64,
    pub average: Rate,
}

pub fn reference(variant: u64) -> Reference {
    let events = REFERENCE_TRACKED_HOURS * events_per_hour(variant);
    let uploads = REFERENCE_TRACKED_HOURS * UPLOADS_PER_TRACKED_HOUR;
    Reference {
        members: REFERENCE_MEMBERS,
        tracked_hours: REFERENCE_TRACKED_HOURS,
        tracked_minutes: REFERENCE_MINUTES,
        heartbeats: REFERENCE_HEARTBEATS,
        events,
        uploads,
        average: Rate {
            heartbeats_per_second: REFERENCE_HEARTBEATS as f64 / MONTH_SECONDS as f64,
            events_per_second: events as f64 / MONTH_SECONDS as f64,
            uploads_per_second: uploads as f64 / MONTH_SECONDS as f64,
        },
    }
}

/// What the run stands for, and what it sends. `scale` shrinks the population and the month's volume; the rate
/// targets are the reference rates at the same scale, since a rate is what the server feels.
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub scale: f64,
    pub variant: u64,
    pub reference: Reference,
    /// Members this run provisions, never more than the reference.
    pub members: u64,
    /// Tracked minutes this run replays: `scale` of the reference month.
    pub tracked_minutes: u64,
    pub tracked_hours: f64,
    pub events: u64,
    pub heartbeats: u64,
    pub uploads: u64,
    pub events_by_type: BTreeMap<&'static str, u64>,
    pub average: Rate,
    pub peaks: Vec<Peak>,
    /// How many reference members each provisioned member stands in for.
    pub population_shortfall: f64,
}

pub fn plan(scale: f64, variant: u64) -> Plan {
    assert!(
        scale > 0.0 && scale <= 1.0,
        "scale is a fraction of the reference month"
    );
    let Reference { average, .. } = reference(variant);
    let members = ((REFERENCE_MEMBERS as f64) * scale).round().max(1.0) as u64;
    let tracked_minutes = ((REFERENCE_MINUTES as f64) * scale).round() as u64;
    let events_by_type: BTreeMap<&'static str, u64> = rates(variant)
        .into_iter()
        .map(|(kind, per_hour)| (kind, per_hour * tracked_minutes / 60))
        .collect();
    let events: u64 = events_by_type.values().copied().sum();
    let heartbeats = events_by_type["editor.heartbeat"];
    let uploads = tracked_minutes * UPLOADS_PER_TRACKED_HOUR / 60;
    Plan {
        scale,
        variant,
        reference: reference(variant),
        members,
        tracked_minutes,
        tracked_hours: tracked_minutes as f64 / 60.0,
        events,
        heartbeats,
        uploads,
        events_by_type,
        average: Rate {
            heartbeats_per_second: average.heartbeats_per_second * scale,
            events_per_second: average.events_per_second * scale,
            uploads_per_second: average.uploads_per_second * scale,
        },
        peaks: PEAK_FACTORS
            .iter()
            .map(|factor| Peak {
                factor: *factor,
                rate: Rate {
                    heartbeats_per_second: average.heartbeats_per_second * *factor as f64,
                    events_per_second: average.events_per_second * *factor as f64,
                    uploads_per_second: average.uploads_per_second * *factor as f64,
                },
            })
            .collect(),
        population_shortfall: REFERENCE_MEMBERS as f64 / members as f64,
    }
}

/// One member's share of the replayed month. Days are uneven, so a run does not look like a metronome, and
/// index 0 is the oldest day.
#[derive(Clone, Debug)]
pub struct MemberPlan {
    pub index: u64,
    pub handle: String,
    pub minutes: u64,
    pub day_minutes: Vec<u64>,
    pub day_events: Vec<BTreeMap<&'static str, u64>>,
}

/// A handle for a simulated member. Fits the `users.handle` check in migrations/0001_v3.sql.
pub fn handle(index: u64) -> String {
    format!("lt-member-{index:05}")
}

/// A client address per member. The server counts limits per client address (crates/server/src/limits.rs), and
/// behind a proxy each member arrives as their own address, so the run gives each one an address out of the
/// TEST-NET ranges reserved for documentation.
pub fn client_address(index: u64) -> String {
    format!("203.0.{}.{}", index / 254 % 64, 1 + index % 254)
}

/// The month, split between members by a seeded spread of working hours, then between their days. Every event
/// type's parts add back up to the plan exactly, at both levels.
pub fn members(plan: &Plan, seed: u64) -> Vec<MemberPlan> {
    let mut rng = SmallRng::seed_from_u64(seed);
    let weight: Vec<u64> = (0..plan.members)
        .map(|_| 20 + (rng.random_range(0.0f64..1.0).powi(2) * 300.0) as u64)
        .collect();
    let per_member = allocate(plan.tracked_minutes, &weight);
    let kinds: Vec<&'static str> = plan.events_by_type.keys().copied().collect();
    let per_member_type: Vec<Vec<u64>> = kinds
        .iter()
        .map(|kind| allocate(plan.events_by_type[kind], &per_member))
        .collect();
    per_member
        .iter()
        .enumerate()
        .map(|(index, minutes)| {
            let day_weight: Vec<u64> = (0..REPLAY_DAYS)
                .map(|day| {
                    let weekday = (index as i64 + day) % 7;
                    let coin = rng.random_range(0.0f64..1.0);
                    if coin < 0.25 {
                        0
                    } else if weekday >= 5 {
                        1 + (coin * 4.0) as u64
                    } else {
                        2 + (coin * 8.0) as u64
                    }
                })
                .collect();
            let day_minutes = allocate(*minutes, &day_weight);
            let mut day_events: Vec<BTreeMap<&'static str, u64>> =
                day_minutes.iter().map(|_| BTreeMap::new()).collect();
            for (position, kind) in kinds.iter().enumerate() {
                let counts = allocate(
                    per_member_type[position][index],
                    &weights_or_one(&day_minutes),
                );
                for (day, count) in counts.into_iter().enumerate() {
                    day_events[day].insert(kind, count);
                }
            }
            MemberPlan {
                index: index as u64,
                handle: handle(index as u64),
                minutes: *minutes,
                day_minutes,
                day_events,
            }
        })
        .collect()
}

/// `day_minutes` with any zero replaced by one minute, so a share can still be spread over a day that the
/// member did not work.
fn weights_or_one(day_minutes: &[u64]) -> Vec<u64> {
    day_minutes.iter().map(|m| (*m).max(1)).collect()
}

fn slug(value: &str) -> Slug {
    Slug::new(value).expect("model slugs are plain lowercase names")
}

fn label(value: &str) -> Label {
    Label::new(value).expect("model labels are short plain names")
}

fn opaque(value: &str) -> Opaque {
    Opaque::new(value).expect("model opaque ids are alphanumeric with hyphens")
}

const EDITORS: [&str; 4] = ["vscode", "zed", "neovim", "jetbrains"];
const LANGUAGES: [&str; 6] = ["Rust", "TypeScript", "Python", "Go", "Elixir", "Swift"];
const HARNESS: [&str; 3] = ["claude-code", "codex-cli", "gemini-cli"];

/// Builds the events of one device's day, deterministically. The seed decides everything: which editor and
/// harness the device reports, when each event lands, and which project it belongs to.
pub struct Generator {
    rng: SmallRng,
    device: Uuid,
    boot: Uuid,
    projects: Vec<Uuid>,
    sequence: u64,
    editor: &'static str,
    language: &'static str,
    harness: &'static str,
}

impl Generator {
    pub fn new(seed: u64, device: Uuid, projects: Vec<Uuid>) -> Generator {
        let mut rng = SmallRng::seed_from_u64(seed);
        let editor = EDITORS[rng.random_range(0..EDITORS.len())];
        let language = LANGUAGES[rng.random_range(0..LANGUAGES.len())];
        let harness = HARNESS[rng.random_range(0..HARNESS.len())];
        let boot = Uuid::from_u128(rng.random());
        Generator {
            rng,
            device,
            boot,
            projects,
            sequence: 0,
            editor,
            language,
            harness,
        }
    }

    fn project(&mut self) -> Uuid {
        if self.projects.is_empty() {
            Uuid::nil()
        } else {
            let at = self.rng.random_range(0..self.projects.len());
            self.projects[at]
        }
    }

    fn id(&mut self, prefix: &str) -> Opaque {
        let n: u32 = self.rng.random_range(0..1_000_000);
        opaque(&format!("{prefix}{n:06}"))
    }

    /// One checked envelope, as canonical JSON: the exact text the server will parse.
    fn envelope_with(
        &mut self,
        at: i64,
        kind: &str,
        actor: Actor,
        basis: ActorBasis,
        project: Option<Uuid>,
        source: &str,
        payload: Value,
        run: Option<&str>,
        duration_ms: Option<u64>,
    ) -> Value {
        let mut event = self.raw(at, kind, actor, basis, project, source, payload, run);
        if let Some(ms) = duration_ms {
            // Only a span carries a duration, and it must be 1 ms to 24 h (crates/events/src/lib.rs:124).
            event["duration_ms"] = json!(ms);
        }
        let event = Event::parse(&event).expect("the model emits valid envelopes");
        serde_json::from_str(&event.canonical()).expect("canonical JSON parses back")
    }

    fn envelope(
        &mut self,
        at: i64,
        kind: &str,
        actor: Actor,
        basis: ActorBasis,
        project: Option<Uuid>,
        source: &str,
        payload: Value,
        run: Option<&str>,
    ) -> Value {
        self.envelope_with(at, kind, actor, basis, project, source, payload, run, None)
    }

    fn raw(
        &mut self,
        at: i64,
        kind: &str,
        actor: Actor,
        basis: ActorBasis,
        project: Option<Uuid>,
        source: &str,
        payload: Value,
        run: Option<&str>,
    ) -> Value {
        self.sequence += 1;
        let mut event = json!({
            "schema_version": 1,
            "event_id": Uuid::from_u128(self.rng.random()),
            "device_id": self.device,
            "boot_id": self.boot,
            "source_id": source,
            "source_version": "0.1.0",
            "sequence": self.sequence,
            "event_type": kind,
            "actor": actor,
            "actor_basis": basis,
            "project_basis": ProjectBasis::Workspace,
            "occurred_at_ms": at,
            "payload": payload,
        });
        if let Some(project) = project {
            event["project_id"] = json!(project);
        }
        if let Some(run) = run {
            event["run_id"] = json!(run);
        }
        event
    }

    /// Evenly spaced times across a span, with seeded jitter, kept inside the span.
    fn spread(&mut self, start: i64, span_ms: i64, count: u64, jitter_ms: i64) -> Vec<i64> {
        if count == 0 || span_ms <= 1 {
            return Vec::new();
        }
        let step = span_ms / (count as i64 + 1);
        (0..count as i64)
            .map(|i| {
                let jitter = if jitter_ms > 0 && count > 1 {
                    self.rng.random_range(-jitter_ms..jitter_ms)
                } else {
                    0
                };
                (start + step * (i + 1) + jitter).clamp(start, start + span_ms - 1)
            })
            .collect()
    }

    /// Times that fall inside existing run windows, so liveness, tools and waits look like they belong to a run.
    /// With no runs, they spread over the session instead.
    fn inside(
        &mut self,
        windows: &[(i64, i64, String)],
        start: i64,
        span: i64,
        count: u64,
        step_ms: i64,
    ) -> Vec<i64> {
        if windows.is_empty() {
            return self.spread(start, span, count, 5_000);
        }
        (0..count as i64)
            .map(|slot| {
                let (from, to, _) = windows[slot as usize % windows.len()];
                let room = (to - from - 2_000).max(1);
                from + (slot * step_ms).rem_euclid(room)
            })
            .collect()
    }

    /// `minutes` of work from `start`, carrying `counts` of each event type. Events come back in chronological
    /// order, which is what the recorder's journal looks like when it uploads.
    pub fn session(
        &mut self,
        start: i64,
        minutes: u64,
        counts: &BTreeMap<&'static str, u64>,
    ) -> Vec<Value> {
        self.session_window(start, minutes as i64 * 60_000, counts)
    }

    /// The same, over an exact span in milliseconds.
    pub fn session_window(
        &mut self,
        start: i64,
        span: i64,
        counts: &BTreeMap<&'static str, u64>,
    ) -> Vec<Value> {
        if span <= 0 {
            return Vec::new();
        }
        let get = |key: &str| counts.get(key).copied().unwrap_or(0);
        let mut out: Vec<Value> = Vec::new();
        let mut human = Vec::new();
        let mut agent = Vec::new();

        // Agent runs set the windows that liveness, tools and waits fall inside.
        let runs = get("agent.run.start").min(get("agent.run.end"));
        let mut windows: Vec<(i64, i64, String)> = Vec::new();
        for (i, at) in self
            .spread(start, span, runs, 20_000)
            .into_iter()
            .enumerate()
        {
            let length = (3 + self.rng.random_range(0..12) as i64) * 60_000;
            windows.push((at, at + length, format!("r{i:04}{:06}", self.sequence)));
        }
        let live_at = self.inside(&windows, start, span, get("agent.run.liveness"), 60_000);
        let tool_at = self.inside(&windows, start, span, get("agent.tool.start"), 4_000);

        for at in self.spread(start, span, get("editor.heartbeat"), 3_000) {
            let body = Heartbeat {
                entity: None,
                language: Some(label(self.language)),
                editor: Some(slug(self.editor)),
                os: Some(slug("linux")),
                category: Some(CodingCategory::Coding),
                write: self.rng.random_range(0..3) > 0,
            };
            let project = self.project();
            human.push(self.envelope(
                at,
                "editor.heartbeat",
                Actor::Unknown,
                ActorBasis::ObservedInteraction,
                Some(project),
                "vscode",
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for at in self.spread(start, span, get("focus.sample"), 2_000) {
            let body = Focus {
                surface: Surface::Editor,
                focused: self.rng.random_range(0..5) > 0,
            };
            let project = self.project();
            human.push(self.envelope(
                at,
                "focus.sample",
                Actor::Unknown,
                ActorBasis::ObservedInteraction,
                Some(project),
                "vscode",
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for at in self.spread(start, span, get("human.activity.span"), 4_000) {
            let duration = 15_000 + self.rng.random_range(0..45_000) as u64;
            let body = HumanSpan {
                language: None,
                surface: Surface::Editor,
                activity: Activity::Edit,
                typed_ms: None,
            };
            let project = self.project();
            let event = self.envelope_with(
                at,
                "human.activity.span",
                Actor::Human,
                ActorBasis::ObservedInteraction,
                Some(project),
                self.editor,
                serde_json::to_value(&body).unwrap(),
                None,
                Some(duration.min(3_600_000)),
            );
            human.push(event);
        }
        for at in self.spread(start, span, get("human.prompt.submit"), 10_000) {
            let body = Prompt {
                turn_id: self.id("turn"),
                composition_ms: Some(self.rng.random_range(4_000..180_000)),
                typed_ms: None,
                present_ms: None,
                length_bucket: Some(Bucket::M),
            };
            let project = self.project();
            human.push(self.envelope(
                at,
                "human.prompt.submit",
                Actor::Human,
                ActorBasis::ObservedInteraction,
                Some(project),
                self.harness,
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for (index, at) in self
            .spread(start, span, get("human.intervention"), 10_000)
            .into_iter()
            .enumerate()
        {
            let kinds = [
                InterventionKind::Approve,
                InterventionKind::Review,
                InterventionKind::Redirect,
            ];
            let body = Intervention {
                kind: kinds[index % kinds.len()],
            };
            let project = self.project();
            human.push(self.envelope(
                at,
                "human.intervention",
                Actor::Human,
                ActorBasis::ObservedInteraction,
                Some(project),
                self.harness,
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for at in self.spread(start, span, get("test.result"), 15_000) {
            let body = CheckResult {
                outcome: if self.rng.random_range(0..4) == 0 {
                    Outcome::Fail
                } else {
                    Outcome::Pass
                },
                operation_id: Some(self.id("op")),
                tool: Some(label("cargo test")),
                target: Some(self.id("tgt")),
                broad: self.rng.random_range(0..3) == 0,
                revisions: Vec::new(),
                omitted_revisions: 0,
            };
            let project = self.project();
            human.push(self.envelope(
                at,
                "test.result",
                Actor::Agent,
                ActorBasis::NativeAgentEvent,
                Some(project),
                self.harness,
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for at in self.spread(start, span, get("build.result"), 15_000) {
            let body = CheckResult {
                outcome: Outcome::Ran,
                operation_id: Some(self.id("op")),
                tool: Some(label("cargo build")),
                target: None,
                broad: false,
                revisions: Vec::new(),
                omitted_revisions: 0,
            };
            let project = self.project();
            human.push(self.envelope(
                at,
                "build.result",
                Actor::Agent,
                ActorBasis::NativeAgentEvent,
                Some(project),
                self.harness,
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for at in self.spread(start, span, get("git.commit"), 30_000) {
            let body = GitRef {
                reference: self.id("c"),
                witnessed_at_ms: Some(at),
            };
            let project = self.project();
            human.push(self.envelope(
                at,
                "git.commit",
                Actor::Unknown,
                ActorBasis::InferredCorrelation,
                Some(project),
                "git",
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for (index, at) in self
            .spread(start, span, get("preview.activity"), 20_000)
            .into_iter()
            .chain(
                self.spread(start, span, get("research.activity"), 20_000)
                    .into_iter(),
            )
            .enumerate()
        {
            let is_research = index % 2 == 1;
            let body = SurfaceActivity {
                surface: if is_research {
                    Surface::Research
                } else {
                    Surface::Preview
                },
                interaction: if is_research {
                    Interaction::Navigate
                } else {
                    Interaction::View
                },
            };
            let kind = if is_research {
                "research.activity"
            } else {
                "preview.activity"
            };
            let project = self.project();
            human.push(self.envelope(
                at,
                kind,
                Actor::Human,
                ActorBasis::ObservedInteraction,
                Some(project),
                "browser",
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for (index, at) in self
            .spread(start, span, get("terminal.run.start"), 10_000)
            .into_iter()
            .enumerate()
        {
            let operation = self.id("term");
            let stop_at = at + 2_000 + self.rng.random_range(0..90_000) as i64;
            let project = self.project();
            let begin = self.envelope(
                at,
                "terminal.run.start",
                Actor::Agent,
                ActorBasis::NativeAgentEvent,
                Some(project),
                self.harness,
                serde_json::to_value(&TerminalStart {
                    operation_id: operation.clone(),
                })
                .unwrap(),
                None,
            );
            agent.push(begin);
            if index < get("terminal.run.end") as usize {
                let body = TerminalEnd {
                    operation_id: operation,
                    status: ExitStatus::Ok,
                    category: Some(CommandCategory::Build),
                };
                let project = self.project();
                agent.push(self.envelope(
                    stop_at,
                    "terminal.run.end",
                    Actor::Agent,
                    ActorBasis::NativeAgentEvent,
                    Some(project),
                    self.harness,
                    serde_json::to_value(&body).unwrap(),
                    None,
                ));
            }
        }
        for at in self.spread(start, span, get("artifact.change"), 8_000) {
            let buckets = [Bucket::S, Bucket::M, Bucket::L];
            let body = ArtifactChange {
                category: FileCategory::Source,
                resource: Some(self.id("res")),
                size_bucket: Some(buckets[self.rng.random_range(0..3) as usize]),
                lines_added: Some(self.rng.random_range(1..400)),
                lines_removed: Some(self.rng.random_range(0..120)),
                revision: None,
                parent_revision: None,
            };
            let project = self.project();
            agent.push(self.envelope(
                at,
                "artifact.change",
                Actor::Agent,
                ActorBasis::NativeAgentEvent,
                Some(project),
                self.harness,
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for (from, to, run) in &windows {
            let (from, to, run) = (*from, *to, run.clone());
            let body = RunStart {
                harness: slug(self.harness),
                model: Some(label("claude-sonnet-4.5")),
            };
            let project = self.project();
            agent.push(self.envelope(
                from,
                "agent.run.start",
                Actor::Agent,
                ActorBasis::NativeAgentEvent,
                Some(project),
                self.harness,
                serde_json::to_value(&body).unwrap(),
                Some(&run),
            ));
            let body = RunEnd {
                status: RunStatus::Completed,
                visible_words: Some(self.rng.random_range(50..4_000)),
                input_tokens: Some(self.rng.random_range(500..90_000)),
                output_tokens: Some(self.rng.random_range(200..20_000)),
            };
            let project = self.project();
            agent.push(self.envelope(
                to,
                "agent.run.end",
                Actor::Agent,
                ActorBasis::NativeAgentEvent,
                Some(project),
                self.harness,
                serde_json::to_value(&body).unwrap(),
                Some(&run),
            ));
        }
        for at in live_at {
            let project = self.project();
            agent.push(self.envelope(
                at,
                "agent.run.liveness",
                Actor::Agent,
                ActorBasis::NativeAgentEvent,
                Some(project),
                self.harness,
                serde_json::to_value(&Empty {}).unwrap(),
                None,
            ));
        }
        for (index, at) in tool_at.into_iter().enumerate() {
            let categories = [
                ToolCategory::Edit,
                ToolCategory::Read,
                ToolCategory::Shell,
                ToolCategory::Search,
                ToolCategory::Test,
            ];
            let tool = categories[index % categories.len()];
            let operation = self.id("tool");
            let signature = self.id("sig");
            let project = self.project();
            let body = ToolStart {
                tool,
                operation_id: operation.clone(),
                signature: Some(signature),
            };
            agent.push(self.envelope(
                at,
                "agent.tool.start",
                Actor::Agent,
                ActorBasis::NativeAgentEvent,
                Some(project),
                self.harness,
                serde_json::to_value(&body).unwrap(),
                None,
            ));
            if index < get("agent.tool.end") as usize {
                let body = ToolEnd {
                    tool,
                    operation_id: operation,
                    result: if index % 7 == 0 {
                        ToolResult::Error
                    } else {
                        ToolResult::Ok
                    },
                };
                let project = self.project();
                agent.push(self.envelope(
                    (at + 1_500).min(start + span - 1),
                    "agent.tool.end",
                    Actor::Agent,
                    ActorBasis::NativeAgentEvent,
                    Some(project),
                    self.harness,
                    serde_json::to_value(&body).unwrap(),
                    None,
                ));
            }
        }
        for (index, at) in self
            .spread(start, span, get("agent.wait.start"), 10_000)
            .into_iter()
            .enumerate()
        {
            let project = self.project();
            let body = WaitStart {
                reason: if index % 3 == 0 {
                    WaitReason::Queue
                } else {
                    WaitReason::Approval
                },
            };
            agent.push(self.envelope(
                at,
                "agent.wait.start",
                Actor::Agent,
                ActorBasis::NativeAgentEvent,
                Some(project),
                self.harness,
                serde_json::to_value(&body).unwrap(),
                None,
            ));
            if index < get("agent.wait.end") as usize {
                let project = self.project();
                agent.push(self.envelope(
                    (at + 20_000).min(start + span - 1),
                    "agent.wait.end",
                    Actor::Agent,
                    ActorBasis::NativeAgentEvent,
                    Some(project),
                    self.harness,
                    serde_json::to_value(&Empty {}).unwrap(),
                    None,
                ));
            }
        }
        // Presence and source health need no project (crates/events/src/payload.rs:294).
        for at in self.spread(start, span, get("presence.change"), 0) {
            let body = Presence {
                state: if self.rng.random_range(0..3) == 0 {
                    PresenceState::Idle
                } else {
                    PresenceState::Active
                },
            };
            human.push(self.envelope(
                at,
                "presence.change",
                Actor::Unknown,
                ActorBasis::ObservedInteraction,
                None,
                "recorder",
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }
        for at in self.spread(start, span, get("source.health"), 0) {
            let body = SourceHealth {
                capabilities: vec![slug("screen_lock"), slug("idle")],
                gap_ms: None,
                code: None,
            };
            human.push(self.envelope(
                at,
                "source.health",
                Actor::Unknown,
                ActorBasis::ObservedInteraction,
                None,
                "recorder",
                serde_json::to_value(&body).unwrap(),
                None,
            ));
        }

        out.append(&mut human);
        out.append(&mut agent);
        out.sort_by_key(|e| e["occurred_at_ms"].as_i64().unwrap_or(0));
        out
    }

    /// The heartbeat body a WakaTime plugin sends. `entity` is what a plugin puts a file path in, and the
    /// server drops it: the model sends one to prove nothing about a path is stored.
    pub fn wakatime_heartbeat(
        &mut self,
        at_ms: i64,
        project: &str,
        category: Option<&str>,
    ) -> Value {
        let mut beat = json!({
            "time": at_ms as f64 / 1000.0,
            "project": project,
            "entity": format!("/home/build/{} Secret.rs", project),
            "type": "file",
            "language": self.language,
            "is_write": self.rng.random_range(0..3) > 0,
            "lineno": self.rng.random_range(1..400),
            "branch": "private-branch",
        });
        if let Some(category) = category {
            beat["category"] = json!(category);
        }
        beat
    }
}

/// Group chronological events the way the recorder sends them: everything that fell in one 10 s slot is one
/// request, and a longer backlog is packed to the 200 event and 512 KiB caps.
pub fn batches(events: &[Value], pack: bool) -> Vec<Vec<Value>> {
    let mut out: Vec<Vec<Value>> = Vec::new();
    let mut current: Vec<Value> = Vec::new();
    let mut bytes = 0usize;
    let mut slot = i64::MIN;
    for event in events {
        let at = event["occurred_at_ms"].as_i64().unwrap_or(0);
        let flush = current.len() >= MAX_BATCH_EVENTS
            || bytes + event.to_string().len() > MAX_BATCH_BYTES
            || (!pack && at / UPLOAD_EVERY_MS != slot && !current.is_empty());
        if flush {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            bytes = 0;
        }
        if !pack {
            slot = at / UPLOAD_EVERY_MS;
        }
        bytes += event.to_string().len();
        current.push(event.clone());
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// A device that is working now. The plan's per-hour rates are applied to wall-clock slots, so a run can hold a
/// chosen rate open for as long as it likes. A count that does not fill an event carries into the next slot
/// instead of being rounded up, which is what keeps a long run on the per-hour rates rather than above them.
pub struct LiveFeed {
    generator: Generator,
    per_second: BTreeMap<&'static str, f64>,
    carry: BTreeMap<&'static str, f64>,
}

impl LiveFeed {
    pub fn new(generator: Generator, variant: u64) -> LiveFeed {
        let per_second: BTreeMap<&'static str, f64> = rates(variant)
            .into_iter()
            .map(|(kind, per_hour)| (kind, per_hour as f64 / 3600.0))
            .collect();
        let carry = per_second.keys().copied().map(|k| (k, 0.0)).collect();
        LiveFeed {
            generator,
            per_second,
            carry,
        }
    }

    pub fn generator_mut(&mut self) -> &mut Generator {
        &mut self.generator
    }

    /// `seconds` of work ending at `end_ms`, oldest first. Nothing here is dated at or after `end_ms`, because
    /// the ingest route refuses an event from the future.
    pub fn slot(&mut self, end_ms: i64, seconds: f64) -> Vec<Value> {
        let span = (seconds * 1000.0) as i64;
        let start = end_ms - span;
        let mut counts: BTreeMap<&'static str, u64> = BTreeMap::new();
        for kind in self.per_second.keys().copied().collect::<Vec<_>>() {
            let rate = self.per_second[&kind];
            let carry = self.carry.entry(kind).or_insert(0.0);
            *carry += rate * seconds;
            let whole = *carry as u64;
            *carry -= whole as f64;
            if whole > 0 {
                counts.insert(kind, whole);
            }
        }
        let mut out = self.generator.session_window(start, span, &counts);
        for event in &mut out {
            let at = event["occurred_at_ms"].as_i64().unwrap_or(start);
            let clamped = at.min(end_ms - 1).max(start);
            event["occurred_at_ms"] = json!(clamped);
        }
        out.sort_by_key(|e| e["occurred_at_ms"].as_i64().unwrap_or(0));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_feed_holds_the_models_rate_over_slots() {
        // The steady and peak phases aim at this: consecutive 10 s slots must add up to the hour's table rather
        // than to a rounded-down fraction of it, because a rate is what the server feels.
        let mut feed = LiveFeed::new(
            Generator::new(7, Uuid::from_u128(3), vec![Uuid::from_u128(9)]),
            1,
        );
        let planned = events_per_hour(1);
        let mut total = 0usize;
        let mut end = 1_700_000_000_000i64;
        for _ in 0..360 {
            let slot = feed.slot(end, 10.0);
            for event in &slot {
                let at = event["occurred_at_ms"].as_i64().unwrap_or(0);
                assert!(
                    (end - 10_000..end).contains(&at),
                    "an event left its slot: {at} before {end}"
                );
                assert!(
                    event["event_id"].is_string(),
                    "a live event needs an id for dedup"
                );
            }
            total += slot.len();
            end += 10_000;
        }
        let drift = total as f64 / planned as f64;
        assert!(
            (0.9..=1.2).contains(&drift),
            "an hour of slots gave {total} events against {planned} planned, a drift of {drift:.2}"
        );
    }

    #[test]
    fn the_reference_month_adds_up_to_the_spec_figures() {
        // M61: the model starts from section 18's own arithmetic.
        assert_eq!(REFERENCE_MEMBERS, 15_488);
        assert_eq!(REFERENCE_TRACKED_HOURS, 109_759);
        assert_eq!(REFERENCE_MINUTES, 6_585_540);
        assert_eq!(REFERENCE_HEARTBEATS, 13_171_080);
        let one = reference(1);
        assert_eq!(one.heartbeats, 13_171_080);
        let per_second = one.average.heartbeats_per_second;
        assert!(
            (per_second - 5.08).abs() < 0.01,
            "section 18 says about 5.08 heartbeats a second, got {per_second}"
        );
        // Heartbeats are 120 per tracked hour, and the hour total is the sum of the rate table.
        assert_eq!(HEARTBEATS_PER_HOUR, 120);
        assert_eq!(events_per_hour(1), 540);
        assert_eq!(one.events, 109_759 * 540);
    }

    #[test]
    fn an_agent_heavy_variant_multiplies_event_volume_not_hours() {
        assert_eq!(events_per_hour(2), 960);
        assert_eq!(events_per_hour(4), 1800);
        let hours = reference(4).tracked_hours;
        assert_eq!(hours, reference(1).tracked_hours, "the same tracked hours");
        assert_eq!(
            rates(4)["editor.heartbeat"],
            120,
            "heartbeats stay one per 30 s of work"
        );
        assert_eq!(rates(4)["agent.tool.start"], 120);
        assert_eq!(
            reference(4).events,
            reference(1).heartbeats + (events_per_hour(4) - 120) as u64 * REFERENCE_TRACKED_HOURS
        );
    }

    #[test]
    fn the_plan_scales_members_and_volume_and_keeps_reference_rates() {
        let full = plan(1.0, 1);
        assert_eq!(full.members, REFERENCE_MEMBERS);
        assert_eq!(full.events, reference(1).events);
        assert_eq!(full.heartbeats, REFERENCE_HEARTBEATS);
        assert_eq!(full.events, full.events_by_type.values().sum::<u64>());
        assert_eq!(full.population_shortfall, 1.0);
        let small = plan(0.01, 2);
        assert_eq!(small.members, 155);
        assert_eq!(small.tracked_minutes, 65_855);
        assert_eq!(small.events, small.events_by_type.values().sum::<u64>());
        assert_eq!(small.events_by_type["editor.heartbeat"], 2 * 65_855);
        // Peaks are the reference average, not the scaled one: 20x and 33x of 5.08 heartbeats a second.
        assert_eq!(small.peaks.len(), 2);
        assert_eq!(small.peaks[0].factor, 20);
        assert_eq!(small.peaks[1].factor, 33);
        assert!(small.peaks[0].rate.heartbeats_per_second > 101.0);
        assert!(small.peaks[0].rate.heartbeats_per_second < 102.0);
        assert!(small.peaks[1].rate.heartbeats_per_second > 167.0);
        assert!(small.peaks[1].rate.heartbeats_per_second < 168.0);
        // 33x of the reference upload rate is the spec's 500/s, which is why that factor is in the list.
        let at_33 = reference(1).average.uploads_per_second * 33.0;
        assert!(at_33 > 500.0 && at_33 < 505.0, "33x is {at_33} uploads/s");
    }

    #[test]
    fn the_model_is_heavier_than_the_specs_own_record_count_and_says_so() {
        // Section 18.1's arithmetic: 360 events an hour, 39,513,240 records a month.
        assert_eq!(SPEC_EVENTS_PER_HOUR, 360);
        assert_eq!(SPEC_RECORDS, 39_513_240);
        // This model's 1x rate table comes to 540 an hour, because it counts the recorder's focus samples and the
        // agent signals the spec lists without a volume. A run is therefore a heavier 1x than the spec's own total,
        // and the report has to say which number a reader is looking at.
        assert_eq!(events_per_hour(1), 540);
        assert!(reference(1).events > SPEC_RECORDS);
        let ratio = reference(1).events as f64 / SPEC_RECORDS as f64;
        assert!(ratio > 1.49 && ratio < 1.51, "ratio {ratio}");
        // Heartbeats alone do match the spec, because that rate is the reference definition.
        assert_eq!(REFERENCE_HEARTBEATS, 13_171_080);
    }

    #[test]
    fn allocation_is_exact_and_deterministic() {
        let parts = allocate(100, &[1, 1, 1]);
        assert_eq!(parts.iter().sum::<u64>(), 100);
        assert_eq!(parts, vec![34, 33, 33]);
        assert_eq!(allocate(0, &[5, 5]), vec![0, 0]);
        assert_eq!(
            allocate(7, &[0, 0]),
            vec![4, 3],
            "ties go to the lower index"
        );
        let big = allocate(13_171_080, &[7; 15_488]);
        assert_eq!(big.iter().sum::<u64>(), 13_171_080);
        assert_eq!(big, allocate(13_171_080, &[7; 15_488]));
    }

    #[test]
    fn members_replay_the_month_exactly_once_each() {
        let p = plan(0.02, 4);
        let people = members(&p, 7);
        assert_eq!(people.len() as u64, p.members);
        assert_eq!(
            people.iter().map(|m| m.minutes).sum::<u64>(),
            p.tracked_minutes
        );
        for kind in p.events_by_type.keys() {
            let sent: u64 = people
                .iter()
                .map(|m| m.day_events.iter().map(|d| d[*kind]).sum::<u64>())
                .sum();
            assert_eq!(sent, p.events_by_type[kind], "{kind}");
        }
        // Deterministic: the same seed gives the same split.
        let again = members(&p, 7);
        assert_eq!(
            people[3].day_minutes, again[3].day_minutes,
            "the same seed plans the same month"
        );
        assert_eq!(people[3].handle, handle(3));
        assert!(
            people
                .iter()
                .all(|m| m.day_minutes.len() as i64 == REPLAY_DAYS)
        );
    }

    #[test]
    fn a_generated_session_sends_every_event_type_the_plan_planned() {
        let p = plan(0.05, 2);
        let people = members(&p, 11);
        let member = people
            .iter()
            .find(|m| m.minutes >= 600)
            .expect("a busy member");
        let device = Uuid::from_u128(4);
        let projects = vec![Uuid::from_u128(40), Uuid::from_u128(41)];
        let mut generator = Generator::new(11, device, projects.clone());
        let start = 1_795_900_000_000_i64;
        let mut planned: BTreeMap<&'static str, u64> = BTreeMap::new();
        for day in 0..REPLAY_DAYS as usize {
            for (kind, count) in &member.day_events[day] {
                *planned.entry(kind).or_default() += count;
            }
        }
        assert!(planned.values().sum::<u64>() > 0);
        // Cut the member's month into sessions of at most 75 min, the last one taking the remainder.
        let mut left = planned.clone();
        let mut events: Vec<Value> = Vec::new();
        let (mut done, mut day) = (0u64, 0i64);
        while done < member.minutes {
            let minutes = (member.minutes - done).min(75);
            let last = done + minutes == member.minutes;
            let mut slice: BTreeMap<&'static str, u64> = BTreeMap::new();
            for (kind, count) in &mut left {
                let take = if last {
                    *count
                } else {
                    (*count * minutes / member.minutes).min(*count)
                };
                *count -= take;
                if take > 0 {
                    slice.insert(*kind, take);
                }
            }
            events.extend(generator.session(start + day * 6 * 3_600_000, minutes, &slice));
            done += minutes;
            day += 1;
        }
        assert_eq!(events.len(), planned.values().sum::<u64>() as usize);
        let mut seen: BTreeMap<String, u64> = BTreeMap::new();
        for event in &events {
            let kind = event["event_type"].as_str().unwrap();
            *seen.entry(kind.to_string()).or_default() += 1;
            assert_eq!(event["device_id"], json!(device));
            // Every envelope survives the server's own parser.
            Event::parse(event).expect("the model's events parse as events");
        }
        for (kind, count) in &planned {
            assert_eq!(seen.get(*kind).copied(), Some(*count), "{kind}");
        }
        // Privacy: no path, no free text, and no unknown field sneaks into an envelope.
        let text = serde_json::to_string(&events).unwrap();
        assert!(!text.contains(".."), "an envelope carries a traversal");
        assert!(!text.contains("Secret"), "an envelope carries a file name");
        assert!(
            events
                .windows(2)
                .all(|w| w[0]["occurred_at_ms"].as_i64().unwrap()
                    <= w[1]["occurred_at_ms"].as_i64().unwrap()),
            "a session is chronological"
        );
    }

    #[test]
    fn batches_respect_the_recorder_caps() {
        let device = Uuid::from_u128(9);
        let mut generator = Generator::new(3, device, vec![Uuid::from_u128(90)]);
        let mut counts: BTreeMap<&'static str, u64> = BTreeMap::new();
        for (kind, rate, _) in RATES_1X {
            counts.insert(kind, rate * 8);
        }
        let events = generator.session(1_795_900_000_000, 8 * 60, &counts);
        let live = batches(&events, false);
        let backlog = batches(&events, true);
        assert!(
            live.len() > backlog.len(),
            "a live cadence sends more, smaller batches"
        );
        for batch in live.iter().chain(backlog.iter()) {
            assert!(batch.len() <= MAX_BATCH_EVENTS, "{} events", batch.len());
            let body = json!({"events": batch}).to_string();
            assert!(
                body.len() <= MAX_BATCH_BYTES + MAX_BATCH_EVENTS,
                "a batch is {} bytes",
                body.len()
            );
        }
        assert_eq!(live.iter().map(|b| b.len()).sum::<usize>(), events.len());
        assert_eq!(backlog.iter().map(|b| b.len()).sum::<usize>(), events.len());
    }

    #[test]
    fn each_member_gets_its_own_client_address() {
        let addresses: Vec<String> = (0..1_000).map(client_address).collect();
        let unique: std::collections::HashSet<&String> = addresses.iter().collect();
        assert_eq!(unique.len(), 1_000, "limits are counted per client address");
        assert_eq!(client_address(0), "203.0.0.1");
    }
}

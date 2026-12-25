// SPDX-License-Identifier: AGPL-3.0-only
//! Event envelope v1 (PRD §14). A device sends nothing but these fields. Every string is a short identifier or
//! label from a restricted alphabet, so a path, command, prompt or file body cannot travel in one.

pub mod feature;
pub mod payload;
mod text;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub use feature::{Evidence, ExtractorDigest, ExtractorId, FeatureRecord, Features};
pub use payload::Payload;
pub use text::{Label, Opaque, Slug};

pub const SCHEMA_VERSION: u32 = 1;
/// The recorder's own look at input in terminals, editors and agent apps. Whatever counted time before it existed
/// must not see it.
pub const PRESENCE_SOURCE: &str = "presence";
/// Maximum measured typing attached to one editor interaction.
pub const EDITOR_TYPING_MS: u32 = 20_000;
/// The recorder's rolling input history bounds both prompt typing and presence.
pub const INPUT_HISTORY_MS: u32 = 15 * 60_000;

/// The only pre-composition activity buckets understood by the recorder and engine.
pub const ENGAGEMENT: [(u32, &str); 4] = [
    (15, "engaged_15s"),
    (30, "engaged_30s"),
    (60, "engaged_60s"),
    (90, "engaged_90s"),
];
/// The latest time an event may claim: 1 January 2100.
const MAX_TIME_MS: i64 = 4_102_444_800_000;
const DAY_MS: u64 = 86_400_000;

/// Source namespaces that belong to research generation. `scenario::generate` stamps `fixture`, and a holdout
/// corpus may name a generator family under the same namespaces. A trace a program made is evidence about a
/// candidate, never a member's measured time, so production intake refuses it rather than letting a generated
/// hour reach a ledger or a leaderboard (M62, I16). `Event::check` does not enforce it: the research simulator
/// generates these envelopes and measures candidates against them, so the wall belongs to the ingest path.
pub const GENERATED_SOURCES: &[&str] = &["fixture", "synthetic", "simulator", "generator"];

/// The reserved namespace a source id sits in. `fixture` and `fixture.slow_hardware` match; `fixtures` and
/// `prefixture` do not, so an ordinary adapter that happens to contain the word keeps working.
pub fn generated_source(source_id: &str) -> Option<&'static str> {
    GENERATED_SOURCES.iter().copied().find(|name| {
        source_id
            .strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || matches!(rest.as_bytes()[0], b'-' | b'_' | b'.'))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    Human,
    Agent,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorBasis {
    ObservedInteraction,
    NativeAgentEvent,
    InferredCorrelation,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectBasis {
    ExplicitMapping,
    ProviderId,
    Workspace,
    LocalRoot,
    Inferred,
    Unknown,
}

/// The envelope exactly as it travels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub schema_version: u32,
    pub event_id: Uuid,
    pub device_id: Uuid,
    pub boot_id: Uuid,
    pub source_id: Slug,
    pub source_version: Label,
    pub sequence: u64,
    pub event_type: String,
    pub actor: Actor,
    pub actor_basis: ActorBasis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub project_basis: ProjectBasis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<Opaque>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_task_id: Option<Opaque>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<Opaque>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run_id: Option<Opaque>,
    pub occurred_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monotonic_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coverage: Vec<Slug>,
    #[serde(default = "empty_object")]
    pub payload: serde_json::Value,
}

fn empty_object() -> serde_json::Value {
    serde_json::Value::Object(Default::default())
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Rejected {
    #[error("unknown schema version {0}")]
    Schema(u32),
    #[error("unknown event type")]
    EventType,
    #[error("payload does not match the event type")]
    Payload,
    #[error("time out of range")]
    Time,
    #[error("a duration is only allowed on a span event, from 1 ms to 24 h")]
    Duration,
    #[error("this event type needs a project")]
    Project,
    #[error("this actor cannot report this event type")]
    Actor,
    #[error("too many coverage flags")]
    Coverage,
    #[error("feature record is not valid")]
    Feature(#[from] feature::RecordError),
    #[error("feature record does not describe this event")]
    FeatureIdentity,
}

/// A checked event: the envelope and its typed payload.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub envelope: Envelope,
    pub payload: Payload,
}

impl Event {
    pub fn check(envelope: Envelope) -> Result<Self, Rejected> {
        if envelope.schema_version != SCHEMA_VERSION {
            return Err(Rejected::Schema(envelope.schema_version));
        }
        let mut payload = Payload::parse(&envelope.event_type, &envelope.payload)?;
        if !(0..=MAX_TIME_MS).contains(&envelope.occurred_at_ms) {
            return Err(Rejected::Time);
        }
        match (payload.is_span(), envelope.duration_ms) {
            (true, Some(ms)) if (1..=DAY_MS).contains(&ms) => {}
            (false, None) => {}
            _ => return Err(Rejected::Duration),
        }
        // Only the recorder knows the prompt's word count. Enforce the observable limits here.
        match &payload {
            Payload::HumanSpan(span) if span.typed_ms > Some(EDITOR_TYPING_MS) => {
                return Err(Rejected::Payload);
            }
            Payload::Prompt(prompt)
                if prompt.typed_ms.max(prompt.present_ms) > Some(INPUT_HISTORY_MS) =>
            {
                return Err(Rejected::Payload);
            }
            _ => {}
        }
        if envelope.project_id.is_none() && payload.needs_project() {
            return Err(Rejected::Project);
        }
        if !payload.actor_allowed(envelope.actor) {
            return Err(Rejected::Actor);
        }
        // A check names what it could have evaluated, and a long list names everything, which says nothing.
        if matches!(&payload, Payload::Test(check) | Payload::Build(check) if check.revisions.len() > 8)
        {
            return Err(Rejected::Payload);
        }
        if envelope.coverage.len() > 16
            || matches!(&payload, Payload::SourceHealth(health) if health.capabilities.len() > 16)
        {
            return Err(Rejected::Coverage);
        }
        // A record arrives in whatever order its producer used. Normalizing keeps a replay
        // byte-identical, so the stored digest does not depend on that order.
        if let Payload::FeatureRecord(record) = &mut payload {
            record.normalize();
        }
        // A record describes one event, so it may not point at another one or at another project.
        if let Payload::FeatureRecord(record) = &payload {
            record.validate().map_err(Rejected::Feature)?;
            if record.event_id != envelope.event_id
                || envelope.project_id != Some(record.project_id)
            {
                return Err(Rejected::FeatureIdentity);
            }
        }
        // Store the canonical payload, so equal events always serialize the same way.
        let mut envelope = envelope;
        envelope.payload = payload.to_value();
        Ok(Event { envelope, payload })
    }

    pub fn parse(json: &serde_json::Value) -> Result<Self, Rejected> {
        let envelope: Envelope = Envelope::deserialize(json).map_err(|_| Rejected::Payload)?;
        Self::check(envelope)
    }

    /// Canonical JSON: object keys sorted, no insignificant whitespace.
    pub fn canonical(&self) -> String {
        // Most events fit, and growing a string for each one was a tenth of what hashing a history cost.
        let mut json = Vec::with_capacity(768);
        self.write_canonical(&mut json);
        String::from_utf8(json).expect("JSON is UTF-8")
    }

    fn write_canonical(&self, json: &mut Vec<u8>) {
        json.clear();
        serde_json::to_writer(json, &Canonical::of(&self.envelope))
            .expect("an envelope always serializes");
    }

    pub fn digest(&self) -> [u8; 32] {
        self.digest_with_buffer(&mut Vec::with_capacity(768))
    }

    /// Reuse the JSON allocation across a replay. The buffer is overwritten for each event.
    pub fn digest_with_buffer(&self, json: &mut Vec<u8>) -> [u8; 32] {
        self.write_canonical(json);
        Sha256::digest(json).into()
    }
}

/// The envelope with its fields in key order, so canonical JSON is written in one pass instead of through a tree.
/// Taking the envelope apart means a new field can't be left out of the digest unnoticed.
#[derive(Serialize)]
struct Canonical<'a> {
    actor: &'a Actor,
    actor_basis: &'a ActorBasis,
    boot_id: &'a Uuid,
    #[serde(skip_serializing_if = "<[Slug]>::is_empty")]
    coverage: &'a [Slug],
    device_id: &'a Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: &'a Option<u64>,
    event_id: &'a Uuid,
    event_type: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    monotonic_ms: &'a Option<u64>,
    occurred_at_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_run_id: &'a Option<Opaque>,
    payload: &'a serde_json::Value,
    project_basis: &'a ProjectBasis,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: &'a Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    root_task_id: &'a Option<Opaque>,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_id: &'a Option<Opaque>,
    schema_version: u32,
    sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: &'a Option<Opaque>,
    source_id: &'a Slug,
    source_version: &'a Label,
}

impl<'a> Canonical<'a> {
    fn of(envelope: &'a Envelope) -> Self {
        let Envelope {
            schema_version,
            event_id,
            device_id,
            boot_id,
            source_id,
            source_version,
            sequence,
            event_type,
            actor,
            actor_basis,
            project_id,
            project_basis,
            session_id,
            root_task_id,
            run_id,
            parent_run_id,
            occurred_at_ms,
            monotonic_ms,
            duration_ms,
            coverage,
            payload,
        } = envelope;
        Canonical {
            actor,
            actor_basis,
            boot_id,
            coverage,
            device_id,
            duration_ms,
            event_id,
            event_type,
            monotonic_ms,
            occurred_at_ms: *occurred_at_ms,
            parent_run_id,
            payload,
            project_basis,
            project_id,
            root_task_id,
            run_id,
            schema_version: *schema_version,
            sequence: *sequence,
            session_id,
            source_id,
            source_version,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feature::RecordError;
    use serde_json::{Value, json};

    pub fn sample(event_type: &str, actor: &str, payload: Value) -> Value {
        json!({
            "schema_version": 1, "event_id": Uuid::from_u128(1), "device_id": Uuid::from_u128(2),
            "boot_id": Uuid::from_u128(3), "source_id": "vscode", "source_version": "0.6.0",
            "sequence": 1, "event_type": event_type, "actor": actor, "actor_basis": "observed_interaction",
            "project_id": Uuid::from_u128(4), "project_basis": "workspace",
            "occurred_at_ms": 1_795_903_200_000_i64, "payload": payload,
        })
    }

    #[test]
    fn a_check_names_the_revisions_it_could_have_evaluated_and_no_more_than_eight() {
        let revision = |n: u32| format!("rev-{n}");
        let check = |count: u32| {
            let revisions: Vec<String> = (0..count).map(revision).collect();
            sample(
                "test.result",
                "agent",
                json!({ "outcome": "pass", "revisions": revisions }),
            )
        };
        let parsed = Event::parse(&check(8)).unwrap();
        assert_eq!(
            Event::parse(&parsed.canonical().parse::<Value>().unwrap()),
            Ok(parsed)
        );
        assert_eq!(Event::parse(&check(9)), Err(Rejected::Payload));
        // A change carries the digest it left and the one it started from, and nothing that names a path.
        let change = sample(
            "artifact.change",
            "agent",
            json!({ "category": "source", "resource": "r1", "revision": "rev-a", "parent_revision": "rev-b" }),
        );
        assert!(Event::parse(&change).is_ok());
        let path = sample(
            "artifact.change",
            "agent",
            json!({ "category": "source", "revision": "/home/me/src/main.rs" }),
        );
        assert_eq!(Event::parse(&path), Err(Rejected::Payload));
        // An older recorder sends neither field, and both still parse.
        assert!(
            Event::parse(&sample(
                "test.result",
                "agent",
                json!({ "outcome": "pass" })
            ))
            .is_ok()
        );
    }

    #[test]
    fn canonical_json_is_the_sorted_tree_whatever_is_filled_in() {
        let bare = sample(
            "editor.heartbeat",
            "unknown",
            json!({"write": true, "language": "C++"}),
        );
        let mut full = bare.clone();
        for (key, value) in [
            ("session_id", json!("s1")),
            ("root_task_id", json!("t1")),
            ("run_id", json!("r1")),
            ("parent_run_id", json!("r0")),
            ("monotonic_ms", json!(7)),
            ("coverage", json!(["agent_liveness", "focus"])),
        ] {
            full[key] = value;
        }
        let mut span = sample(
            "human.activity.span",
            "human",
            json!({"surface": "editor", "activity": "edit"}),
        );
        span["duration_ms"] = json!(1000);
        for value in [bare, full, span] {
            let event = Event::parse(&value).unwrap();
            let tree = serde_json::to_value(&event.envelope).unwrap().to_string();
            assert_eq!(event.canonical(), tree);
            let mut scratch = vec![1; 4096];
            let expected: [u8; 32] = Sha256::digest(tree.as_bytes()).into();
            assert_eq!(event.digest_with_buffer(&mut scratch), expected);
            assert_eq!(event.digest(), expected);
        }
    }

    #[test]
    fn a_checked_event_keeps_only_listed_fields() {
        let ok = sample(
            "editor.heartbeat",
            "unknown",
            json!({"language": "Rust", "write": true}),
        );
        assert!(Event::parse(&ok).is_ok());
        let mut extra = ok.clone();
        extra["cwd"] = json!("/home/me/secret");
        assert_eq!(Event::parse(&extra), Err(Rejected::Payload));
        let prompt = sample(
            "human.prompt.submit",
            "human",
            json!({"turn_id": "t1", "prompt": "fix my bank app"}),
        );
        assert_eq!(Event::parse(&prompt), Err(Rejected::Payload));
    }

    #[test]
    fn a_generated_source_namespace_is_recognized_exactly() {
        for reserved in [
            "fixture",
            "synthetic",
            "simulator",
            "generator",
            "fixture.slow_hardware",
            "synthetic-2",
        ] {
            assert!(
                generated_source(reserved).is_some(),
                "{reserved} is a generator namespace"
            );
        }
        // A name that only sounds like one of them is still an ordinary adapter.
        for allowed in [
            "fixtures",
            "synthetical",
            "generatorx",
            "vscode",
            "my.simulatorx",
        ] {
            assert_eq!(generated_source(allowed), None, "{allowed} is not reserved");
        }
        assert_eq!(generated_source("fixture"), Some("fixture"));
        assert_eq!(generated_source("fixture.quiet_reading"), Some("fixture"));
        // The envelopes themselves stay parseable: research measures candidates against exactly these.
        let mut event = sample(
            "editor.heartbeat",
            "unknown",
            json!({"language": "Rust", "write": true}),
        );
        event["source_id"] = json!("fixture");
        assert!(Event::parse(&event).is_ok());
    }

    #[test]
    fn paths_and_free_text_cannot_hide_in_a_string_field() {
        for (field, value) in [
            ("entity", "/home/me/a.rs"),
            ("entity", "a b"),
            ("language", "../etc/passwd"),
        ] {
            let mut payload = json!({"write": false});
            payload[field] = json!(value);
            assert!(
                Event::parse(&sample("editor.heartbeat", "unknown", payload)).is_err(),
                "{field}={value}"
            );
        }
        let mut long = sample("agent.run.liveness", "agent", json!({}));
        long["session_id"] = json!("x".repeat(200));
        assert!(Event::parse(&long).is_err());
    }

    #[test]
    fn measured_input_cannot_reach_beyond_the_recorders_history() {
        let mut span = sample(
            "human.activity.span",
            "human",
            json!({"surface": "editor", "activity": "navigate"}),
        );
        span["duration_ms"] = json!(1000);
        let prompt = sample("human.prompt.submit", "human", json!({"turn_id": "t"}));
        for (mut event, field, limit) in [
            (span, "typed_ms", 20_000u32),
            (prompt.clone(), "typed_ms", 900_000),
            (prompt, "present_ms", 900_000),
        ] {
            assert!(Event::parse(&event).is_ok());
            for ms in [0, limit] {
                event["payload"][field] = json!(ms);
                assert!(Event::parse(&event).is_ok());
            }
            for ms in [limit + 1, u32::MAX] {
                event["payload"][field] = json!(ms);
                assert_eq!(Event::parse(&event), Err(Rejected::Payload));
            }
        }
    }

    #[test]
    fn agents_cannot_claim_to_be_people_and_only_spans_have_durations() {
        let span = |actor: &str, duration: Option<u64>| {
            let mut event = sample(
                "human.activity.span",
                actor,
                json!({"surface": "editor", "activity": "edit"}),
            );
            if let Some(ms) = duration {
                event["duration_ms"] = json!(ms);
            }
            Event::parse(&event)
        };
        assert!(span("human", Some(5_000)).is_ok());
        assert_eq!(span("agent", Some(5_000)), Err(Rejected::Actor));
        assert_eq!(span("human", None), Err(Rejected::Duration));
        assert_eq!(span("human", Some(90_000_000)), Err(Rejected::Duration));
        let run = sample(
            "agent.run.start",
            "human",
            json!({"harness": "claude-code"}),
        );
        assert_eq!(Event::parse(&run), Err(Rejected::Actor));
        let mut unknown = sample("editor.heartbeat", "unknown", json!({"write": false}));
        unknown["schema_version"] = json!(2);
        assert_eq!(Event::parse(&unknown), Err(Rejected::Schema(2)));
    }

    #[test]
    fn capability_claims_are_bounded_and_cannot_assert_verification() {
        let report = |payload| sample("source.health", "unknown", payload);
        assert!(Event::parse(&report(json!({"capabilities": vec!["screen_lock"; 16]}))).is_ok());
        assert_eq!(
            Event::parse(&report(json!({"capabilities": vec!["screen_lock"; 17]}))),
            Err(Rejected::Coverage)
        );
        assert_eq!(
            Event::parse(&report(json!({"provider_verified": true}))),
            Err(Rejected::Payload)
        );
    }

    #[test]
    fn canonical_envelope_keys_are_sorted() {
        let event = Event::parse(&sample(
            "editor.heartbeat",
            "unknown",
            json!({"write": false, "language": "rust", "editor": "vscode"}),
        ))
        .unwrap();
        let canonical = event.canonical();
        let positions: Vec<_> = [
            "actor",
            "actor_basis",
            "boot_id",
            "device_id",
            "event_id",
            "event_type",
            "occurred_at_ms",
            "payload",
            "project_basis",
            "project_id",
            "schema_version",
            "sequence",
            "source_id",
            "source_version",
        ]
        .iter()
        .map(|key| canonical.find(&format!("\"{key}\":")).unwrap())
        .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(canonical.contains("\"editor\":\"vscode\",\"language\":\"rust\",\"write\":false"));
    }

    #[test]
    fn equal_events_have_equal_digests() {
        let a = Event::parse(&sample(
            "agent.run.end",
            "agent",
            json!({"status": "completed"}),
        ))
        .unwrap();
        let b = Event::parse(&sample(
            "agent.run.end",
            "agent",
            json!({"status": "completed", "visible_words": null}),
        ))
        .unwrap();
        assert_eq!(a.digest(), b.digest());
    }

    /// A record that passes every check, so each case below breaks exactly one thing. It travels as the
    /// payload of a `feature.record` event whose own id and project are the record's, which is the identity
    /// rule `check` enforces.
    fn record(event_id: Uuid, project_id: Uuid) -> Value {
        json!({
            "schema_version": 2, "feature_schema_version": 1,
            "extractor_id": "local-intent-v1",
            "extractor_digest": format!("sha256:{}", "ab".repeat(32)),
            "event_id": event_id, "project_id": project_id, "source_group": "hook",
            "features": {
                "intent": ["debug"], "intent_confidence": 750,
                "constraint_count": 2, "constraint_bucket": "s",
                "structural": ["source_modified", "test_changed"], "structural_confidence": 875,
                "evidence": {
                    "origin": "native_hook", "mode": "inferred", "clock": "local",
                    "capabilities": ["prompt_lexicon"],
                },
            },
            "observed_at_ms": 1_795_903_200_000_i64,
        })
    }

    fn reported(payload: Value) -> Value {
        sample("feature.record", "human", payload)
    }

    /// M30: a record only survives the strict decode if it is the closed shape. Anything else, however
    /// plausible it looks to a client, is refused before it can be stored.
    #[test]
    fn a_record_is_the_closed_shape_or_nothing() {
        let base = record(Uuid::from_u128(1), Uuid::from_u128(4));
        assert!(
            Event::parse(&reported(base.clone())).is_ok(),
            "{:?}",
            Event::parse(&reported(base.clone()))
        );

        // A field the contract never promised, or a name from outside a closed set.
        let mut extra = base.clone();
        extra["payload"] = json!({"prompt": "fix my bank app"});
        assert_eq!(Event::parse(&reported(extra)), Err(Rejected::Payload));
        let mut word = base.clone();
        word["features"]["intent"] = json!(["fix the login page"]);
        assert_eq!(Event::parse(&reported(word)), Err(Rejected::Payload));
        let mut state = base.clone();
        state["source_group"] = json!("claude-code");
        assert_eq!(Event::parse(&reported(state)), Err(Rejected::Payload));
        let mut maker = base.clone();
        maker["extractor_id"] = json!("gpt-4-turbo");
        assert_eq!(Event::parse(&reported(maker)), Err(Rejected::Payload));
        let mut sum = base.clone();
        sum["extractor_digest"] = json!("md5:deadbeef");
        assert_eq!(Event::parse(&reported(sum)), Err(Rejected::Payload));

        // Text where an identifier belongs, however it arrives: a path, a sentence, an oversized run.
        let mut path = base.clone();
        path["features"]["evidence"]["capabilities"] = json!(["/home/me/a.rs"]);
        assert_eq!(Event::parse(&reported(path)), Err(Rejected::Payload));
        let mut sentence = base.clone();
        sentence["features"]["evidence"]["capabilities"] =
            json!(["ask marsh.prieto@example-corp.invalid"]);
        assert_eq!(Event::parse(&reported(sentence)), Err(Rejected::Payload));
        let mut long = base.clone();
        long["task_link"] = json!({"basis": "native", "id": "t".repeat(200)});
        assert_eq!(Event::parse(&reported(long)), Err(Rejected::Payload));

        // Numbers, bounded. A confidence that is not one of the levels, or a count past the cap, is not a
        // big value: it is a value the contract does not have.
        let mut sure = base.clone();
        sure["features"]["intent_confidence"] = json!(790);
        assert_eq!(Event::parse(&reported(sure)), Err(Rejected::Payload));
        let mut sure = base.clone();
        sure["features"]["intent_confidence"] = json!(1.7);
        assert!(Event::parse(&reported(sure)).is_err());
        let mut many = base.clone();
        many["features"]["constraint_count"] = json!(300);
        assert!(Event::parse(&reported(many)).is_err());
        let mut graded = base.clone();
        graded["features"]["constraint_count"] = json!(5);
        assert!(
            Event::parse(&reported(graded)).is_err(),
            "five constraints are not bucket s"
        );

        // Lists have caps, and a label listed twice is two claims about one thing.
        let mut piled = base.clone();
        piled["features"]["evidence"]["capabilities"] = json!(vec!["prompt_lexicon"; 17]);
        assert_eq!(
            Event::parse(&reported(piled)),
            Err(Rejected::Feature(RecordError::TooManyItems {
                field: "capabilities",
                max: 16,
            }))
        );
        let mut twice = base.clone();
        twice["features"]["structural"] =
            json!(["source_modified", "source_modified", "test_changed"]);
        assert_eq!(
            Event::parse(&reported(twice)),
            Err(Rejected::Feature(RecordError::RepeatedLabel {
                field: "structural"
            }))
        );

        // A record that contradicts itself, or says nothing was missing when nothing was derived.
        let mixed = {
            let mut both = base.clone();
            both["missing"] = json!(["intent"]);
            both
        };
        assert_eq!(
            Event::parse(&reported(mixed)),
            Err(Rejected::Feature(RecordError::Contradiction {
                field: "intent"
            }))
        );
        let naked = {
            let mut none = base.clone();
            none["features"]
                .as_object_mut()
                .unwrap()
                .remove("intent_confidence");
            none
        };
        assert_eq!(
            Event::parse(&reported(naked)),
            Err(Rejected::Feature(RecordError::ConfidenceRequired {
                field: "intent"
            }))
        );

        // Wrong versions, and a time the world has not reached.
        let stale = {
            let mut old = base.clone();
            old["schema_version"] = json!(1);
            old
        };
        assert_eq!(
            Event::parse(&reported(stale)),
            Err(Rejected::Feature(RecordError::Schema(1)))
        );
        let ahead = {
            let mut later = base.clone();
            later["observed_at_ms"] = json!(9_000_000_000_000_000_i64);
            later
        };
        assert_eq!(
            Event::parse(&reported(ahead)),
            Err(Rejected::Feature(RecordError::Time))
        );

        // A record that describes some other event, or some other project.
        let foreign = record(Uuid::from_u128(9), Uuid::from_u128(4));
        assert_eq!(
            Event::parse(&reported(foreign)),
            Err(Rejected::FeatureIdentity)
        );
        let borrowed = record(Uuid::from_u128(1), Uuid::from_u128(9));
        assert_eq!(
            Event::parse(&reported(borrowed)),
            Err(Rejected::FeatureIdentity)
        );
        let mut alone = reported(base.clone());
        alone["project_id"] = json!(null);
        assert_eq!(Event::parse(&alone), Err(Rejected::Project));

        // And a record is still a record when its labels arrive in another order: normalizing keeps the
        // digest of a replay stable.
        let shuffled = {
            let mut other = record(Uuid::from_u128(1), Uuid::from_u128(4));
            other["features"]["structural"] = json!(["test_changed", "source_modified"]);
            other
        };
        let a = Event::parse(&reported(base)).unwrap();
        let b = Event::parse(&reported(shuffled)).unwrap();
        assert_eq!(a.digest(), b.digest());
    }
}

// SPDX-License-Identifier: AGPL-3.0-only
//! Event envelope v1 (PRD §14). A device sends nothing but these fields. Every string is a short identifier or
//! label from a restricted alphabet, so a path, command, prompt or file body cannot travel in one.

pub mod payload;
mod text;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub use payload::Payload;
pub use text::{Label, Opaque, Slug};

pub const SCHEMA_VERSION: u32 = 1;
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
        let payload = Payload::parse(&envelope.event_type, &envelope.payload)?;
        if !(0..=MAX_TIME_MS).contains(&envelope.occurred_at_ms) {
            return Err(Rejected::Time);
        }
        match (payload.is_span(), envelope.duration_ms) {
            (true, Some(ms)) if (1..=DAY_MS).contains(&ms) => {}
            (false, None) => {}
            _ => return Err(Rejected::Duration),
        }
        if envelope.project_id.is_none() && payload.needs_project() {
            return Err(Rejected::Project);
        }
        if !payload.actor_allowed(envelope.actor) {
            return Err(Rejected::Actor);
        }
        if envelope.coverage.len() > 16
            || matches!(&payload, Payload::SourceHealth(health) if health.capabilities.len() > 16)
        {
            return Err(Rejected::Coverage);
        }
        // Store the canonical payload, so equal events always serialize the same way.
        let mut envelope = envelope;
        envelope.payload = payload.to_value();
        Ok(Event { envelope, payload })
    }

    pub fn parse(json: &serde_json::Value) -> Result<Self, Rejected> {
        let envelope: Envelope =
            serde_json::from_value(json.clone()).map_err(|_| Rejected::Payload)?;
        Self::check(envelope)
    }

    /// Canonical JSON: object keys sorted, no insignificant whitespace.
    pub fn canonical(&self) -> String {
        serde_json::to_value(&self.envelope)
            .expect("an envelope always serializes")
            .to_string()
    }

    pub fn digest(&self) -> [u8; 32] {
        Sha256::digest(self.canonical().as_bytes()).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
}

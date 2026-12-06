// SPDX-License-Identifier: AGPL-3.0-only
//! M30: a malformed feature event is refused, and the feature record is added without disturbing
//! the payloads that already travelled.

use serde_json::{Value, json};
use std::collections::BTreeSet;
use tandem_events::Payload;
use tandem_events::feature::{Intent, MAX_INTENTS, MAX_MISSING, MAX_SOURCE_EVENTS, RecordError};
use tandem_events::{Event, Rejected};
use uuid::Uuid;

const EVENT: Uuid = Uuid::from_u128(0xe5);
const PROJECT: Uuid = Uuid::from_u128(0xd3);

/// A record as a device would send it: closed labels, bounded lists, quantized confidence.
pub fn record() -> Value {
    json!({
        "schema_version": 2,
        "feature_schema_version": 1,
        "extractor_id": "local-intent-v1",
        "extractor_digest": format!("sha256:{}", "a".repeat(64)),
        "event_id": EVENT,
        "project_id": PROJECT,
        "source_event_ids": ["op-1", "op-2"],
        "source_group": "harness_local",
        "task_link": { "id": "objective-1", "basis": "inferred" },
        "features": {
            "intent": ["debug", "test"],
            "intent_confidence": 750,
            "constraint_count": 2,
            "constraint_bucket": "s",
            "references_feedback": true,
            "has_hypothesis": true,
            "has_reasoning": false,
            "specificity": "referenced",
            "similarity_bucket": "distinct",
            "provenance": ["local_input_corroboration"],
            "evaluation": ["ran_test"],
            "evaluation_confidence": 500,
            "structural": ["source_modified"],
            "structural_confidence": 1000,
            "dependency_changed": false,
            "added_bucket": "m",
            "removed_bucket": "xs",
            "revert": "net_zero_change",
            "investigation": ["check_transition"],
            "execution_relevance": ["task_linked_edit"],
            "continuity": ["resource_overlap"],
            "evidence": {
                "origin": "native_hook",
                "mode": "observed",
                "clock": "synchronized",
                "capabilities": ["hooks"]
            }
        },
        "missing": ["composition_ms"],
        "observed_at_ms": 1_796_550_000_000_i64,
    })
}

fn envelope(body: Value) -> Value {
    json!({
        "schema_version": 1, "event_id": EVENT, "device_id": Uuid::from_u128(2),
        "boot_id": Uuid::from_u128(3), "source_id": "claude", "source_version": "0.6.0",
        "sequence": 1, "event_type": "feature.record", "actor": "unknown",
        "actor_basis": "native_agent_event", "project_id": PROJECT,
        "project_basis": "explicit_mapping", "occurred_at_ms": 1_796_550_000_000_i64,
        "payload": body,
    })
}

fn accept(body: Value) -> Result<Event, Rejected> {
    Event::parse(&envelope(body))
}

#[test]
fn a_valid_record_travels_and_replays_to_the_same_digest() {
    let event = accept(record()).expect("the sample record is valid");
    let Payload::FeatureRecord(parsed) = &event.payload else {
        panic!("expected a feature record payload");
    };
    assert_eq!(parsed.event_id, EVENT);
    assert_eq!(parsed.features.intent, vec![Intent::Debug, Intent::Test]);
    assert_eq!(event.digest(), accept(record()).unwrap().digest());

    // Label order from the producer does not survive into the stored envelope.
    let mut shuffled = record();
    shuffled["features"]["intent"] = json!(["test", "debug"]);
    shuffled["source_event_ids"] = json!(["op-2", "op-1"]);
    let normalized = accept(shuffled).unwrap();
    assert_eq!(normalized.digest(), event.digest());
}

#[test]
fn unknown_fields_are_rejected_at_every_level() {
    assert!(accept(record()).is_ok());
    for (path, value) in [
        ("prompt_text", json!("fix my bank app")),
        ("raw_text", json!("secret")),
        ("confidence", json!(0.9)),
        ("notes", json!("a sentence about the person")),
    ] {
        let mut extra = record();
        extra[path] = value;
        assert_eq!(accept(extra), Err(Rejected::Payload), "top level {path}");
    }
    for key in ["raw_prompt", "excerpt", "embedding", "free_text", "fraud"] {
        let mut extra = record();
        extra["features"][key] = json!("anything");
        assert_eq!(accept(extra), Err(Rejected::Payload), "features.{key}");
        let mut deep = record();
        deep["features"]["evidence"][key] = json!("anything");
        assert_eq!(accept(deep), Err(Rejected::Payload), "evidence.{key}");
    }
    let mut path = record();
    path["task_link"]["cwd"] = json!("/home/me/secret");
    assert_eq!(accept(path), Err(Rejected::Payload));
}

#[test]
fn arbitrary_strings_are_not_valid_labels() {
    let cases: Vec<(&str, Value)> = vec![
        ("source_group", json!("my-own-group")),
        ("extractor_id", json!("whatever the model said")),
        ("extractor_id", json!("local-intent")),
        ("extractor_id", json!("../local-intent-v1")),
        ("extractor_id", json!("local-intent-v0")),
        ("extractor_digest", json!("sha256:example")),
        (
            "extractor_digest",
            json!("md5:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        ),
        (
            "extractor_digest",
            json!("sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        ),
        ("project_id", json!("project-uuid")),
        ("event_id", json!("opaque-event-id")),
        ("observed_at_ms", json!("yesterday")),
    ];
    for (field, value) in cases {
        let mut body = record();
        let shown = value.to_string();
        body[field] = value;
        assert_eq!(accept(body), Err(Rejected::Payload), "{field}={shown}");
    }
    // A path cannot hide inside an opaque id, even though the alphabet allows dots and colons.
    let mut body = record();
    body["source_event_ids"] = json!(["/home/me/a.rs"]);
    assert_eq!(accept(body), Err(Rejected::Payload));
    let mut linked = record();
    linked["task_link"]["id"] = json!("objective 1 with a sentence");
    assert_eq!(accept(linked), Err(Rejected::Payload));
}

#[test]
fn enum_values_outside_the_closed_list_are_rejected() {
    let mut body = record();
    // "investigate" appears in the spec's illustration but is not in the closed intent list.
    body["features"]["intent"] = json!(["debug", "investigate"]);
    assert_eq!(accept(body), Err(Rejected::Payload));

    for (path, value) in [
        ("source_group", json!("provider")),
        ("features.specificity", json!("precise")),
        ("features.similarity_bucket", json!("fraudulent")),
        ("features.provenance", json!(["copied_from_a_friend"])),
        ("features.evaluation", json!(["judged_bad"])),
        ("features.structural", json!(["rewritten"])),
        ("features.revert", json!("guessed")),
        ("features.evidence.mode", json!("assumed")),
        ("features.evidence.clock", json!("close_enough")),
        ("missing", json!(["everything"])),
        ("task_link.basis", json!("probably")),
    ] {
        let mut body = record();
        set(&mut body, path, value.clone());
        assert_eq!(accept(body), Err(Rejected::Payload), "{path}={value}");
    }
}

/// Write a dotted field path into a JSON object.
fn set(body: &mut Value, path: &str, value: Value) {
    let parts: Vec<&str> = path.split('.').collect();
    let mut cursor = body;
    for part in &parts[..parts.len() - 1] {
        cursor = &mut cursor[*part];
    }
    cursor[parts[parts.len() - 1]] = value;
}

#[test]
fn oversized_arrays_are_rejected() {
    let mut body = record();
    body["source_event_ids"] = json!(
        (0..MAX_SOURCE_EVENTS + 1)
            .map(|i| format!("op-{i}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        accept(body),
        Err(Rejected::Feature(RecordError::TooManyItems {
            field: "source_event_ids",
            max: MAX_SOURCE_EVENTS
        }))
    );

    // The bound is on items, not on bytes: 1 000 short labels are still too many.
    let mut body = record();
    body["features"]["intent"] = json!(["plan", "implement", "debug", "explain", "compare"]);
    assert_eq!(
        accept(body.clone()),
        Err(Rejected::Feature(RecordError::TooManyItems {
            field: "intent",
            max: MAX_INTENTS
        }))
    );

    // A repeated label is a second vote for one observation, so it is refused.
    let mut body = record();
    body["features"]["intent"] = json!(["debug", "debug"]);
    assert_eq!(
        accept(body),
        Err(Rejected::Feature(RecordError::RepeatedLabel {
            field: "intent"
        }))
    );

    let mut body = record();
    body["missing"] = json!(
        (0..MAX_MISSING + 1)
            .map(|i| match i {
                0 => "composition_ms",
                1 => "intent",
                2 => "constraint_count",
                3 => "specificity",
                4 => "similarity",
                5 => "provenance",
                6 => "evaluation",
                7 => "structural_change",
                8 => "investigation",
                9 => "execution_relevance",
                10 => "continuity",
                11 => "clock_quality",
                _ => "composition_ms",
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(
        accept(body),
        Err(Rejected::Feature(RecordError::TooManyItems {
            field: "missing",
            max: MAX_MISSING
        }))
    );
}

#[test]
fn nonfinite_and_fractional_numbers_cannot_enter_a_record() {
    // The wire itself cannot carry a NaN or an Infinity: JSON parsing refuses them.
    for raw in [
        r#"{"confidence": NaN}"#,
        r#"{"confidence": Infinity}"#,
        r#"{"confidence": -Infinity}"#,
    ] {
        assert!(serde_json::from_str::<Value>(raw).is_err(), "{raw}");
    }
    // A number that would overflow to infinity never becomes a value at all.
    assert!(serde_json::from_str::<Value>(r#"{"observed_at_ms": 1e400}"#).is_err());

    for (path, value) in [
        ("features.intent_confidence", json!(0.9)),
        ("features.intent_confidence", json!("high")),
        ("features.intent_confidence", json!(null)),
        ("features.intent_confidence", json!(300.5)),
        ("features.evaluation_confidence", json!(1e300)),
        ("features.constraint_count", json!(300)),
        ("features.constraint_count", json!(-1)),
        ("observed_at_ms", json!(1_796_550_000_000.5)),
        ("schema_version", json!(4_294_967_296u64)),
        ("schema_version", json!("2")),
    ] {
        let mut body = record();
        set(&mut body, path, value.clone());
        assert_eq!(accept(body), Err(Rejected::Payload), "{path}={value}");
    }
    // A negative time is a well-formed number, so validation, not decoding, is what refuses it.
    let mut body = record();
    body["observed_at_ms"] = json!(-5);
    assert_eq!(accept(body), Err(Rejected::Feature(RecordError::Time)));
    // A number wider than u64 cannot even become a JSON value on this wire.
    assert!(serde_json::to_value(99_999_999_999_999_999_999_999u128).is_err());
    // A confidence must be one of the quantized levels, never an exact guess.
    let mut body = record();
    body["features"]["intent_confidence"] = json!(751);
    assert_eq!(accept(body), Err(Rejected::Payload));
}

#[test]
fn a_record_that_contradicts_itself_is_refused() {
    let mut body = record();
    body["missing"] = json!(["composition_ms", "intent"]);
    assert_eq!(
        accept(body),
        Err(Rejected::Feature(RecordError::Contradiction {
            field: "intent"
        }))
    );

    let mut body = record();
    body["features"]["provenance"] = json!(["measured_composition"]);
    body["missing"] = json!(["composition_ms"]);
    assert_eq!(
        accept(body),
        Err(Rejected::Feature(RecordError::Contradiction {
            field: "composition_ms"
        }))
    );

    let mut body = record();
    body["features"]["structural_confidence"] = json!(0);
    assert_eq!(
        accept(body),
        Err(Rejected::Feature(RecordError::ConfidenceRequired {
            field: "structural"
        }))
    );

    // The bucket has to agree with the count it summarizes.
    for bucket in ["xs", "m", "l", "xl"] {
        let mut body = record();
        body["features"]["constraint_bucket"] = json!(bucket);
        assert_eq!(
            accept(body),
            Err(Rejected::Feature(RecordError::ConstraintBucket)),
            "two constraints are not {bucket}"
        );
    }

    let mut body = record();
    body["schema_version"] = json!(1);
    assert_eq!(accept(body), Err(Rejected::Feature(RecordError::Schema(1))));
    let mut body = record();
    body["feature_schema_version"] = json!(7);
    assert_eq!(
        accept(body),
        Err(Rejected::Feature(RecordError::FeatureSchema(7)))
    );
    let mut body = record();
    body["observed_at_ms"] = json!(4_102_444_800_001_i64);
    assert_eq!(accept(body), Err(Rejected::Feature(RecordError::Time)));
}

#[test]
fn a_record_must_describe_the_event_it_travels_in() {
    let mut body = record();
    body["event_id"] = json!(Uuid::from_u128(0x99));
    assert_eq!(accept(body), Err(Rejected::FeatureIdentity));

    let mut body = record();
    body["project_id"] = json!(Uuid::from_u128(0x77));
    assert_eq!(accept(body), Err(Rejected::FeatureIdentity));
}

#[test]
fn every_earlier_payload_still_parses_under_its_own_name() {
    // The record is additive: the original 25 event types keep their names and their order.
    const ORIGINAL: [&str; 25] = [
        "editor.heartbeat",
        "human.activity.span",
        "focus.sample",
        "presence.change",
        "human.prompt.submit",
        "human.intervention",
        "agent.run.start",
        "agent.run.liveness",
        "agent.run.end",
        "agent.tool.start",
        "agent.tool.end",
        "agent.wait.start",
        "agent.wait.end",
        "artifact.change",
        "terminal.run.start",
        "terminal.run.end",
        "test.result",
        "build.result",
        "preview.activity",
        "research.activity",
        "git.commit",
        "git.push",
        "ci.result",
        "source.health",
        "project.mapping",
    ];
    assert_eq!(&Payload::TYPES[..25], &ORIGINAL[..]);
    assert_eq!(Payload::TYPES[25], "feature.record");
    let listed: BTreeSet<&str> = Payload::TYPES.iter().copied().collect();
    assert_eq!(listed.len(), Payload::TYPES.len(), "event types are unique");
    for name in ORIGINAL {
        assert!(listed.contains(name), "{name} vanished");
    }
}

#[test]
fn an_empty_or_wrongly_typed_payload_for_another_event_type_still_fails() {
    // Adding a variant must not make any other type looser.
    assert_eq!(
        Payload::parse("test.result", &json!({})),
        Err(Rejected::Payload)
    );
    assert_eq!(
        Payload::parse("feature.record", &json!({})),
        Err(Rejected::Payload)
    );
    assert!(matches!(
        Payload::parse("agent.run.liveness", &json!({})),
        Ok(Payload::Liveness(_))
    ));
    assert_eq!(
        Payload::parse("feature.record", &record()).map(|p| p.event_type()),
        Ok("feature.record")
    );
}

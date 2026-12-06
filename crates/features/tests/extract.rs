// SPDX-License-Identifier: AGPL-3.0-only
//! The local extractor: PRD §5.2, §5.3 and M12, M13, M14, M27, M28, M29, M30 of §17.1.
//!
//! These tests are about what a record may hold. The two strongest are
//! `every_record_string_is_schema_vocabulary` and `no_input_fragment_survives_extraction`: together
//! they say the prompt and the diff were read and then dropped, which is the privacy claim the whole
//! crate rests on.

mod common;

use common::{T0, opaque, project};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tandem_features::{
    Bucket, ClockQuality, ComponentRef, Confidence, ContinuitySignal, DIFF_EXTRACTOR_ID,
    DiffContext, DraftSource, EvaluationKind, Event, EvidenceMode, EvidenceOrigin, FeatureDraft,
    FeatureRecord, Features, Intent, InvestigationSignal, MAX_MISSING, MissingField,
    PROMPT_EXTRACTOR_ID, Payload, PromptContext, Provenance, RecordContext, RecordError, Rejected,
    RelevanceSignal, RevertIndicator, SimilarityBucket, Slug, SourceGroup, Specificity,
    StructuralChange, TaskLink, TaskLinkBasis, Uuid, diff_features, diff_rules_digest,
    extract_diff_features, extract_prompt_features, prompt_extractor_id, prompt_features,
    prompt_rules_digest,
};

// ─────────────────────────── fixtures ───────────────────────────

fn identity(event: u128) -> RecordContext {
    let mut ctx = RecordContext::new(Uuid::from_u128(event), project(1), T0);
    ctx.origin = EvidenceOrigin::LocalAdapter;
    ctx.clock = ClockQuality::Local;
    ctx.source_group = SourceGroup::EditorExtension;
    ctx
}

fn prompt_ctx(event: u128) -> PromptContext {
    PromptContext {
        identity: identity(event),
        ..PromptContext::default()
    }
}

fn diff_ctx(event: u128) -> DiffContext {
    DiffContext {
        identity: identity(event),
        ..DiffContext::default()
    }
}

/// Words no rule table looks at, so filler changes the length of a prompt and nothing else.
const NEUTRAL: &[&str] = &[
    "cat", "sat", "mat", "lake", "hill", "tree", "blue", "quiet", "morning", "window", "garden",
    "stone", "river", "cloud", "meadow",
];

fn filler(words: usize) -> String {
    (0..words)
        .map(|i| NEUTRAL[i % NEUTRAL.len()])
        .collect::<Vec<_>>()
        .join(" ")
}

/// A file section as `git diff` writes one, with the header lines the parser has to skip.
fn touched(path: &str, added: &[&str], removed: &[&str]) -> String {
    let mut out = format!(
        "diff --git a/{path} b/{path}\nindex 0a1b2c3..4d5e6f7 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,{n} +1,{n} @@\n",
        n = added.len() + removed.len()
    );
    for line in removed {
        out.push_str(&format!("-{line}\n"));
    }
    for line in added {
        out.push_str(&format!("+{line}\n"));
    }
    out
}

fn added_file(path: &str, lines: &[&str]) -> String {
    let mut out = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\nindex 0000000..4d5e6f7\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    for line in lines {
        out.push_str(&format!("+{line}\n"));
    }
    out
}

fn deleted_file(path: &str, lines: &[&str]) -> String {
    let mut out = format!(
        "diff --git a/{path} b/{path}\ndeleted file mode 100644\nindex 0a1b2c3..0000000\n--- a/{path}\n+++ /dev/null\n@@ -1,{} +0,0 @@\n",
        lines.len()
    );
    for line in lines {
        out.push_str(&format!("-{line}\n"));
    }
    out
}

// ─────────────────── M30: the record is a closed schema ───────────────────

#[test]
fn extraction_is_deterministic_and_names_its_rules() {
    let prompt_text = "fix the crash in the parser and add a regression test, keep it under 200ms";
    let prompt = extract_prompt_features(prompt_text, &prompt_ctx(10));
    assert_eq!(
        prompt,
        extract_prompt_features(prompt_text, &prompt_ctx(10))
    );
    prompt.validate().expect("prompt record is valid");

    let diff = touched("src/main.rs", &["fn main() {}"], &["fn old() {}"]);
    let record = extract_diff_features(&diff, &diff_ctx(11));
    assert_eq!(record, extract_diff_features(&diff, &diff_ctx(11)));
    record.validate().expect("diff record is valid");

    // Each family names the rule tables it read, and only its own.
    assert_eq!(prompt.extractor_id.as_str(), "local-intent-v1");
    assert_eq!(record.extractor_id.as_str(), "local-diff-v1");
    assert_eq!(prompt.extractor_digest, prompt_rules_digest());
    assert_eq!(record.extractor_digest, diff_rules_digest());
    assert_eq!(prompt_rules_digest(), prompt_rules_digest());
    assert_eq!(diff_rules_digest(), diff_rules_digest());
    assert_ne!(prompt_rules_digest(), diff_rules_digest());
    for digest in [&prompt.extractor_digest, &record.extractor_digest] {
        let hex = digest
            .as_str()
            .strip_prefix("sha256:")
            .expect("digest prefix");
        assert_eq!(hex.len(), 64, "{digest}");
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));
    }
    assert_eq!(prompt.schema_version, 2);
    assert_eq!(prompt.feature_schema_version, 1);
}

#[test]
fn record_identity_comes_from_the_context_only() {
    let ctx = PromptContext {
        identity: RecordContext {
            source_event_ids: vec![opaque("evt-2"), opaque("evt-1")],
            task_link: Some(TaskLink {
                id: opaque("task-9"),
                basis: TaskLinkBasis::Native,
            }),
            capabilities: vec![Slug::new("vscode").unwrap()],
            ..identity(20)
        },
        ..PromptContext::default()
    };
    let record = extract_prompt_features("explain the login flow", &ctx);
    assert_eq!(record.event_id, ctx.identity.event_id);
    assert_eq!(record.project_id, ctx.identity.project_id);
    assert_eq!(record.observed_at_ms, ctx.identity.observed_at_ms);
    assert_eq!(record.source_group, SourceGroup::EditorExtension);
    assert_eq!(
        record.source_event_ids,
        vec![opaque("evt-1"), opaque("evt-2")],
        "source ids are put in order, so a replay is byte-identical"
    );
    assert_eq!(
        record.task_link.as_ref().map(|link| link.id.as_str()),
        Some("task-9")
    );
    assert_eq!(
        record.features.evidence.origin,
        EvidenceOrigin::LocalAdapter
    );
    assert_eq!(record.features.evidence.clock, ClockQuality::Local);
    assert_eq!(
        record.features.evidence.capabilities,
        vec![Slug::new("vscode").unwrap()]
    );
    // A prompt is inferred from words; a diff is observed structure.
    assert_eq!(record.features.evidence.mode, EvidenceMode::Inferred);
    let diff = extract_diff_features(&touched("src/a.rs", &["x"], &[]), &diff_ctx(20));
    assert_eq!(diff.features.evidence.mode, EvidenceMode::Observed);
}

#[test]
fn unknown_fields_and_arbitrary_strings_are_refused_on_decode() {
    let record = extract_prompt_features("fix the crash in the parser", &prompt_ctx(30));
    let clean = serde_json::to_value(&record).unwrap();
    let refused = |value: Value, at: &str| {
        assert!(
            serde_json::from_value::<FeatureRecord>(value).is_err(),
            "{at}: should not decode"
        );
    };

    let mut extra = clean.clone();
    extra["sentiment"] = json!("negative");
    refused(extra, "unknown record field");
    let mut extra = clean.clone();
    extra["features"]["fraud_score"] = json!(0.9);
    refused(extra, "unknown features field");
    let mut extra = clean.clone();
    extra["features"]["evidence"]["vendor_verified"] = json!(true);
    refused(extra, "unknown evidence field");
    let mut extra = clean.clone();
    extra["task_link"] = json!({ "id": "task-1", "basis": "native", "owner": "me" });
    refused(extra, "unknown task link field");

    let mut loose = clean.clone();
    loose["features"]["intent"] = json!(["definitely a real intent"]);
    refused(loose, "open intent string");
    let mut loose = clean.clone();
    loose["features"]["constraint_bucket"] = json!("enormous");
    refused(loose, "bucket outside the enum");
    let mut loose = clean.clone();
    loose["extractor_id"] = json!("anything at all");
    refused(loose, "extractor id outside its pattern");
    let mut loose = clean.clone();
    loose["extractor_digest"] = json!("md5:deadbeef");
    refused(loose, "digest outside its pattern");
    let mut loose = clean.clone();
    loose["source_event_ids"] = json!(["../etc/passwd"]);
    refused(loose, "opaque id holding a path");

    // Numbers have to be the integer the schema declares, and a confidence has to be a level.
    for bad in ["0.5", "1.0", "\"500\"", "null", "1234", "3000"] {
        let mut loose = clean.clone();
        loose["features"]["intent_confidence"] = serde_json::from_str::<Value>(bad).unwrap();
        refused(loose, &format!("confidence written as {bad}"));
    }
    let mut loose = clean.clone();
    loose["observed_at_ms"] = json!(1.5);
    refused(loose, "fractional timestamp");
    let mut loose = clean.clone();
    loose["observed_at_ms"] = json!("1795903200000");
    refused(loose, "timestamp as text");
    let mut loose = clean.clone();
    loose["features"]["constraint_count"] = json!(-1);
    refused(loose, "negative constraint count");

    // A record cannot describe a different event than the envelope it travels in.
    let mut borrowed = clean.clone();
    borrowed["event_id"] = json!(Uuid::from_u128(999));
    let envelope = json!({
        "schema_version": 1, "event_id": record.event_id, "device_id": Uuid::from_u128(2),
        "boot_id": Uuid::from_u128(3), "source_id": "vscode", "source_version": "1",
        "sequence": 1, "event_type": "feature.record", "actor": "human",
        "actor_basis": "observed_interaction", "project_basis": "workspace",
        "project_id": record.project_id, "occurred_at_ms": record.observed_at_ms,
        "payload": borrowed,
    });
    assert_eq!(Event::parse(&envelope), Err(Rejected::FeatureIdentity));
}

#[test]
fn validate_refutes_counts_and_contradictions_it_cannot_check_on_decode() {
    let record = extract_prompt_features("fix the failing test", &prompt_ctx(31));

    let mut too_many = record.clone();
    too_many.features.intent = vec![Intent::Plan; 5];
    assert_eq!(
        too_many.validate(),
        Err(RecordError::TooManyItems {
            field: "intent",
            max: 4
        })
    );

    let mut repeated = record.clone();
    repeated.features.provenance = vec![Provenance::PasteObserved, Provenance::PasteObserved];
    assert_eq!(
        repeated.validate(),
        Err(RecordError::RepeatedLabel {
            field: "provenance"
        })
    );

    let mut repeated_ids = record.clone();
    repeated_ids.source_event_ids = vec![opaque("a"), opaque("a")];
    assert_eq!(
        repeated_ids.validate(),
        Err(RecordError::RepeatedLabel {
            field: "source_event_ids"
        })
    );

    let mut contradicted = record.clone();
    contradicted.missing.push(MissingField::Intent);
    assert_eq!(
        contradicted.validate(),
        Err(RecordError::Contradiction { field: "intent" })
    );

    let mut unconfident = record.clone();
    unconfident.features.intent_confidence = Confidence::NONE;
    assert_eq!(
        unconfident.validate(),
        Err(RecordError::ConfidenceRequired { field: "intent" })
    );

    let mut miscounted = record.clone();
    miscounted.features.constraint_count = 4;
    assert_eq!(miscounted.validate(), Err(RecordError::ConstraintBucket));

    let mut over = record.clone();
    over.features.constraint_count = 65;
    over.features.constraint_bucket = Bucket::Xl;
    assert_eq!(over.validate(), Err(RecordError::ConstraintCount(65)));

    let mut stale = record.clone();
    stale.schema_version = 1;
    assert_eq!(stale.validate(), Err(RecordError::Schema(1)));
    let mut stale = record.clone();
    stale.feature_schema_version = 7;
    assert_eq!(stale.validate(), Err(RecordError::FeatureSchema(7)));
    let mut future = record.clone();
    future.observed_at_ms = 4_102_444_800_001;
    assert_eq!(future.validate(), Err(RecordError::Time));

    // The extractor itself never emits a record validate() can refuse.
    assert_eq!(record.validate(), Ok(()));
    assert_eq!(
        extract_diff_features("garbage", &diff_ctx(31)).validate(),
        Ok(())
    );
}

// ─────────────────── prompt features ───────────────────

#[test]
fn intent_labels_come_from_the_closed_table() {
    // Goldens for the current rule table, compared as sets: several intents can be present at once,
    // and the order the record reports them in is by rule score.
    let cases: &[(&str, &[Intent], Confidence)] = &[
        (
            "fix the crash, add a regression test",
            &[Intent::Debug, Intent::Implement, Intent::Test],
            Confidence::FULL,
        ),
        (
            "explain what does the retry do, and why",
            &[Intent::Explain],
            Confidence::FULL,
        ),
        (
            "compare the two options: which is better",
            &[Intent::Compare],
            Confidence::FULL,
        ),
        ("test", &[Intent::Test], Confidence::HIGH),
        (
            "learn how do i read the documentation",
            &[Intent::Learn],
            Confidence::FULL,
        ),
        (
            "undo the change and adjust the wording",
            &[Intent::Revise],
            Confidence::FULL,
        ),
        (
            "break it down into steps and plan the architecture",
            &[Intent::Plan],
            Confidence::FULL,
        ),
        (
            "refactor this handler to use the new client",
            &[Intent::Implement],
            Confidence::MEDIUM,
        ),
        ("hello there", &[Intent::Other], Confidence::LOW),
    ];
    for (text, expected, confidence) in cases {
        let record = extract_prompt_features(text, &prompt_ctx(50));
        let got: BTreeSet<Intent> = record.features.intent.iter().copied().collect();
        assert_eq!(
            got,
            expected.iter().copied().collect::<BTreeSet<_>>(),
            "{text:?}"
        );
        assert!(record.features.intent.len() <= 4, "{text:?}");
        assert_eq!(&record.features.intent_confidence, confidence, "{text:?}");
        assert!(!record.missing.contains(&MissingField::Intent), "{text:?}");
    }
    // One label per intent, however often its phrases appear.
    let noisy = extract_prompt_features(
        "fix the bug, debug the failure, why is it broken, what is wrong here",
        &prompt_ctx(51),
    );
    assert_eq!(
        noisy
            .features
            .intent
            .iter()
            .filter(|i| **i == Intent::Debug)
            .count(),
        1
    );
}

#[test]
fn constraints_count_separately_from_intent() {
    let text = "do not touch the public api, keep it under 200ms, without adding a dependency, \
                while the database stays offline";
    let record = extract_prompt_features(text, &prompt_ctx(70));
    assert_eq!(record.features.constraint_count, 4, "four stated limits");
    assert_eq!(record.features.constraint_bucket, Bucket::M);
    // A request is not a constraint.
    let plain = extract_prompt_features("add an export button", &prompt_ctx(71));
    assert_eq!(plain.features.constraint_count, 0);
    assert_eq!(plain.features.constraint_bucket, Bucket::Xs);
    assert!(plain.missing.contains(&MissingField::ConstraintCount));
    // Intent and constraints move apart: this one has neither, and that is a gap, not a zero claim.
    let quiet = extract_prompt_features("hello there", &prompt_ctx(72));
    assert_eq!(quiet.features.intent, vec![Intent::Other]);
    assert!(quiet.missing.contains(&MissingField::ConstraintCount));
}

#[test]
fn hypotheses_reasoning_and_feedback_are_lexical_flags() {
    let record = extract_prompt_features(
        "I think the bug is in the parser because it splits too early",
        &prompt_ctx(80),
    );
    assert!(record.features.has_hypothesis);
    assert!(record.features.has_reasoning);
    assert!(!record.features.references_feedback);

    let record = extract_prompt_features(
        "as discussed in the review, the output is wrong",
        &prompt_ctx(81),
    );
    assert!(record.features.references_feedback);
    assert_eq!(record.features.intent, vec![Intent::Debug]);
}

#[test]
fn a_named_component_is_referenced_without_keeping_its_name() {
    let ctx = PromptContext {
        components: vec![
            ComponentRef {
                alias: "the parser".into(),
                id: opaque("res-1"),
            },
            ComponentRef {
                alias: "btn-submit".into(),
                id: opaque("res-2"),
            },
        ],
        name_known_components: true,
        ..prompt_ctx(110)
    };
    let record = extract_prompt_features("why is the Parser slow? ask btn_submit about it", &ctx);
    assert_eq!(record.features.specificity, Specificity::Referenced);
    assert!(!record.missing.contains(&MissingField::Specificity));
    // Naming a part is a claim about the words. It is not evidence the person inspected anything, so
    // the evaluation labels stay empty until a caller reports events that show some.
    assert!(record.features.evaluation.is_empty());
    assert!(record.missing.contains(&MissingField::Evaluation));
    let serialized = serde_json::to_string(&record).unwrap();
    assert!(
        !serialized.contains("parser"),
        "an alias must not survive: {serialized}"
    );
    assert!(
        !serialized.contains("submit"),
        "an alias must not survive: {serialized}"
    );

    // A component the list does not know reads as generic, which says nothing about its quality.
    let generic = extract_prompt_features(
        "why is the Parser slow? ask btn_submit about it",
        &PromptContext {
            name_known_components: true,
            ..prompt_ctx(110)
        },
    );
    assert_eq!(generic.features.specificity, Specificity::Generic);
    assert_eq!(generic.features.intent, record.features.intent);

    // With no list to check against, "generic" cannot be claimed, and the gap says so.
    let blind = extract_prompt_features(
        "why is the Parser slow? ask btn_submit about it",
        &prompt_ctx(111),
    );
    assert_eq!(blind.features.specificity, Specificity::Unknown);
    assert!(blind.missing.contains(&MissingField::Specificity));
}

#[test]
fn execution_evidence_fills_relevance_continuity_and_evaluation() {
    let ctx = PromptContext {
        composition_ms: Some(42_000),
        source_reported_generated: Some(true),
        input_corroborated: Some(true),
        paste_observed: Some(false),
        reads_linked_resource: true,
        edits_linked_resource: true,
        runs_linked_operation: true,
        operation_progress: true,
        waited_ms: Some(30_000),
        verified_artifact: true,
        shares_resource: true,
        has_objective_edge: true,
        is_revision_of: true,
        references_observed_check: true,
        observed_evaluation: vec![EvaluationKind::RanTest, EvaluationKind::UsedPreview],
        ..prompt_ctx(120)
    };
    let record = extract_prompt_features("run the test suite again, it is still failing", &ctx);
    assert_eq!(
        record.features.execution_relevance,
        vec![
            RelevanceSignal::TaskLinkedRead,
            RelevanceSignal::TaskLinkedEdit,
            RelevanceSignal::TaskLinkedOperation,
            RelevanceSignal::OperationProgress,
            RelevanceSignal::OperationWait,
            RelevanceSignal::VerifiedArtifact,
        ]
    );
    assert_eq!(
        record.features.continuity,
        vec![
            ContinuitySignal::ResourceOverlap,
            ContinuitySignal::ObjectiveEdge,
            ContinuitySignal::RevisionRelation,
        ]
    );
    assert_eq!(
        record.features.evaluation,
        vec![EvaluationKind::RanTest, EvaluationKind::UsedPreview]
    );
    assert_eq!(record.features.evaluation_confidence, Confidence::HIGH);
    assert_eq!(
        record.features.specificity,
        Specificity::Referenced,
        "a named check id"
    );
    assert!(
        record
            .features
            .provenance
            .contains(&Provenance::MeasuredComposition)
    );
    assert!(
        record
            .features
            .provenance
            .contains(&Provenance::SourceReportedGenerated)
    );
    assert!(
        record
            .features
            .provenance
            .contains(&Provenance::LocalInputCorroboration)
    );
    assert!(
        !record
            .features
            .provenance
            .contains(&Provenance::PasteObserved)
    );
    assert!(
        record
            .features
            .investigation
            .contains(&InvestigationSignal::CheckTransition)
    );
    assert!(!record.missing.contains(&MissingField::Evaluation));
    assert!(!record.missing.contains(&MissingField::CompositionMs));
    assert!(!record.missing.contains(&MissingField::ExecutionRelevance));
    assert!(!record.missing.contains(&MissingField::Continuity));
    record.validate().expect("valid");

    // A check transition is a phrase in the words, not a flag a caller can set.
    let quiet = extract_prompt_features("run the test suite again", &ctx);
    assert!(
        !quiet
            .features
            .investigation
            .contains(&InvestigationSignal::CheckTransition)
    );

    // Evidence absent is a gap, never a claim that nothing happened.
    let bare = extract_prompt_features("run the test suite again", &prompt_ctx(121));
    assert!(bare.features.investigation.is_empty());
    assert!(bare.features.execution_relevance.is_empty());
    assert!(bare.features.continuity.is_empty());
    assert!(bare.missing.contains(&MissingField::ExecutionRelevance));
    assert!(bare.missing.contains(&MissingField::Continuity));
}

// ─────────────────── M12, M13, M14 ───────────────────

/// M12: no rule looks at how long the prompt was.
#[test]
fn short_prompts_are_not_penalized_by_length() {
    let base = "fix the failing test";
    let short = extract_prompt_features(base, &prompt_ctx(60));
    assert!(short.features.intent.contains(&Intent::Debug));
    assert_eq!(short.features.intent_confidence, Confidence::FULL);

    for words in [1usize, 2, 3, 10, 50, 500, 5_000, 30_000] {
        let padded = format!("{base} {}", filler(words));
        let long = extract_prompt_features(&padded, &prompt_ctx(60));
        assert_eq!(
            long.features.intent, short.features.intent,
            "intent moved at {words} words"
        );
        assert_eq!(
            long.features.intent_confidence, short.features.intent_confidence,
            "confidence moved at {words} words"
        );
        assert_eq!(
            long.features.constraint_count,
            short.features.constraint_count
        );
        assert_eq!(long.features.has_reasoning, short.features.has_reasoning);
        assert_eq!(long.missing, short.missing);
        assert_eq!(long, short, "the whole record moved at {words} words");
    }

    // A prompt shorter than a paragraph is still read, and a wall of text costs bounded work.
    let single = extract_prompt_features("why?", &prompt_ctx(63));
    assert_eq!(single.features.intent, vec![Intent::Explain]);
    let wall = format!("fix the failing test {}", "cat ".repeat(6_000));
    let last = extract_prompt_features(&wall, &prompt_ctx(64));
    assert_eq!(
        last.features.intent, short.features.intent,
        "the token cap cut off the answer"
    );
}

/// M13, M14: repetition earns one provenance label and nothing else.
#[test]
fn repetition_is_provenance_never_a_verdict() {
    let repeated = extract_prompt_features(
        "fix the failing test",
        &PromptContext {
            similarity: Some(SimilarityBucket::Repeat),
            ..prompt_ctx(90)
        },
    );
    let plain = extract_prompt_features("fix the failing test", &prompt_ctx(90));

    assert!(
        repeated
            .features
            .provenance
            .contains(&Provenance::RepetitionObserved)
    );
    assert_eq!(repeated.features.specificity, Specificity::Repeated);
    assert_eq!(
        repeated.features.similarity_bucket,
        SimilarityBucket::Repeat
    );

    // Everything repetition is not allowed to touch stayed put.
    assert_eq!(repeated.features.intent, plain.features.intent);
    assert_eq!(
        repeated.features.intent_confidence,
        plain.features.intent_confidence
    );
    assert_eq!(
        repeated.features.constraint_count,
        plain.features.constraint_count
    );
    assert_eq!(repeated.features.evidence, plain.features.evidence);
    let expected: BTreeSet<MissingField> = plain
        .missing
        .iter()
        .copied()
        .filter(|field| {
            !matches!(
                field,
                MissingField::Similarity | MissingField::Specificity | MissingField::Provenance
            )
        })
        .collect();
    assert_eq!(
        repeated.missing.iter().copied().collect::<BTreeSet<_>>(),
        expected,
        "repetition may only account for its own three labels"
    );

    // Nothing in the schema can hold a judgement about the person, so none appears.
    let serialized = serde_json::to_string(&repeated).unwrap().to_lowercase();
    for banned in [
        "fraud",
        "cheat",
        "trust",
        "suspect",
        "verdict",
        "risk",
        "flagged",
        "liar",
        "punish",
        "malicious",
        "suspicious",
        "abuse",
        "dishonest",
        "penalty",
        "shadow",
    ] {
        assert!(
            !serialized.contains(banned),
            "a record held {banned:?}: {serialized}"
        );
    }
    assert!(repeated.features.provenance.len() <= 6);
}

#[test]
fn an_unmeasured_similarity_is_a_gap_not_a_claim() {
    let record = extract_prompt_features("fix the failing test", &prompt_ctx(95));
    assert_eq!(record.features.similarity_bucket, SimilarityBucket::Unknown);
    assert!(record.missing.contains(&MissingField::Similarity));
    assert!(
        !record
            .features
            .provenance
            .contains(&Provenance::RepetitionObserved)
    );
    assert!(!record.features.provenance.contains(&Provenance::Unknown));
}

// ─────────────────── M27: a gap is a flag, not a negative label ───────────────────

#[test]
fn a_prompt_that_cannot_be_read_reports_gaps() {
    for text in [
        "",
        "   \n\t ",
        "你好，請幫忙",
        "🎉🎉",
        "\u{1}\u{2}",
        "--- ***",
    ] {
        let draft = prompt_features(text, &prompt_ctx(130));
        assert!(
            draft.features.intent.is_empty(),
            "{text:?}: claimed an intent"
        );
        assert!(draft.missing.contains(&MissingField::Intent), "{text:?}");
        assert_eq!(draft.features.intent_confidence, Confidence::NONE);
        assert!(
            draft.missing.contains(&MissingField::Specificity),
            "{text:?}"
        );
        assert_eq!(draft.features.specificity, Specificity::Unknown);
        assert!(
            draft.missing.contains(&MissingField::Provenance),
            "{text:?}"
        );
        assert!(draft.features.provenance.is_empty(), "{text:?}");
        assert!(
            draft.missing.contains(&MissingField::Evaluation),
            "{text:?}"
        );
        assert!(
            draft.missing.contains(&MissingField::StructuralChange),
            "{text:?}"
        );
        assert!(draft.features.structural.is_empty());
        assert_eq!(draft.ran, vec![DraftSource::PromptLexical]);
        let record = draft.into_record(
            &identity(130),
            tandem_features::prompt_extractor_id(),
            prompt_rules_digest(),
        );
        record.validate().expect("a gap record is valid");
    }
}

#[test]
fn a_diff_that_cannot_be_parsed_reports_a_gap() {
    for diff in [
        "",
        "   \n",
        "this is prose, not a patch\n",
        "diff --git\n",
        "@@ -1,1 @@\n",
    ] {
        let draft = diff_features(diff, &diff_ctx(150));
        assert!(
            draft.features.structural.is_empty(),
            "{diff:?}: claimed a change"
        );
        assert!(!draft.features.dependency_changed);
        assert!(draft.features.revert.is_none());
        assert!(draft.features.added_bucket.is_none(), "{diff:?}");
        assert!(draft.features.removed_bucket.is_none(), "{diff:?}");
        assert_eq!(draft.features.structural_confidence, Confidence::NONE);
        assert!(
            draft.missing.contains(&MissingField::StructuralChange),
            "{diff:?}"
        );
        // A diff never claims what the author meant.
        assert!(draft.features.intent.is_empty());
        assert!(draft.missing.contains(&MissingField::Intent));
        assert_eq!(draft.ran, vec![DraftSource::DiffStructure]);
        draft
            .into_record(
                &identity(150),
                tandem_features::diff_extractor_id(),
                diff_rules_digest(),
            )
            .validate()
            .expect("a gap record is valid");
    }
}

#[test]
fn a_partly_readable_diff_keeps_what_it_read() {
    let diff = format!(
        "nonsense line\n{}",
        touched("src/app.rs", &["fn a() {}"], &[])
    );
    let record = extract_diff_features(&diff, &diff_ctx(151));
    assert_eq!(
        record.features.structural,
        vec![StructuralChange::SourceModified]
    );
    assert_eq!(record.features.added_bucket, Some(Bucket::S));
    assert_eq!(record.features.removed_bucket, Some(Bucket::Xs));
    // Lines the parser could not place weaken its confidence; they do not invent a category.
    assert_eq!(record.features.structural_confidence, Confidence::HIGH);
    assert!(!record.missing.contains(&MissingField::StructuralChange));
    record.validate().expect("valid");
}

// ─────────────────── diff features ───────────────────

#[test]
fn a_diff_yields_categories_and_buckets_only() {
    let mut diff = String::new();
    diff.push_str(&touched(
        "src/main.rs",
        &["let x = compute_tax_owed(1);"],
        &["let y = 1;"],
    ));
    diff.push_str(&added_file(
        "src/parse.rs",
        &["fn parse() {}", "fn rest() {}"],
    ));
    diff.push_str(&touched(
        "tests/parse_test.rs",
        &["assert!(true);"],
        &["assert!(false);"],
    ));
    diff.push_str(&touched("docs/readme.md", &["See the guide."], &[]));
    diff.push_str(&touched(
        "Cargo.toml",
        &["serde = \"1\""],
        &["serde = \"0.9\""],
    ));
    diff.push_str(&touched("assets/logo.png", &[], &["binary bytes"]));
    diff.push_str(&touched("design/home.fig", &["frame"], &[]));
    diff.push_str(&touched("config/app.yaml", &["port: 8080"], &[]));
    diff.push_str(&deleted_file("src/old.rs", &["fn old() {}"]));
    diff.push_str(&touched("data/ledger.csv", &["1,2"], &[]));

    let record = extract_diff_features(&diff, &diff_ctx(160));
    assert_eq!(
        record.features.structural,
        vec![
            StructuralChange::SourceAdded,
            StructuralChange::SourceModified,
            StructuralChange::SourceRemoved,
            StructuralChange::TestChanged,
            StructuralChange::DocsChanged,
            StructuralChange::ConfigChanged,
            StructuralChange::DependencyChanged,
            StructuralChange::AssetChanged,
            StructuralChange::DesignChanged,
            StructuralChange::Other,
        ],
        "one label per category the patch touched, in declaration order"
    );
    assert!(record.features.dependency_changed);
    assert_eq!(record.features.added_bucket, Some(Bucket::L));
    assert_eq!(record.features.removed_bucket, Some(Bucket::M));
    assert_eq!(
        record.features.revert,
        Some(RevertIndicator::FileRemoved),
        "the strongest sign"
    );
    assert_eq!(record.features.structural_confidence, Confidence::FULL);
    assert!(
        record
            .features
            .investigation
            .contains(&InvestigationSignal::AlternativeChange)
    );
    record.validate().expect("valid");

    // No path, identifier or line body survived the parse.
    let serialized = serde_json::to_string(&record).unwrap().to_lowercase();
    for needle in [
        "main",
        "parse",
        "compute_tax",
        "cargo",
        "logo",
        "readme",
        "ledger",
        "assert",
        "binary",
        "guide",
        "frame",
        "port",
        "old.rs",
        ".fig",
        ".csv",
        "serde",
        "dev/null",
        "index",
    ] {
        assert!(!serialized.contains(needle), "the record kept {needle:?}");
    }
}

#[test]
fn line_counts_travel_as_buckets() {
    for (count, expected) in [
        (1usize, Some(Bucket::S)),
        (3, Some(Bucket::M)),
        (6, Some(Bucket::L)),
        (11, Some(Bucket::Xl)),
    ] {
        let lines = (0..count).map(|i| format!("line {i}")).collect::<Vec<_>>();
        let refs = lines.iter().map(String::as_str).collect::<Vec<_>>();
        let record = extract_diff_features(&touched("src/x.rs", &refs, &[]), &diff_ctx(170));
        assert_eq!(
            record.features.added_bucket, expected,
            "{count} added lines"
        );
        assert_eq!(
            record.features.removed_bucket,
            Some(Bucket::Xs),
            "nothing was removed"
        );
    }
}

#[test]
fn a_long_line_is_no_heavier_than_a_short_one() {
    let long = extract_diff_features(
        &touched("src/x.rs", &["a".repeat(600).as_str()], &[]),
        &diff_ctx(190),
    );
    let short = extract_diff_features(&touched("src/x.rs", &["b"], &[]), &diff_ctx(190));
    assert_eq!(long.features.added_bucket, short.features.added_bucket);
    assert_eq!(long.features.structural, short.features.structural);
}

#[test]
fn revert_indicators_are_the_three_closed_kinds() {
    // One file where a line that left also came back elsewhere in the same patch.
    let restored = concat!(
        "diff --git a/src/a.rs b/src/a.rs\n",
        "index 0a1b2c3..4d5e6f7 100644\n",
        "--- a/src/a.rs\n",
        "+++ b/src/a.rs\n",
        "@@ -1,5 +1,5 @@\n",
        " fn a() {}\n",
        "-let value = 1;\n",
        "+let value = 2;\n",
        "+let value = 1;\n",
        " fn b() {}\n",
    );
    assert_eq!(
        extract_diff_features(restored, &diff_ctx(180))
            .features
            .revert,
        Some(RevertIndicator::ContentRestored),
        "a returned line beats the weaker net-zero reading"
    );

    // Equal additions and removals, with nothing shared between them.
    let net_zero = format!(
        "{}{}",
        touched("src/b.rs", &["alpha"], &["beta"]),
        touched("src/c.rs", &["beta"], &["alpha"]),
    );
    assert_eq!(
        extract_diff_features(&net_zero, &diff_ctx(181))
            .features
            .revert,
        Some(RevertIndicator::NetZeroChange)
    );

    // A dropped file is the strongest sign of a rollback, and it beats a restored line.
    let removed = format!("{}{}", deleted_file("src/d.rs", &["one", "two"]), restored);
    let record = extract_diff_features(&removed, &diff_ctx(182));
    assert_eq!(record.features.revert, Some(RevertIndicator::FileRemoved));
    assert!(
        record
            .features
            .structural
            .contains(&StructuralChange::SourceRemoved)
    );
    assert!(
        record
            .features
            .investigation
            .contains(&InvestigationSignal::AlternativeChange)
    );

    // An ordinary one-way change claims no revert at all.
    assert_eq!(
        extract_diff_features(
            &touched("src/e.rs", &["x", "y", "z"], &["w"]),
            &diff_ctx(183)
        )
        .features
        .revert,
        None
    );
}

#[test]
fn a_diff_context_claims_only_attached_evidence() {
    let ctx = DiffContext {
        attached_to_run: true,
        artifact_recorded: true,
        observed_evaluation: vec![EvaluationKind::RanTest],
        shares_resource: true,
        has_objective_edge: true,
        is_revision_of: true,
        ..diff_ctx(200)
    };
    let record = extract_diff_features(&touched("src/a.rs", &["x"], &[]), &ctx);
    assert_eq!(
        record.features.execution_relevance,
        vec![
            RelevanceSignal::TaskLinkedEdit,
            RelevanceSignal::VerifiedArtifact
        ]
    );
    assert_eq!(record.features.continuity.len(), 3);
    assert!(!record.missing.contains(&MissingField::Continuity));

    let bare = extract_diff_features(&touched("src/a.rs", &["x"], &[]), &diff_ctx(200));
    assert!(bare.features.execution_relevance.is_empty());
    assert!(bare.features.continuity.is_empty());
    assert!(bare.missing.contains(&MissingField::Continuity));
    assert!(bare.missing.contains(&MissingField::Evaluation));
}

#[test]
fn the_two_families_do_not_claim_each_others_labels() {
    // A prompt says what was asked, never what changed. A diff says what changed, never what was
    // meant. A caller that keeps both stores two records whose gaps line up.
    let prompt = prompt_features("fix the failing test", &prompt_ctx(210));
    let diff = diff_features(&touched("src/a.rs", &["x"], &["y"]), &diff_ctx(210));
    assert!(prompt.features.structural.is_empty());
    assert!(prompt.missing.contains(&MissingField::StructuralChange));
    assert!(diff.features.intent.is_empty());
    assert!(diff.missing.contains(&MissingField::Intent));
    assert_eq!(prompt.ran, vec![DraftSource::PromptLexical]);
    assert_eq!(diff.ran, vec![DraftSource::DiffStructure]);
    assert_eq!(prompt.features.investigation, diff.features.investigation);

    // The drafts are ordinary values, so a caller may join them into one record. It has to drop the
    // gap flags the other side filled, and keep the union inside the schema's bound.
    let mut missing: BTreeSet<MissingField> = prompt.missing.iter().copied().collect();
    missing.extend(diff.missing.iter().copied());
    missing.remove(&MissingField::StructuralChange);
    missing.remove(&MissingField::Intent);
    assert!(
        missing.len() <= MAX_MISSING,
        "the gap union overflowed the bound"
    );
    let combined = FeatureDraft {
        features: Features {
            intent: prompt.features.intent.clone(),
            intent_confidence: prompt.features.intent_confidence,
            structural: diff.features.structural.clone(),
            structural_confidence: diff.features.structural_confidence,
            revert: diff.features.revert,
            added_bucket: diff.features.added_bucket,
            removed_bucket: diff.features.removed_bucket,
            dependency_changed: diff.features.dependency_changed,
            ..prompt.features.clone()
        },
        missing: missing.into_iter().collect(),
        ran: vec![DraftSource::PromptLexical, DraftSource::DiffStructure],
    };
    assert!(combined.features.intent.contains(&Intent::Debug));
    assert!(
        combined
            .features
            .structural
            .contains(&StructuralChange::SourceModified)
    );
    assert!(!combined.missing.contains(&MissingField::StructuralChange));
    assert!(!combined.missing.contains(&MissingField::Intent));
    // Each family carries its own confidence: a joined record has to keep both, or validate()
    // refuses a label whose confidence was dropped.
    assert_eq!(combined.features.structural_confidence, Confidence::FULL);
    let record = combined.into_record(&identity(210), prompt_extractor_id(), prompt_rules_digest());
    record.validate().expect("a joined record is valid");
    assert_eq!(record.features.intent_confidence, Confidence::FULL);
}

#[test]
fn a_record_travels_as_an_event_payload() {
    // The fixture derives event ids from its sequence number, so seq 1 is event 1001.
    let record = extract_prompt_features("fix the crash in the parser", &prompt_ctx(1_001));
    let mut envelope = common::Ev::new(1, record.observed_at_ms, "feature.record")
        .actor("human")
        .project(Some(record.project_id))
        .json();

    // The record is the payload body, so it cannot smuggle extra fields alongside itself.
    envelope["payload"] = serde_json::to_value(&record).unwrap();
    let checked = Event::parse(&envelope).expect("a record event is accepted");
    assert_eq!(checked.envelope.event_type, "feature.record");
    match &checked.payload {
        Payload::FeatureRecord(back) => assert_eq!(back, &record),
        other => panic!("expected a feature record, got {other:?}"),
    }

    let mut loose = envelope["payload"].clone();
    loose["sentiment"] = json!("negative");
    envelope["payload"] = loose;
    assert_eq!(Event::parse(&envelope), Err(Rejected::Payload));

    let mut borrowed = envelope.clone();
    borrowed["payload"] = serde_json::to_value(&record).unwrap();
    borrowed["payload"]["event_id"] = json!(Uuid::from_u128(999));
    assert_eq!(Event::parse(&borrowed), Err(Rejected::FeatureIdentity));

    // One record per event: a list is not a payload this schema knows.
    let mut plural = envelope.clone();
    plural["payload"] = json!([serde_json::to_value(&record).unwrap()]);
    assert!(Event::parse(&plural).is_err());
}

// ─────────────────── M28, M29: the text is transient ───────────────────

/// The record's own field names, listed here so a leak through a key is visible.
const FIELDS: &[&str] = &[
    "schema_version",
    "feature_schema_version",
    "extractor_id",
    "extractor_digest",
    "event_id",
    "project_id",
    "source_event_ids",
    "source_group",
    "task_link",
    "features",
    "missing",
    "observed_at_ms",
    "intent",
    "intent_confidence",
    "constraint_count",
    "constraint_bucket",
    "references_feedback",
    "has_hypothesis",
    "has_reasoning",
    "specificity",
    "similarity_bucket",
    "provenance",
    "evaluation",
    "evaluation_confidence",
    "structural",
    "structural_confidence",
    "dependency_changed",
    "added_bucket",
    "removed_bucket",
    "revert",
    "investigation",
    "execution_relevance",
    "continuity",
    "evidence",
    "origin",
    "mode",
    "clock",
    "capabilities",
    "id",
    "basis",
    "true",
    "false",
    "null",
];

/// Every string a record may hold that the caller did not supply: the two extractor ids and every
/// closed-vocabulary label, read back from the types so the list cannot drift.
fn schema_values() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    out.insert(PROMPT_EXTRACTOR_ID.to_owned());
    out.insert(DIFF_EXTRACTOR_ID.to_owned());
    fn push<T: serde::Serialize>(set: &mut BTreeSet<String>, values: &[T]) {
        for value in values {
            let text = serde_json::to_value(value).unwrap();
            set.insert(
                text.as_str()
                    .expect("labels serialize as strings")
                    .to_owned(),
            );
        }
    }
    push(
        &mut out,
        &[
            Intent::Plan,
            Intent::Implement,
            Intent::Debug,
            Intent::Explain,
            Intent::Compare,
            Intent::Test,
            Intent::Revise,
            Intent::Learn,
            Intent::Other,
        ],
    );
    push(
        &mut out,
        &[
            Specificity::Unknown,
            Specificity::Referenced,
            Specificity::Generic,
            Specificity::Repeated,
        ],
    );
    push(
        &mut out,
        &[
            SimilarityBucket::Unknown,
            SimilarityBucket::Distinct,
            SimilarityBucket::Similar,
            SimilarityBucket::Repeat,
        ],
    );
    push(
        &mut out,
        &[
            Provenance::MeasuredComposition,
            Provenance::SourceReportedGenerated,
            Provenance::LocalInputCorroboration,
            Provenance::PasteObserved,
            Provenance::RepetitionObserved,
            Provenance::Unknown,
        ],
    );
    push(
        &mut out,
        &[
            EvaluationKind::InspectedChange,
            EvaluationKind::ReferencedComponent,
            EvaluationKind::RanTest,
            EvaluationKind::UsedPreview,
            EvaluationKind::Accepted,
            EvaluationKind::Rejected,
            EvaluationKind::Revised,
        ],
    );
    push(
        &mut out,
        &[
            StructuralChange::SourceAdded,
            StructuralChange::SourceModified,
            StructuralChange::SourceRemoved,
            StructuralChange::TestChanged,
            StructuralChange::DocsChanged,
            StructuralChange::ConfigChanged,
            StructuralChange::DependencyChanged,
            StructuralChange::AssetChanged,
            StructuralChange::DesignChanged,
            StructuralChange::Other,
        ],
    );
    push(
        &mut out,
        &[
            RevertIndicator::NetZeroChange,
            RevertIndicator::ContentRestored,
            RevertIndicator::FileRemoved,
        ],
    );
    push(
        &mut out,
        &[
            InvestigationSignal::AlternativeChange,
            InvestigationSignal::ApproachChange,
            InvestigationSignal::CheckTransition,
            InvestigationSignal::ExperimentVariation,
        ],
    );
    push(
        &mut out,
        &[
            RelevanceSignal::TaskLinkedRead,
            RelevanceSignal::TaskLinkedEdit,
            RelevanceSignal::TaskLinkedOperation,
            RelevanceSignal::OperationProgress,
            RelevanceSignal::OperationWait,
            RelevanceSignal::VerifiedArtifact,
        ],
    );
    push(
        &mut out,
        &[
            ContinuitySignal::ResourceOverlap,
            ContinuitySignal::ObjectiveEdge,
            ContinuitySignal::RevisionRelation,
        ],
    );
    push(
        &mut out,
        &[
            SourceGroup::HarnessLocal,
            SourceGroup::EditorExtension,
            SourceGroup::LocalDaemon,
            SourceGroup::Hook,
            SourceGroup::ProviderShared,
            SourceGroup::OsSensor,
            SourceGroup::Other,
        ],
    );
    push(
        &mut out,
        &[
            TaskLinkBasis::Native,
            TaskLinkBasis::ExplicitMapping,
            TaskLinkBasis::Inferred,
            TaskLinkBasis::Witness,
            TaskLinkBasis::Unknown,
        ],
    );
    push(
        &mut out,
        &[
            EvidenceOrigin::Unknown,
            EvidenceOrigin::LocalAdapter,
            EvidenceOrigin::NativeHook,
            EvidenceOrigin::ProviderLog,
            EvidenceOrigin::DeviceObserver,
            EvidenceOrigin::UserReport,
        ],
    );
    push(
        &mut out,
        &[
            EvidenceMode::Unknown,
            tandem_features::EvidenceMode::Observed,
            tandem_features::EvidenceMode::Inferred,
        ],
    );
    push(
        &mut out,
        &[
            ClockQuality::Unknown,
            ClockQuality::Synchronized,
            ClockQuality::Local,
            ClockQuality::Monotonic,
        ],
    );
    push(
        &mut out,
        &[
            MissingField::CompositionMs,
            MissingField::Intent,
            MissingField::ConstraintCount,
            MissingField::Specificity,
            MissingField::Similarity,
            MissingField::Provenance,
            MissingField::Evaluation,
            MissingField::StructuralChange,
            MissingField::Investigation,
            MissingField::ExecutionRelevance,
            MissingField::Continuity,
            MissingField::ClockQuality,
        ],
    );
    push(
        &mut out,
        &[Bucket::Xs, Bucket::S, Bucket::M, Bucket::L, Bucket::Xl],
    );
    out.insert(String::new());
    out
}

fn is_uuid(text: &str) -> bool {
    Uuid::parse_str(text).is_ok()
}

fn is_digest(text: &str) -> bool {
    text.len() == 71
        && text.starts_with("sha256:")
        && text[7..]
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Check every key and string value against the schema, and return the record text with the
/// identifier fields blanked so a later substring scan cannot match against a hex digest.
fn inspect(
    value: &Value,
    path: &str,
    values: &BTreeSet<String>,
    caller: &BTreeSet<String>,
    problems: &mut Vec<String>,
) {
    match value {
        Value::Object(entries) => {
            for (key, child) in entries {
                if !FIELDS.contains(&key.as_str()) {
                    problems.push(format!("{path}: unknown field {key}"));
                }
                inspect(child, &format!("{path}.{key}"), values, caller, problems);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                inspect(child, &format!("{path}[{index}]"), values, caller, problems);
            }
        }
        Value::String(text) => {
            if is_uuid(text) || is_digest(text) || values.contains(text) || caller.contains(text) {
                return;
            }
            problems.push(format!("{path}: non-schema string {text:?}"));
        }
        _ => {}
    }
}

fn caller_ids(ctx: &RecordContext) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = ctx
        .source_event_ids
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    if let Some(link) = &ctx.task_link {
        out.insert(link.id.as_str().to_owned());
    }
    for capability in &ctx.capabilities {
        out.insert(capability.as_str().to_owned());
    }
    out
}

fn assert_closed(record: &FeatureRecord, ctx: &RecordContext, what: &str) {
    let value = serde_json::to_value(record).unwrap();
    let mut problems = Vec::new();
    inspect(
        &value,
        "",
        &schema_values(),
        &caller_ids(ctx),
        &mut problems,
    );
    assert!(problems.is_empty(), "{what} held: {problems:?}");
}

/// M29, stated directly: whatever the caller hands in, the only strings in the record are schema
/// vocabulary plus the ids and the digest the caller named.
#[test]
fn every_record_string_is_schema_vocabulary() {
    let ctx = PromptContext {
        identity: RecordContext {
            source_event_ids: vec![opaque("evt-1")],
            task_link: Some(TaskLink {
                id: opaque("task-1"),
                basis: TaskLinkBasis::Inferred,
            }),
            capabilities: vec![Slug::new("vscode").unwrap()],
            ..identity(300)
        },
        ..PromptContext::default()
    };
    let prompt = extract_prompt_features(
        "fix the crash in the parser: I think it is a race, do not touch the api, run the tests",
        &ctx,
    );
    assert_closed(&prompt, &ctx.identity, "prompt record");

    let diff_ctx = DiffContext {
        identity: RecordContext {
            source_event_ids: vec![opaque("evt-2")],
            ..identity(301)
        },
        ..diff_ctx(301)
    };
    let diff = extract_diff_features(
        &touched(
            "src/compute_tax_owed.rs",
            &["let secret = \"hunter2\";"],
            &["let x = 1;"],
        ),
        &diff_ctx,
    );
    assert_closed(&diff, &diff_ctx.identity, "diff record");
}

/// Text that is itself made of schema words must not pass through: the record may hold the label,
/// never the sentence it came from.
#[test]
fn vocabulary_shaped_input_stays_out_of_the_record() {
    let tricky = "debug test plan hook unknown native local observed other xs s m l xl \
                  test_changed sha256 local-intent-v1 my-long-tail-token";
    let ctx = prompt_ctx(310);
    let record = extract_prompt_features(tricky, &ctx);
    assert_closed(&record, &ctx.identity, "tricky prompt");
    let serialized = serde_json::to_string(&record).unwrap();
    assert!(!serialized.contains("tail"));
    assert!(!serialized.contains("token"));

    let diff_ctx = diff_ctx(311);
    let diff = extract_diff_features(
        &touched(
            "src/test_changed.rs",
            &[&format!("const KEY: &str = \"{}\";", "f".repeat(64))],
            &[],
        ),
        &diff_ctx,
    );
    assert_closed(&diff, &diff_ctx.identity, "tricky diff");
    assert!(!serde_json::to_string(&diff).unwrap().contains("KEY"));
}

/// M29 with the secrets a prompt and a diff really carry.
#[test]
fn secret_bearing_input_leaves_nothing_behind() {
    let text = concat!(
        "please fix AKIAIOSFODNN7EXAMPLE and sk-ant-EXAMPLEKEY1234567890abcdefghij, the ",
        "password=hunter2verysecret in /home/fazinahamed/Documents/Tangle/crates/server/src/handlers.rs ",
        "calls compute_tax_owed() with MySuperSecretStruct, the token ghp_0123456789abcdefghij is ",
        "wrong too, and so is fazinahamed at example dot com",
    );
    let ctx = prompt_ctx(320);
    let record = extract_prompt_features(text, &ctx);
    let serialized = serde_json::to_string(&record).unwrap().to_lowercase();
    for secret in [
        "akiaiosfodnn",
        "sk-ant-examplekey",
        "hunter2verysecret",
        "fazinahamed",
        "documents/tangle",
        "handlers",
        "compute_tax_owed",
        "mysupersecretstruct",
        "ghp_0123456789",
        "example",
    ] {
        assert!(!serialized.contains(secret), "the record kept {secret:?}");
    }
    assert_closed(&record, &ctx.identity, "secret prompt");
    record.validate().expect("valid");

    let diff_ctx = diff_ctx(321);
    let diff = extract_diff_features(
        &format!(
            "{}{}",
            touched(
                "/home/fazinahamed/Documents/Tangle/secret_password_file.rs",
                &[
                    "const API_TOKEN: &str = \"sk-live-ABCDEFGHIJKLMNOPQRST\";",
                    "fn compute_tax_owed() {}"
                ],
                &["fn old_compute() {}"],
            ),
            touched("assets/hunter2logo.png", &[], &["binary"]),
        ),
        &diff_ctx,
    );
    let serialized = serde_json::to_string(&diff).unwrap().to_lowercase();
    for secret in [
        "api_token",
        "sk-live",
        "abcdefghijklmnopqrst",
        "hunter2logo",
        "fazinahamed",
        "compute_tax",
        "password",
    ] {
        assert!(
            !serialized.contains(secret),
            "the record kept {secret:?} from the diff"
        );
    }
    assert_closed(&diff, &diff_ctx.identity, "secret diff");
    assert!(
        diff.features
            .structural
            .contains(&StructuralChange::SourceModified)
    );
    assert!(
        diff.features
            .structural
            .contains(&StructuralChange::AssetChanged)
    );
}

// M28 as a property: for random input, no fragment of four or more letters may reach the record,
// unless that fragment is itself part of the schema it is allowed to hold.
proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn no_input_fragment_survives_extraction(letters in "[a-z]{5,14}") {
        let text = format!(
            "{letters} password {letters} in src/{letters}_mod.rs fn {letters}_owed() {{ \
             let {letters} = compute_{letters}(); }}",
        );
        let ctx = prompt_ctx(400);
        let prompt = extract_prompt_features(&text, &ctx);
        check_absent(&prompt, &ctx.identity, &text, "prompt")?;

        let diff_ctx = diff_ctx(401);
        let diff = extract_diff_features(
            &touched(
                &format!("src/{letters}.rs"),
                &[&format!("fn {letters}_owed() {{ return {letters}; }}")],
                &[&format!("fn old_{letters}() {{}}")],
            ),
            &diff_ctx,
        );
        check_absent(&diff, &diff_ctx.identity, &format!("src/{letters}.rs {letters}_owed old_{letters}"), "diff")?;

        // Whatever arrived, the record stays inside its schema.
        prop_assert!(prompt.validate().is_ok());
        prop_assert!(diff.validate().is_ok());
        prop_assert!(prompt.features.intent.len() <= 4);
        prop_assert!(diff.features.structural.len() <= 10);
    }
}

/// Mask the identifier fields, then demand that no long-enough letter run from the input is left.
fn check_absent(
    record: &FeatureRecord,
    ctx: &RecordContext,
    input: &str,
    what: &str,
) -> Result<(), TestCaseError> {
    let value = serde_json::to_value(record).unwrap();
    let mut problems = Vec::new();
    inspect(
        &value,
        "",
        &schema_values(),
        &caller_ids(ctx),
        &mut problems,
    );
    prop_assert!(
        problems.is_empty(),
        "{what}: non-schema strings {problems:?}"
    );

    let mut masked = value;
    blank_identifiers(&mut masked);
    let haystack = masked.to_string().to_lowercase();
    let vocabulary = schema_values();
    for run in alphabetic_runs(input) {
        for length in 4..=run.len() {
            for start in 0..=(run.len() - length) {
                let fragment = &run[start..start + length];
                // A fragment the schema itself spells is allowed in the record regardless of input.
                if vocabulary.iter().any(|known| known.contains(fragment))
                    || FIELDS.iter().any(|field| field.contains(fragment))
                {
                    continue;
                }
                prop_assert!(
                    !haystack.contains(fragment),
                    "{what}: the record kept {length}-letter input fragment {fragment:?} in {haystack}"
                );
            }
        }
    }
    Ok(())
}

fn alphabetic_runs(text: &str) -> Vec<String> {
    let mut runs = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs
}

fn blank_identifiers(value: &mut Value) {
    match value {
        Value::Object(entries) => {
            for (key, child) in entries.iter_mut() {
                if key == "event_id" || key == "project_id" || key == "extractor_digest" {
                    *child = Value::String(String::new());
                } else {
                    blank_identifiers(child);
                }
            }
        }
        Value::Array(items) => {
            for child in items.iter_mut() {
                blank_identifiers(child);
            }
        }
        Value::String(text) if is_uuid(text) || is_digest(text) => text.clear(),
        _ => {}
    }
}

#[test]
fn dump_actual() {
    for text in [
        "fix the crash, add a regression test",
        "explain what does the retry do, and why",
        "compare the two options: which is better",
        "test",
        "learn how do i read the documentation",
        "undo the change and adjust the wording",
        "break it down into steps and plan the architecture",
        "refactor this handler to use the new client",
        "hello there",
        "why?",
        "as discussed in the review, the output is wrong",
        "do not touch the public api, keep it under 200ms, without adding a dependency, while the database stays offline",
    ] {
        let r = extract_prompt_features(text, &prompt_ctx(900));
        println!(
            "{text:?} -> {:?} {:?} n={} spec={:?} prov={:?} missing={:?}",
            r.features.intent,
            r.features.intent_confidence,
            r.features.constraint_count,
            r.features.specificity,
            r.features.provenance,
            r.missing
        );
    }
    let d = extract_diff_features(
        &touched(
            "src/main.rs",
            &["let x = compute_tax_owed(1);"],
            &["let y = 1;"],
        ),
        &diff_ctx(901),
    );
    println!(
        "single touched -> {:?} +{:?} -{:?} revert={:?} conf={:?} inv={:?}",
        d.features.structural,
        d.features.added_bucket,
        d.features.removed_bucket,
        d.features.revert,
        d.features.structural_confidence,
        d.features.investigation
    );
    let d2 = extract_diff_features(
        &("nonsense line\n".to_owned() + &touched("src/app.rs", &["fn a() {}"], &[])),
        &diff_ctx(902),
    );
    println!(
        "partly readable -> {:?} +{:?} -{:?} conf={:?}",
        d2.features.structural,
        d2.features.added_bucket,
        d2.features.removed_bucket,
        d2.features.structural_confidence
    );
    let d3 = extract_diff_features(
        &touched("assets/logo.png", &[], &["binary bytes"]),
        &diff_ctx(903),
    );
    println!(
        "png removed -> {:?} revert={:?}",
        d3.features.structural, d3.features.revert
    );
}

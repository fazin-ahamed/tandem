// SPDX-License-Identifier: AGPL-3.0-only
//! The local extractor (PRD §5.2). Text enters these functions and leaves as a record; nothing in
//! between is stored, returned or logged. There is no model runtime: tokenization plus fixed
//! lexical and structural predicates, so the whole thing is auditable by reading the tables here.
//!
//! Three rules hold everywhere in this module:
//! - Length never enters a score. Two words and the same two words inside a paragraph give the same
//!   labels and the same confidence (M12).
//! - Repetition, paste and a harness-generated flag are provenance observations. No field in the
//!   schema can hold a dishonesty verdict, so none can be produced (M13, M14).
//! - A family the extractor cannot reach is listed in `missing`. An empty list never reads as "this
//!   work was worthless" (M27).

use crate::record::{FeatureRecord, RecordContext};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use tandem_events::Opaque;
use tandem_events::feature::{
    ClockQuality, Confidence, ContinuitySignal, EvaluationKind, Evidence, EvidenceMode,
    ExtractorDigest, ExtractorId, Features, Intent, InvestigationSignal, MAX_CONSTRAINTS,
    MissingField, Provenance, RelevanceSignal, RevertIndicator, SimilarityBucket, Specificity,
    StructuralChange, bucket_of_count,
};

/// Longest word kept for matching. Longer runs are cut, so a wall of text costs no more work.
const MAX_TOKEN_LEN: usize = 64;
/// Words examined per input. A ceiling on cost, not a judgement about the person.
const MAX_TOKENS: usize = 4096;
/// Lines parsed per diff. Past this the parser stops and reports what it saw.
const MAX_DIFF_LINES: usize = 200_000;
/// Intents a record may carry, matching the schema's own cap.
const MAX_INTENT_LABELS: usize = 4;

/// Tokenized input. Dropped as soon as the record is built.
#[derive(Clone, Debug, Default)]
struct Tokens {
    words: Vec<String>,
    /// The same words wrapped in single spaces, so a predicate can match on word edges only.
    spaced: String,
    /// Lines that began a bullet or a numbered step.
    list_items: u8,
    /// The input held no ASCII word, so no lexical rule could run on it.
    unreadable: bool,
}

/// Split on anything that is not an ASCII letter, a digit or an underscore. Only ASCII words are
/// matched, so an unsupported script yields a gap rather than a wrong label.
fn tokenize(text: &str) -> Tokens {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut list_items = 0u8;
    let mut at_line_start = true;
    for ch in text.chars() {
        if ch == '\n' {
            flush(&mut current, &mut words);
            at_line_start = true;
            continue;
        }
        if at_line_start {
            at_line_start = false;
            if matches!(ch, '-' | '*' | '+' | '#' | '>' | '0'..='9') {
                list_items = list_items.saturating_add(1);
            }
        }
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if current.len() < MAX_TOKEN_LEN {
                current.push(ch.to_ascii_lowercase());
            }
        } else {
            flush(&mut current, &mut words);
        }
    }
    flush(&mut current, &mut words);
    Tokens {
        spaced: spacing(&words),
        unreadable: words.is_empty() && text.chars().any(char::is_alphabetic),
        list_items,
        words,
    }
}

fn flush(current: &mut String, words: &mut Vec<String>) {
    if !current.is_empty() && words.len() < MAX_TOKENS {
        words.push(std::mem::take(current));
    }
    current.clear();
}

fn spacing(words: &[String]) -> String {
    let mut spaced = String::with_capacity(words.iter().map(|w| w.len() + 1).sum());
    spaced.push(' ');
    for word in words {
        spaced.push_str(word);
        spaced.push(' ');
    }
    spaced
}

/// A lexical predicate: a fixed phrase, the intent it supports, and how strongly it points there.
type Rule = (&'static str, Intent, u8);

/// Intent phrases. `2` nearly always means the label, `1` is a hint.
const INTENT_RULES: &[Rule] = &[
    ("plan", Intent::Plan, 2),
    ("roadmap", Intent::Plan, 2),
    ("outline", Intent::Plan, 1),
    ("milestone", Intent::Plan, 1),
    ("break it down", Intent::Plan, 2),
    ("steps", Intent::Plan, 1),
    ("approach", Intent::Plan, 1),
    ("architecture", Intent::Plan, 1),
    ("before you write", Intent::Plan, 2),
    ("implement", Intent::Implement, 2),
    ("create", Intent::Implement, 1),
    ("build", Intent::Implement, 1),
    ("introduce", Intent::Implement, 1),
    ("scaffold", Intent::Implement, 2),
    ("wire up", Intent::Implement, 2),
    ("hook up", Intent::Implement, 2),
    ("migrate", Intent::Implement, 2),
    ("add", Intent::Implement, 1),
    ("write", Intent::Implement, 1),
    ("function", Intent::Implement, 1),
    ("endpoint", Intent::Implement, 1),
    ("refactor", Intent::Implement, 1),
    ("fix", Intent::Debug, 2),
    ("debug", Intent::Debug, 2),
    ("bug", Intent::Debug, 2),
    ("crash", Intent::Debug, 2),
    ("exception", Intent::Debug, 2),
    ("traceback", Intent::Debug, 2),
    ("stack trace", Intent::Debug, 2),
    ("root cause", Intent::Debug, 2),
    ("failing", Intent::Debug, 2),
    ("broken", Intent::Debug, 2),
    ("regression", Intent::Debug, 2),
    ("reproduce", Intent::Debug, 2),
    ("does not work", Intent::Debug, 2),
    ("not working", Intent::Debug, 2),
    ("error", Intent::Debug, 1),
    ("fails", Intent::Debug, 1),
    ("wrong", Intent::Debug, 1),
    ("explain", Intent::Explain, 2),
    ("what does", Intent::Explain, 2),
    ("what is", Intent::Explain, 2),
    ("how does", Intent::Explain, 2),
    ("describe", Intent::Explain, 2),
    ("walk me through", Intent::Explain, 2),
    ("clarify", Intent::Explain, 2),
    ("why", Intent::Explain, 1),
    ("document", Intent::Explain, 1),
    ("compare", Intent::Compare, 2),
    ("versus", Intent::Compare, 2),
    ("difference between", Intent::Compare, 2),
    ("trade off", Intent::Compare, 2),
    ("tradeoff", Intent::Compare, 2),
    ("pros", Intent::Compare, 2),
    ("which is better", Intent::Compare, 2),
    ("options", Intent::Compare, 1),
    ("alternative", Intent::Compare, 1),
    ("choose", Intent::Compare, 1),
    ("test", Intent::Test, 2),
    ("tests", Intent::Test, 2),
    ("unit test", Intent::Test, 2),
    ("integration test", Intent::Test, 2),
    ("coverage", Intent::Test, 2),
    ("suite", Intent::Test, 1),
    ("assert", Intent::Test, 1),
    ("verify", Intent::Test, 1),
    ("revise", Intent::Revise, 2),
    ("adjust", Intent::Revise, 2),
    ("tweak", Intent::Revise, 2),
    ("polish", Intent::Revise, 1),
    ("improve", Intent::Revise, 1),
    ("revert", Intent::Revise, 2),
    ("undo", Intent::Revise, 2),
    ("update", Intent::Revise, 1),
    ("change", Intent::Revise, 1),
    ("remove", Intent::Revise, 1),
    ("learn", Intent::Learn, 2),
    ("teach", Intent::Learn, 2),
    ("tutorial", Intent::Learn, 2),
    ("how do i", Intent::Learn, 2),
    ("read up", Intent::Learn, 2),
    ("documentation", Intent::Learn, 1),
    ("example", Intent::Learn, 1),
    ("explore", Intent::Learn, 1),
    ("research", Intent::Learn, 1),
];

/// Phrases that name a limit or a condition the person set.
const CONSTRAINT_RULES: &[&str] = &[
    "must",
    "must not",
    "should",
    "shall",
    "cannot",
    "requires",
    "required",
    "requirement",
    "constraint",
    "only",
    "never",
    "always",
    "ensure",
    "avoid",
    "exactly",
    "at least",
    "at most",
    "no more than",
    "as long as",
    "unless",
    "without",
    "keep",
    "stays",
    "budget",
    "latency",
    "throughput",
    "compatible",
    "backwards",
    "secure",
    "private",
    "offline",
    "restricted to",
    "given",
    "assume",
    "specified",
    "according to",
    "forbidden",
    "allowed",
    "prefer",
    "prioritize",
];

/// Phrases that point back at something already produced.
const FEEDBACK_RULES: &[&str] = &[
    "as discussed",
    "you said",
    "your review",
    "the review",
    "feedback",
    "comments",
    "earlier",
    "previous",
    "last time",
    "the output",
    "the log",
    "the logs",
    "traceback",
    "screenshot",
    "test output",
    "console",
    "the diff",
    "the patch",
    "issue",
];

/// Phrases that state a guess to be checked.
const HYPOTHESIS_RULES: &[&str] = &[
    "maybe",
    "perhaps",
    "i think",
    "i suspect",
    "guess",
    "hypothesis",
    "could be",
    "might be",
    "probably",
    "likely",
    "what if",
    "see whether",
    "experiment",
    "wondering",
    "seems",
    "appears",
];

/// Phrases that carry an explicit reason.
const REASONING_RULES: &[&str] = &[
    "because",
    "since",
    "therefore",
    "thus",
    "so that",
    "in order to",
    "the reason",
    "due to",
    "which means",
    "implies",
    "given that",
    "otherwise",
];

/// Which closed label an investigation phrase maps to.
const INVESTIGATION_RULES: &[(&str, InvestigationSignal)] = &[
    ("instead", InvestigationSignal::AlternativeChange),
    ("another way", InvestigationSignal::AlternativeChange),
    ("different approach", InvestigationSignal::ApproachChange),
    ("other approach", InvestigationSignal::ApproachChange),
    ("revert", InvestigationSignal::ApproachChange),
    ("still failing", InvestigationSignal::CheckTransition),
    ("now it fails", InvestigationSignal::CheckTransition),
    ("it passes now", InvestigationSignal::CheckTransition),
    ("one variable", InvestigationSignal::ExperimentVariation),
    ("only change", InvestigationSignal::ExperimentVariation),
    ("compare runs", InvestigationSignal::ExperimentVariation),
];

/// A word-boundary test against the spaced token run.
fn holds(spaced: &str, phrase: &str) -> bool {
    spaced.contains(&format!(" {phrase} "))
}

fn count_matches(spaced: &str, rules: &[&str]) -> u32 {
    rules.iter().filter(|phrase| holds(spaced, phrase)).count() as u32
}

/// How many times a phrase appears, capped so one pasted wall cannot inflate a count.
fn occurrences(spaced: &str, phrase: &str) -> u32 {
    spaced.match_indices(&format!(" {phrase} ")).count().min(8) as u32
}

/// The intent levels a rule tally can land on, weakest first. All are quantized.
const STEPS: [Confidence; 5] = [
    Confidence::NONE,
    Confidence::LOW,
    Confidence::MEDIUM,
    Confidence::HIGH,
    Confidence::FULL,
];

/// One step down per rival intent of equal strength: an unbroken match is worth more than one of
/// four tied matches.
fn step_down(level: Confidence, rivals: usize) -> Confidence {
    let index = STEPS.iter().position(|step| *step == level).unwrap_or(0);
    STEPS[index.saturating_sub(rivals.min(index))]
}

/// Every intent the text supports, strongest first, cut to the schema's cap, with the confidence
/// that support earns. Score is rule weight times phrase count, never text length.
fn intents(tokens: &Tokens) -> (Vec<Intent>, Confidence) {
    let mut score = [0u32; 9];
    for (phrase, intent, strength) in INTENT_RULES {
        let found = occurrences(&tokens.spaced, phrase);
        if found > 0 {
            score[intent_index(*intent)] += found * u32::from(*strength);
        }
    }
    let best = score.iter().copied().max().unwrap_or(0);
    if best == 0 {
        return (Vec::new(), Confidence::NONE);
    }
    let mut ranked: Vec<Intent> = (0..9)
        .filter(|index| score[*index] > 0)
        .map(intent_at)
        .collect();
    ranked.sort_by(|a, b| {
        score[intent_index(*b)]
            .cmp(&score[intent_index(*a)])
            .then(a.cmp(b))
    });
    ranked.truncate(MAX_INTENT_LABELS);
    let rivals = score.iter().filter(|value| **value == best).count() - 1;
    let level = match best {
        1 => Confidence::MEDIUM,
        2..=3 => Confidence::HIGH,
        _ => Confidence::FULL,
    };
    (ranked, step_down(level, rivals))
}

fn intent_index(intent: Intent) -> usize {
    match intent {
        Intent::Plan => 0,
        Intent::Implement => 1,
        Intent::Debug => 2,
        Intent::Explain => 3,
        Intent::Compare => 4,
        Intent::Test => 5,
        Intent::Revise => 6,
        Intent::Learn => 7,
        Intent::Other => 8,
    }
}

fn intent_at(index: usize) -> Intent {
    [
        Intent::Plan,
        Intent::Implement,
        Intent::Debug,
        Intent::Explain,
        Intent::Compare,
        Intent::Test,
        Intent::Revise,
        Intent::Learn,
        Intent::Other,
    ][index]
}

/// A component the project already has an opaque id for, handed to the extractor by the caller.
/// Matching an alias is transient: only the closed `Referenced` label survives into the record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentRef {
    pub alias: String,
    pub id: Opaque,
}

/// What the prompt extractor may use besides the text. Everything here came from an event or a
/// harness report, so the extractor never has to guess it from words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptContext {
    pub identity: RecordContext,
    /// Composition time the device measured, if the integration measures it.
    pub composition_ms: Option<u32>,
    /// The harness said it wrote the text itself.
    pub source_reported_generated: Option<bool>,
    /// Keystroke or edit activity in the input box corroborated human composition.
    pub input_corroborated: Option<bool>,
    /// The text arrived in one step from outside the input box.
    pub paste_observed: Option<bool>,
    /// Result of comparing this text with earlier prompts on the device. `None` means not compared.
    pub similarity: Option<SimilarityBucket>,
    /// Aliases for components this project already tracks.
    pub components: Vec<ComponentRef>,
    /// Whether the component list was available at all. Without it, "generic" cannot be claimed.
    pub name_known_components: bool,
    /// The text names a check Tandem already recorded an id for.
    pub references_observed_check: bool,
    /// Evaluation evidence from events around this prompt, not from its wording.
    pub observed_evaluation: Vec<EvaluationKind>,
    pub reads_linked_resource: bool,
    pub edits_linked_resource: bool,
    pub runs_linked_operation: bool,
    pub operation_progress: bool,
    pub waited_ms: Option<u64>,
    pub verified_artifact: bool,
    pub shares_resource: bool,
    pub has_objective_edge: bool,
    pub is_revision_of: bool,
}

/// What the diff extractor may use besides the diff body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffContext {
    pub identity: RecordContext,
    /// The change belongs to a run the harness reported.
    pub attached_to_run: bool,
    /// An artifact observation with a size bucket corroborates the diff.
    pub artifact_recorded: bool,
    pub observed_evaluation: Vec<EvaluationKind>,
    pub shares_resource: bool,
    pub has_objective_edge: bool,
    pub is_revision_of: bool,
}

/// What the extractor reached, so a caller can tell "ran and found nothing" from "could not run".
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DraftSource {
    PromptLexical,
    DiffStructure,
}

/// Labels plus gaps, before identity is attached.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureDraft {
    pub features: Features,
    pub missing: Vec<MissingField>,
    pub ran: Vec<DraftSource>,
}

impl FeatureDraft {
    /// Attach the caller's identity. This is the only place a record learns which event it is about.
    pub fn into_record(
        mut self,
        identity: &RecordContext,
        extractor_id: ExtractorId,
        digest: ExtractorDigest,
    ) -> FeatureRecord {
        self.features.evidence = Evidence {
            origin: identity.origin,
            mode: self.features.evidence.mode,
            clock: identity.clock,
            capabilities: identity.capabilities.clone(),
        };
        if self.features.evidence.clock == ClockQuality::Unknown
            && !self.missing.contains(&MissingField::ClockQuality)
        {
            self.missing.push(MissingField::ClockQuality);
            self.missing.sort();
        }
        let mut record = FeatureRecord {
            schema_version: crate::record::RECORD_SCHEMA_VERSION,
            feature_schema_version: crate::record::FEATURE_SCHEMA_VERSION,
            extractor_id,
            extractor_digest: digest,
            event_id: identity.event_id,
            project_id: identity.project_id,
            source_event_ids: identity.source_event_ids.clone(),
            source_group: identity.source_group,
            task_link: identity.task_link.clone(),
            features: self.features,
            missing: self.missing,
            observed_at_ms: identity.observed_at_ms,
        };
        record.normalize();
        record
    }
}

/// Digest over the prompt rule tables. Change one phrase and every record this build writes carries
/// a different digest, which is what a frozen release needs.
pub fn prompt_rules_digest() -> ExtractorDigest {
    let mut hasher = Sha256::new();
    hasher.update(b"tandem-features/prompt-rules/");
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    for (phrase, intent, strength) in INTENT_RULES {
        hasher.update(phrase.as_bytes());
        hasher.update([
            b':',
            b'0' + intent_index(*intent) as u8,
            b'=',
            b'0' + *strength,
            b',',
        ]);
    }
    for table in [
        CONSTRAINT_RULES,
        FEEDBACK_RULES,
        HYPOTHESIS_RULES,
        REASONING_RULES,
    ] {
        hasher.update([b'|']);
        for phrase in table {
            hasher.update(phrase.as_bytes());
            hasher.update([b',']);
        }
    }
    hasher.update([b'#']);
    for (phrase, label) in INVESTIGATION_RULES {
        hasher.update(phrase.as_bytes());
        hasher.update([b':', investigation_tag(*label), b',']);
    }
    ExtractorDigest::of(&hasher.finalize())
}

/// Digest over the diff rule tables.
pub fn diff_rules_digest() -> ExtractorDigest {
    let mut hasher = Sha256::new();
    hasher.update(b"tandem-features/diff-rules/");
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    for (extension, label) in EXTENSION_RULES {
        hasher.update(extension.as_bytes());
        hasher.update([b':', structure_tag(*label), b',']);
    }
    hasher.update([b'|']);
    for name in DEPENDENCY_NAMES {
        hasher.update(name.as_bytes());
        hasher.update([b',']);
    }
    ExtractorDigest::of(&hasher.finalize())
}

fn investigation_tag(label: InvestigationSignal) -> u8 {
    match label {
        InvestigationSignal::AlternativeChange => 0,
        InvestigationSignal::ApproachChange => 1,
        InvestigationSignal::CheckTransition => 2,
        InvestigationSignal::ExperimentVariation => 3,
    }
}

fn structure_tag(label: StructuralChange) -> u8 {
    match label {
        StructuralChange::SourceAdded => 0,
        StructuralChange::SourceModified => 1,
        StructuralChange::SourceRemoved => 2,
        StructuralChange::TestChanged => 3,
        StructuralChange::DocsChanged => 4,
        StructuralChange::ConfigChanged => 5,
        StructuralChange::DependencyChanged => 6,
        StructuralChange::AssetChanged => 7,
        StructuralChange::DesignChanged => 8,
        StructuralChange::Other => 9,
    }
}

/// Build a prompt record. `text` is read here and nowhere else.
pub fn extract_prompt_features(text: &str, ctx: &PromptContext) -> FeatureRecord {
    prompt_features(text, ctx).into_record(&ctx.identity, prompt_id(), prompt_rules_digest())
}

/// The same reading without identity attached, for a caller that wants the labels first.
pub fn prompt_features(text: &str, ctx: &PromptContext) -> FeatureDraft {
    let tokens = tokenize(text);
    let spaced = tokens.spaced.as_str();
    let mut features = Features::default();
    let mut missing: Vec<MissingField> = Vec::new();

    if tokens.words.is_empty() || tokens.unreadable {
        // Nothing the lexical rules can read. That is a gap, not a negative label (M27).
        missing.extend([
            MissingField::Intent,
            MissingField::ConstraintCount,
            MissingField::Specificity,
            MissingField::Investigation,
        ]);
    } else {
        let (labels, confidence) = intents(&tokens);
        if labels.is_empty() {
            // Readable text that matches no rule is `other`, at the weakest level. It is not a
            // comment on the work, and it never blocks a claim made from other evidence.
            features.intent = vec![Intent::Other];
            features.intent_confidence = Confidence::LOW;
        } else {
            features.intent = labels;
            features.intent_confidence = confidence;
        }
        let named_constraints = count_matches(spaced, CONSTRAINT_RULES);
        features.constraint_count = named_constraints
            .saturating_add(u32::from(tokens.list_items))
            .min(u32::from(MAX_CONSTRAINTS)) as u8;
        features.constraint_bucket = bucket_of_count(u32::from(features.constraint_count));
        if named_constraints == 0 && tokens.list_items == 0 {
            missing.push(MissingField::ConstraintCount);
        }
        features.references_feedback = count_matches(spaced, FEEDBACK_RULES) > 0;
        features.has_hypothesis = count_matches(spaced, HYPOTHESIS_RULES) > 0;
        features.has_reasoning = count_matches(spaced, REASONING_RULES) > 0;
        match specificity(spaced, ctx) {
            Some(bucket) => features.specificity = bucket,
            None => missing.push(MissingField::Specificity),
        }
        features.investigation = INVESTIGATION_RULES
            .iter()
            .filter(|(phrase, _)| holds(spaced, phrase))
            .map(|(_, label)| *label)
            .collect();
        features.investigation.sort_unstable();
        features.investigation.dedup();
        if features.investigation.is_empty() {
            missing.push(MissingField::Investigation);
        }
    }

    // Everything below comes from the harness or the local sensors, never from the wording.
    features.provenance = provenance(ctx, &mut missing);
    features.similarity_bucket = match ctx.similarity {
        Some(bucket) => bucket,
        None => {
            missing.push(MissingField::Similarity);
            SimilarityBucket::Unknown
        }
    };
    features.evaluation = sorted(ctx.observed_evaluation.clone());
    features.evaluation_confidence = if features.evaluation.is_empty() {
        missing.push(MissingField::Evaluation);
        Confidence::NONE
    } else {
        Confidence::HIGH
    };
    // A prompt says nothing about the shape of a change.
    missing.push(MissingField::StructuralChange);
    features.execution_relevance = sorted(ctx.relevance());
    if features.execution_relevance.is_empty() {
        missing.push(MissingField::ExecutionRelevance);
    }
    features.continuity = sorted(ctx.continuity());
    if features.continuity.is_empty() {
        missing.push(MissingField::Continuity);
    }
    features.evidence.mode = EvidenceMode::Inferred;
    FeatureDraft {
        features,
        missing: sorted(missing),
        ran: vec![DraftSource::PromptLexical],
    }
}

fn sorted<T: Ord>(mut values: Vec<T>) -> Vec<T> {
    values.sort_unstable();
    values.dedup();
    values
}

fn specificity(spaced: &str, ctx: &PromptContext) -> Option<Specificity> {
    if ctx.similarity == Some(SimilarityBucket::Repeat) {
        return Some(Specificity::Repeated);
    }
    let named = ctx.components.iter().any(|component| {
        !component.alias.is_empty() && holds(spaced, &component.alias.to_ascii_lowercase())
    });
    if named || ctx.references_observed_check {
        Some(Specificity::Referenced)
    } else if ctx.name_known_components {
        // The component list was available and none of it was named.
        Some(Specificity::Generic)
    } else {
        // Nothing to check the text against, so the question stays open.
        None
    }
}

fn provenance(ctx: &PromptContext, missing: &mut Vec<MissingField>) -> Vec<Provenance> {
    let mut labels = Vec::new();
    match ctx.composition_ms {
        Some(_) => labels.push(Provenance::MeasuredComposition),
        None => missing.push(MissingField::CompositionMs),
    }
    if ctx.source_reported_generated == Some(true) {
        labels.push(Provenance::SourceReportedGenerated);
    }
    if ctx.input_corroborated == Some(true) {
        labels.push(Provenance::LocalInputCorroboration);
    }
    if ctx.paste_observed == Some(true) {
        labels.push(Provenance::PasteObserved);
    }
    if ctx.similarity == Some(SimilarityBucket::Repeat) {
        // Repetition is recorded and nothing more. No field can carry a verdict about it.
        labels.push(Provenance::RepetitionObserved);
    }
    if labels.is_empty() {
        missing.push(MissingField::Provenance);
    }
    sorted(labels)
}

impl PromptContext {
    fn relevance(&self) -> Vec<RelevanceSignal> {
        let mut signals = Vec::new();
        if self.reads_linked_resource {
            signals.push(RelevanceSignal::TaskLinkedRead);
        }
        if self.edits_linked_resource {
            signals.push(RelevanceSignal::TaskLinkedEdit);
        }
        if self.runs_linked_operation {
            signals.push(RelevanceSignal::TaskLinkedOperation);
        }
        if self.operation_progress {
            signals.push(RelevanceSignal::OperationProgress);
        }
        if self.waited_ms.is_some() {
            signals.push(RelevanceSignal::OperationWait);
        }
        if self.verified_artifact {
            signals.push(RelevanceSignal::VerifiedArtifact);
        }
        signals
    }

    fn continuity(&self) -> Vec<ContinuitySignal> {
        let mut signals = Vec::new();
        if self.shares_resource {
            signals.push(ContinuitySignal::ResourceOverlap);
        }
        if self.has_objective_edge {
            signals.push(ContinuitySignal::ObjectiveEdge);
        }
        if self.is_revision_of {
            signals.push(ContinuitySignal::RevisionRelation);
        }
        signals
    }
}

/// Build a diff record. Paths and line bodies are read to pick a category and are then dropped.
pub fn extract_diff_features(diff: &str, ctx: &DiffContext) -> FeatureRecord {
    diff_features(diff, ctx).into_record(&ctx.identity, diff_id(), diff_rules_digest())
}

/// The structural reading on its own.
pub fn diff_features(diff: &str, ctx: &DiffContext) -> FeatureDraft {
    let mut features = Features::default();
    let mut missing: Vec<MissingField> = Vec::new();
    let mut report = DiffReport::default();
    report.parse(diff);

    if report.nothing_read() {
        // An empty or unsupported diff is a gap. It is never read as "no work happened" (M27).
        missing.push(MissingField::StructuralChange);
    } else {
        features.structural = sorted(std::mem::take(&mut report.labels));
        features.dependency_changed = report.dependency_changed;
        features.added_bucket = Some(bucket_of_count(report.added));
        features.removed_bucket = Some(bucket_of_count(report.removed));
        features.structural_confidence = if report.unparsed_lines == 0 {
            Confidence::FULL
        } else {
            Confidence::HIGH
        };
        features.revert = report.revert();
        features.investigation = sorted(report.investigation());
        if features.investigation.is_empty() {
            missing.push(MissingField::Investigation);
        }
    }
    // A diff cannot say what was meant, so these families stay gaps (M27).
    missing.extend([
        MissingField::Intent,
        MissingField::ConstraintCount,
        MissingField::Specificity,
        MissingField::Similarity,
        MissingField::Provenance,
    ]);
    features.evaluation = sorted(ctx.observed_evaluation.clone());
    features.evaluation_confidence = if features.evaluation.is_empty() {
        missing.push(MissingField::Evaluation);
        Confidence::NONE
    } else {
        Confidence::HIGH
    };
    features.continuity = sorted(ctx.continuity());
    if features.continuity.is_empty() {
        missing.push(MissingField::Continuity);
    }
    features.execution_relevance = sorted(ctx.relevance());
    if features.execution_relevance.is_empty() {
        missing.push(MissingField::ExecutionRelevance);
    }
    features.evidence.mode = EvidenceMode::Observed;
    FeatureDraft {
        features,
        missing: sorted(missing),
        ran: vec![DraftSource::DiffStructure],
    }
}

/// How a path changed, as a category only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum FileChange {
    Created,
    Modified,
    Removed,
}

/// What one file in a diff contributes. The path lives only as long as this accumulator.
#[derive(Default)]
struct FileEntry {
    old: Option<String>,
    new: Option<String>,
    change: Option<FileChange>,
    added: u32,
    removed: u32,
    added_sigs: BTreeSet<u64>,
    removed_sigs: BTreeSet<u64>,
}

/// The running total of one parse. Nothing in it holds file text.
#[derive(Default)]
struct DiffReport {
    labels: Vec<StructuralChange>,
    dependency_changed: bool,
    added: u32,
    removed: u32,
    unparsed_lines: usize,
    deleted_files: usize,
    restored_files: usize,
    source_files: usize,
    churned_source_files: usize,
    file_names_changed: bool,
}

/// The diff line markers that describe structure rather than content.
const HEADER_LINES: &[&str] = &[
    "diff --git ",
    "index ",
    "old mode ",
    "new mode ",
    "deleted file mode ",
    "new file mode ",
    "rename from ",
    "rename to ",
    "copy from ",
    "copy to ",
    "similarity index ",
    "dissimilarity index ",
    "Binary files ",
];

impl DiffReport {
    fn parse(&mut self, diff: &str) {
        let mut current: Option<FileEntry> = None;
        for line in diff.lines().take(MAX_DIFF_LINES) {
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("--- ").filter(|t| header_target(t)) {
                self.finish(current.take());
                current = Some(FileEntry {
                    old: (rest != "/dev/null").then(|| rest.to_owned()),
                    ..Default::default()
                });
                continue;
            }
            if let Some(rest) = line.strip_prefix("+++ ").filter(|t| header_target(t)) {
                let entry = current.get_or_insert_with(FileEntry::default);
                entry.new = (rest != "/dev/null").then(|| rest.to_owned());
                entry.change = Some(match (&entry.old, &entry.new) {
                    (None, Some(_)) => FileChange::Created,
                    (Some(_), None) => FileChange::Removed,
                    _ => FileChange::Modified,
                });
                continue;
            }
            match line.as_bytes()[0] {
                b'+' => {
                    let entry = current.get_or_insert_with(FileEntry::default);
                    entry.added = entry.added.saturating_add(1);
                    entry.added_sigs.insert(signature(&line[1..]));
                    self.added = self.added.saturating_add(1);
                    continue;
                }
                b'-' => {
                    let entry = current.get_or_insert_with(FileEntry::default);
                    entry.removed = entry.removed.saturating_add(1);
                    entry.removed_sigs.insert(signature(&line[1..]));
                    self.removed = self.removed.saturating_add(1);
                    continue;
                }
                // A hunk header, a context line or the "no newline" marker: structure, not content.
                b' ' | b'@' | b'\\' => continue,
                _ => {}
            }
            if !HEADER_LINES.iter().any(|head| line.starts_with(head)) {
                self.unparsed_lines += 1;
                continue;
            }
            if line.starts_with("diff --git ") {
                self.finish(current.take());
            } else if line == "new file mode 100644" || line.starts_with("new file mode ") {
                current.get_or_insert_with(FileEntry::default).change = Some(FileChange::Created);
            } else if line.starts_with("deleted file mode ") {
                current.get_or_insert_with(FileEntry::default).change = Some(FileChange::Removed);
            } else if let Some(path) = prefixed(line, "rename from ") {
                self.file_names_changed = true;
                current.get_or_insert_with(FileEntry::default).old = Some(path.to_owned());
            } else if let Some(path) = prefixed(line, "rename to ") {
                let entry = current.get_or_insert_with(FileEntry::default);
                entry.new = Some(path.to_owned());
                if entry.change.is_none() {
                    entry.change = Some(FileChange::Modified);
                }
                self.file_names_changed = true;
            } else if let Some(path) = line.strip_prefix("Binary files ") {
                let path = path.rsplit(" b/").next().unwrap_or("");
                let entry = current.get_or_insert_with(FileEntry::default);
                entry.new = (!path.is_empty()).then(|| path.to_owned());
                entry.change = Some(FileChange::Modified);
            }
        }
        self.finish(current.take());
    }

    /// Reduce one completed file to categories, then forget its path.
    fn finish(&mut self, entry: Option<FileEntry>) {
        let Some(entry) = entry else { return };
        let path = entry.new.as_deref().or(entry.old.as_deref()).unwrap_or("");
        if path.is_empty() {
            return;
        }
        let change = entry.change.unwrap_or(FileChange::Modified);
        let (label, source, dependency) = classify(path);
        let label = match (label, change) {
            (StructuralChange::SourceModified, FileChange::Created) => {
                StructuralChange::SourceAdded
            }
            (StructuralChange::SourceModified, FileChange::Removed) => {
                StructuralChange::SourceRemoved
            }
            (other, _) => other,
        };
        self.labels.push(label);
        self.dependency_changed |= dependency;
        self.source_files += usize::from(source);
        self.deleted_files += usize::from(change == FileChange::Removed);
        self.churned_source_files += usize::from(source && entry.added > 0 && entry.removed > 0);
        self.restored_files +=
            usize::from(entry.added > 0 && !entry.added_sigs.is_disjoint(&entry.removed_sigs));
    }

    fn nothing_read(&self) -> bool {
        self.labels.is_empty() && self.added == 0 && self.removed == 0
    }

    /// The strongest rollback sign this diff shows. A file that came back counts more than a net
    /// zero total, because it is the narrower claim.
    fn revert(&self) -> Option<RevertIndicator> {
        if self.deleted_files > 0 {
            return Some(RevertIndicator::FileRemoved);
        }
        if self.restored_files > 0 {
            return Some(RevertIndicator::ContentRestored);
        }
        if self.added > 0 && self.added == self.removed {
            return Some(RevertIndicator::NetZeroChange);
        }
        None
    }

    fn investigation(&self) -> Vec<InvestigationSignal> {
        let mut signals = Vec::new();
        if self.file_names_changed || self.deleted_files > 0 {
            signals.push(InvestigationSignal::AlternativeChange);
        }
        if self.source_files >= 3 && self.churned_source_files >= 2 {
            signals.push(InvestigationSignal::ApproachChange);
        }
        signals
    }
}

/// Whether the text after `--- ` or `+++ ` is really a file header and not a removed line whose
/// content happened to start with dashes.
fn header_target(target: &str) -> bool {
    target == "/dev/null"
        || (matches!(
            target.as_bytes().first(),
            Some(b'a') | Some(b'b') | Some(b'c')
        ) && target.as_bytes().get(1) == Some(&b'/'))
}

fn prefixed<'a>(line: &'a str, head: &str) -> Option<&'a str> {
    line.strip_prefix(head).filter(|rest| !rest.is_empty())
}

/// A short, non-reversible marker so two lines can be compared without keeping either one.
fn signature(line: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in line.trim().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

impl DiffContext {
    fn relevance(&self) -> Vec<RelevanceSignal> {
        let mut signals = Vec::new();
        if self.attached_to_run {
            signals.push(RelevanceSignal::TaskLinkedEdit);
        }
        if self.artifact_recorded {
            signals.push(RelevanceSignal::VerifiedArtifact);
        }
        signals
    }

    fn continuity(&self) -> Vec<ContinuitySignal> {
        let mut signals = Vec::new();
        if self.shares_resource {
            signals.push(ContinuitySignal::ResourceOverlap);
        }
        if self.has_objective_edge {
            signals.push(ContinuitySignal::ObjectiveEdge);
        }
        if self.is_revision_of {
            signals.push(ContinuitySignal::RevisionRelation);
        }
        signals
    }
}

/// Extension and basename rules, applied in a fixed order so one path yields one category.
fn classify(path: &str) -> (StructuralChange, bool, bool) {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let extension = name.rsplit('.').next().unwrap_or("");
    if DEPENDENCY_NAMES.contains(&name) {
        return (StructuralChange::DependencyChanged, false, true);
    }
    if name.contains("test") || name.contains("spec.") || lower.contains("/tests/") {
        return (StructuralChange::TestChanged, true, false);
    }
    if matches!(extension, "md" | "rst" | "adoc") || lower.starts_with("docs/") {
        return (StructuralChange::DocsChanged, false, false);
    }
    if matches!(
        extension,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "woff" | "woff2" | "mp4" | "webm"
    ) {
        return (StructuralChange::AssetChanged, false, false);
    }
    if matches!(extension, "fig" | "sketch" | "xd" | "psd") {
        return (StructuralChange::DesignChanged, false, false);
    }
    if matches!(
        extension,
        "toml" | "yaml" | "yml" | "json" | "ini" | "cfg" | "properties"
    ) {
        return (StructuralChange::ConfigChanged, false, false);
    }
    if EXTENSION_RULES.iter().any(|(known, _)| *known == extension) {
        return (StructuralChange::SourceModified, true, false);
    }
    (StructuralChange::Other, false, false)
}

/// Basenames whose move means a dependency graph moved.
const DEPENDENCY_NAMES: &[&str] = &[
    "cargo.toml",
    "cargo.lock",
    "package.json",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lockb",
    "deno.json",
    "deno.lock",
    "go.mod",
    "go.sum",
    "requirements.txt",
    "pyproject.toml",
    "poetry.lock",
    "uv.lock",
    "gemfile",
    "gemfile.lock",
    "podfile",
    "podfile.lock",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "composer.json",
    "composer.lock",
    "mix.exs",
];

/// Extensions that mean editable source.
const EXTENSION_RULES: &[(&str, StructuralChange)] = &[
    ("rs", StructuralChange::SourceModified),
    ("go", StructuralChange::SourceModified),
    ("py", StructuralChange::SourceModified),
    ("ts", StructuralChange::SourceModified),
    ("tsx", StructuralChange::SourceModified),
    ("js", StructuralChange::SourceModified),
    ("jsx", StructuralChange::SourceModified),
    ("css", StructuralChange::SourceModified),
    ("scss", StructuralChange::SourceModified),
    ("rb", StructuralChange::SourceModified),
    ("java", StructuralChange::SourceModified),
    ("kt", StructuralChange::SourceModified),
    ("swift", StructuralChange::SourceModified),
    ("c", StructuralChange::SourceModified),
    ("h", StructuralChange::SourceModified),
    ("cc", StructuralChange::SourceModified),
    ("cpp", StructuralChange::SourceModified),
    ("cs", StructuralChange::SourceModified),
    ("php", StructuralChange::SourceModified),
    ("sql", StructuralChange::SourceModified),
    ("sh", StructuralChange::SourceModified),
    ("ps1", StructuralChange::SourceModified),
    ("svelte", StructuralChange::SourceModified),
    ("vue", StructuralChange::SourceModified),
    ("dart", StructuralChange::SourceModified),
    ("ex", StructuralChange::SourceModified),
    ("exs", StructuralChange::SourceModified),
    ("lua", StructuralChange::SourceModified),
    ("zig", StructuralChange::SourceModified),
];

fn prompt_id() -> ExtractorId {
    crate::record::prompt_extractor_id()
}

fn diff_id() -> ExtractorId {
    crate::record::diff_extractor_id()
}

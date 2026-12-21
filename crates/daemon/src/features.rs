// SPDX-License-Identifier: AGPL-3.0-only
//! The feature extractor's switch, and the extractor itself, for the one setting a person has to throw by hand.
//!
//! Off unless `tandem features on` says otherwise, and what turns on is the record listed by [`disclose`]:
//! closed vocabulary labels, bounded numbers, and ids this journal already made. A prompt or a patch is an
//! argument to a function that ends here. It is never a stored value, so there is nothing to redact.

use crate::report;
use crate::store::{Draft, Store};
use anyhow::Result;
use serde_json::json;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tandem_events::Actor;
use tandem_features::{
    ClockQuality, ComponentRef, DiffContext, EvidenceOrigin, FeatureRecord, Opaque, PromptContext,
    RecordContext, SimilarityBucket, Slug, SourceGroup, TaskLink, TaskLinkBasis,
    extract_diff_features, extract_prompt_features, source_group_of,
};
use tandem_features::{
    DIFF_EXTRACTOR_ID, PROMPT_EXTRACTOR_ID, diff_rules_digest, prompt_rules_digest,
};
use uuid::Uuid;

/// The journal key that holds the switch. Absence means off, as every other setting here does.
pub const SWITCH: &str = "features";
/// When the switch was last turned on by hand, and when last turned off. Consent is dated, not assumed.
pub const CONSENT_MS: &str = "features_consent_ms";
pub const OFF_MS: &str = "features_off_ms";

/// Whether extraction runs. A journal that does not answer is a journal that says no.
pub fn on(store: &Store) -> bool {
    matches!(store.meta(SWITCH), Ok(Some(state)) if state == "on")
}

/// Turns it on, and dates the agreement. The caller prints [`disclose`] first, so this only ever follows a
/// person who has just been shown what they are switching.
pub fn enable(store: &Store, now: i64) -> Result<()> {
    store.set_meta(SWITCH, Some("on"))?;
    store.set_meta(CONSENT_MS, Some(&now.to_string()))?;
    store.set_meta(OFF_MS, None)?;
    Ok(())
}

/// Turns it off. Records already written stay, because they hold no text to withdraw.
pub fn disable(store: &Store, now: i64) -> Result<()> {
    store.set_meta(SWITCH, Some("off"))?;
    store.set_meta(OFF_MS, Some(&now.to_string()))?;
    Ok(())
}

/// The whole of one record, printed before the switch moves: which fields, which labels each allows, and how
/// large each number can get. Anything not listed here is not in a record.
pub fn disclose() {
    println!(
        "Turning this on makes the recorder read the prompt and patch text your tools already hand it, in the\n\
         process that receives it, and write one `feature.record` event per prompt and per patch. Text is read\n\
         and dropped inside that call. A record holds this, and nothing else:\n\n\
         \x20 event_id, project_id\n\
         \x20                  which event and which project this describes: ids the journal already\n\
         \x20                  made from session ids and hashes. None of them comes out of your words.\n\
         \x20 extractor_id, extractor_digest\n\
         \x20                  which rules wrote it, {PROMPT_EXTRACTOR_ID} or {DIFF_EXTRACTOR_ID}, and a\n\
         \x20                  digest of those rules\n\
         \x20 source_group     one of harness_local, editor_extension, local_daemon, hook,\n\
         \x20                  provider_shared, os_sensor, other\n\
         \x20 task_link        the objective id, and whether your tool named it or Tandem inferred it\n\
         \x20 source_event_ids up to 16 events this draws on, each one an event Tandem already wrote\n\
         \x20 observed_at_ms   the time of the prompt or of the call\n\
         \x20 missing          up to 12 closed names for what the rules could not read, such as\n\
         \x20                  intent, structural_change, clock_quality\n\n\
         Then, under `features`, only these labels and numbers:\n\n\
         \x20 intent           up to 4 of plan, implement, debug, explain, compare, test, revise, learn, other\n\
         \x20 intent_confidence, evaluation_confidence, structural_confidence\n\
         \x20                  one of 0, 125, 250, 375, 500, 625, 750, 875, 1000\n\
         \x20 constraint_count 0 to 64, constraint_bucket one of xs, s, m, l, xl\n\
         \x20 references_feedback, has_hypothesis, has_reasoning, dependency_changed  true or false\n\
         \x20 specificity      one of unknown, referenced, generic, repeated\n\
         \x20 similarity_bucket one of unknown, distinct, similar, repeat\n\
         \x20 provenance       up to 6 of measured_composition, source_reported_generated,\n\
         \x20                  local_input_corroboration, paste_observed, repetition_observed, unknown\n\
         \x20 evaluation       up to 4 of inspected_change, referenced_component, ran_test, used_preview,\n\
         \x20                  accepted, rejected, revised\n\
         \x20 structural       up to 10 of source_added, source_modified, source_removed, test_changed,\n\
         \x20                  docs_changed, config_changed, dependency_changed, asset_changed,\n\
         \x20                  design_changed, other\n\
         \x20 added_bucket, removed_bucket  one of xs, s, m, l, xl. Counts never leave as counts.\n\
         \x20 revert           one of net_zero_change, content_restored, file_removed\n\
         \x20 investigation    up to 4 of alternative_change, approach_change, check_transition,\n\
         \x20                  experiment_variation\n\
         \x20 execution_relevance up to 6 of task_linked_read, task_linked_edit, task_linked_operation,\n\
         \x20                  operation_progress, operation_wait, verified_artifact\n\
         \x20 continuity       up to 4 of resource_overlap, objective_edge, revision_relation\n\
         \x20 evidence         origin, mode and clock, each one closed name, plus up to 16 short tags\n\n\
         No prompt, reply, command, path, file name, project name, address or email is in a record, in a log or\n\
         on the wire. A language or wording the rules do not reach is recorded as missing, never as a negative\n\
         label. `tandem features off` stops it at once, and `tandem pause` or ignoring a project stops it too."
    );
}

/// `tandem features status`: the switch, when it was agreed to, and which rules a record names.
pub fn summary(store: &Store, now: i64) -> Result<()> {
    let state = store.meta(SWITCH)?;
    let on = state.as_deref() == Some("on");
    println!(
        "  features     {}",
        if on {
            "on"
        } else if state.is_some() {
            "off, by hand"
        } else {
            "off, never switched on"
        }
    );
    if let Some(ms) = store.meta(CONSENT_MS)?.and_then(|raw| raw.parse().ok()) {
        println!(
            "  agreed       {}, {}",
            report::ago(ms, now),
            if on { "still on" } else { "turned off later" }
        );
    }
    if !on && let Some(ms) = store.meta(OFF_MS)?.and_then(|raw| raw.parse().ok()) {
        println!("  turned off   {}", report::ago(ms, now));
    }
    println!(
        "  schema       record {}, features {}",
        tandem_features::RECORD_SCHEMA_VERSION,
        tandem_features::FEATURE_SCHEMA_VERSION
    );
    println!(
        "  prompt rules {PROMPT_EXTRACTOR_ID} {}",
        prompt_rules_digest()
    );
    println!("  diff rules   {DIFF_EXTRACTOR_ID} {}", diff_rules_digest());
    let (records, oldest): (i64, Option<i64>) = store.db.query_row(
        "SELECT count(*), min(occurred_at_ms) FROM events WHERE event_type = 'feature.record'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    println!(
        "  records      {}",
        match (records, oldest) {
            (0, _) => "none yet".to_owned(),
            (n, Some(at)) => format!("{n}, the first {}", report::ago(at, now)),
            (n, None) => format!("{n}"),
        }
    );
    if on {
        println!("  while        paused, or for an ignored project, nothing is read");
    }
    Ok(())
}

/// One line for `tandem status`, so the switch shows up wherever the recorder's settings do.
pub fn describe(store: &Store, now: i64) -> Result<String> {
    Ok(if on(store) {
        match store.meta(CONSENT_MS)?.and_then(|raw| raw.parse().ok()) {
            Some(ms) => format!(
                "  features     on, closed labels only, agreed {}",
                report::ago(ms, now)
            ),
            None => "  features     on, closed labels only".to_owned(),
        }
    } else {
        "  features     off: prompt and patch text is hashed, never read for features".to_owned()
    })
}

/// A reported fault is repeated at most this often, so a broken extractor is not a new event per hook.
const NOTE_MS: &str = "features_note_ms";
const NOTE_GAP: i64 = 10 * 60 * 1000;

/// Which harnesses hand over prompt or patch text, and so are the only ones this reads. A plugin that reports a
/// prompt in its own field is not one of them: the disclosure was written for these three tools.
fn extracts(source: &str) -> bool {
    matches!(source, "claude" | "codex" | "cursor")
}

/// Whether to bother reading at all: the switch, and a harness that carries text. Checked before any patch is
/// assembled, so a journal with the switch off copies nothing and builds nothing.
/// Never while paused: held work carries no text, whatever the person decides about it later.
pub(crate) fn wants(store: &Store, source: &str) -> bool {
    extracts(source) && on(store) && store.paused().is_ok_and(|paused| !paused)
}

/// Default wait for an individual extractor; the separate whole-hook target is a 50 ms p95.
pub(crate) const DEFAULT_EXTRACTION_BUDGET: Duration = Duration::from_millis(25);
/// A text past either limit is a paste of a whole tree or a vendored diff. It is not read at all.
const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_TEXT_LINES: usize = 20_000;

/// Names whose contents are keys rather than code, and names that hold no source text. Both stop a record: a
/// private key is never worth reading, and a PNG has no structure to describe. `.env` and the build trees are
/// already covered by `projects::excluded`.
const SECRET_NAMES: [&str; 9] = [
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".htpasswd",
];
/// A name with one of these in it holds a secret. A lexer's `token.rs` is lost with them, which is the right way
/// to be wrong: a skipped file costs a record, a read one costs privacy.
const SECRET_WORDS: [&str; 6] = [
    "secret",
    "token",
    "password",
    "credential",
    "apikey",
    "api_key",
];
const SECRET_ENDS: [&str; 7] = [".pem", ".key", ".p12", ".pfx", ".crt", ".asc", ".kdbx"];
const NOT_TEXT: [&str; 14] = [
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".pdf", ".zip", ".gz", ".xz", ".tar",
    ".woff", ".woff2", ".so",
];

/// The ids a hook already holds for this piece of work. Not one of them comes out of the text it carries.
pub(crate) struct Links<'a> {
    source: &'a str,
    actor: Actor,
    task: &'a str,
    run: Option<&'a str>,
    project: &'a str,
    /// The project's name, which the rules match words against here and never send anywhere.
    name: String,
    at: i64,
}

impl<'a> Links<'a> {
    /// The links for one report, from the ids a hook resolved. `None` is a project this journal does not know or
    /// has been told to leave alone, and both stop extraction as surely as the switch does.
    pub(crate) fn new(
        store: &Store,
        source: &'a str,
        task: &'a str,
        project: &'a str,
        run: Option<&'a str>,
        actor: Actor,
        at: i64,
    ) -> Option<Self> {
        // Do not list, sort and allocate every registered root to re-identify one known project.
        // Keep the ignore check in the same read; missing rows and read errors both say no.
        let name = store
            .db
            .query_row(
                "SELECT p.name FROM projects p WHERE p.id = ?1
                 AND NOT EXISTS (SELECT 1 FROM ignored i WHERE i.root = p.root)",
                [project],
                |row| row.get(0),
            )
            .ok()?;
        Some(Links {
            source,
            actor,
            task,
            run,
            project,
            name,
            at,
        })
    }
}

impl Links<'_> {
    /// Everything a record needs that is not the text: which event it describes, which project owns it, where the
    /// report came from and how good that clock was.
    fn identity(&self) -> RecordContext {
        let mut ctx = RecordContext::new(Uuid::new_v4(), Uuid::nil(), self.at);
        ctx.source_group = Slug::new(self.source)
            .as_ref()
            .map_or(SourceGroup::Other, source_group_of);
        ctx.origin = EvidenceOrigin::NativeHook;
        // The device's own wall clock, uncorrected. Saying so is part of the record being honest.
        ctx.clock = ClockQuality::Local;
        ctx.task_link = Opaque::new(self.task).map(|id| TaskLink {
            id,
            basis: TaskLinkBasis::Native,
        });
        ctx
    }
}

/// A fault, told the way a missing screen lock is: a `source.health` note with a closed code, at most once per
/// gap, and never a word of the input that caused it.
fn note(store: &Store, code: &str, at: i64) {
    let last: Option<i64> = store
        .meta(NOTE_MS)
        .ok()
        .flatten()
        .and_then(|raw| raw.parse().ok());
    if last.is_some_and(|then| at - then < NOTE_GAP) {
        return;
    }
    let mut draft = Draft::new("recourse", "source.health", Actor::Unknown, at);
    draft.payload = json!({ "capabilities": [], "code": code, "gap_ms": 0u64 });
    if store.append(draft).is_ok() {
        let _ = store.set_meta(NOTE_MS, Some(&at.to_string()));
    }
}

// Semantic tests should not drop records because the runner is busy. The latency test explicitly
// selects the real default on its own thread, without changing concurrent semantic tests.
#[cfg(test)]
thread_local! {
    static TEST_BUDGET: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::from_secs(30)) };
}

#[cfg(test)]
pub(crate) fn with_default_hook_budget<T>(run: impl FnOnce() -> T) -> T {
    struct Restore<'a>(&'a std::cell::Cell<Duration>, Duration);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }
    TEST_BUDGET.with(|cell| {
        let _restore = Restore(cell, cell.replace(DEFAULT_EXTRACTION_BUDGET));
        run()
    })
}

fn budget() -> Duration {
    #[cfg(test)]
    return TEST_BUDGET.get();
    #[cfg(not(test))]
    budget_from_env()
}

#[cfg(not(test))]
fn budget_from_env() -> Duration {
    static ONCE: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *ONCE.get_or_init(|| {
        std::env::var("TANDEM_FEATURES_BUDGET_MS")
            .ok()
            .and_then(|raw| raw.parse::<u64>().ok())
            .map_or(DEFAULT_EXTRACTION_BUDGET, Duration::from_millis)
    })
}

thread_local! {
    // Just a receiver. Dropping the caller never invalidates memory a worker uses.
    static PENDING: RefCell<Option<mpsc::Receiver<FeatureRecord>>> = const { RefCell::new(None) };
}

/// At most one unfinished extraction per calling thread. A later call never joins a late worker,
/// starts a backlog behind it, or returns its result as the answer to a different report.
fn within_budget<T: Send + 'static>(
    pending: &mut Option<mpsc::Receiver<T>>,
    allowed: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<Option<T>> {
    if allowed.is_zero()
        || pending
            .as_ref()
            .is_some_and(|previous| matches!(previous.try_recv(), Err(mpsc::TryRecvError::Empty)))
    {
        return Ok(None);
    }
    // An old answer (or a disconnected worker) is discarded, never journaled.
    *pending = None;
    let began = Instant::now();
    let (done, waiting) = mpsc::sync_channel(1);
    std::thread::Builder::new().spawn(move || {
        let _ = done.send(work());
    })?;
    let remaining = allowed.saturating_sub(began.elapsed());
    if !remaining.is_zero() {
        match waiting.recv_timeout(remaining) {
            Ok(result) => return Ok(Some(result)),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    *pending = Some(waiting);
    Ok(None)
}

fn guarded<F>(store: &Store, at: i64, work: F) -> Option<FeatureRecord>
where
    F: FnOnce() -> FeatureRecord + Send + 'static,
{
    let result = PENDING
        .with_borrow_mut(|pending| within_budget(pending, budget(), work))
        .ok()?;
    if result.is_none() {
        note(store, "features-late", at);
    }
    result
}

/// Stores one record. It names the event it describes, so the envelope is written with that id rather than a new
/// one, which is what the shared check requires of the pair.
fn write(store: &Store, links: &Links, found: Option<FeatureRecord>) {
    let Some(record) = found else { return };
    if record.validate().is_err() {
        note(store, "features-refused", links.at);
        return;
    }
    let mut draft = Draft::new(links.source, "feature.record", links.actor, links.at);
    draft.project = Some(links.project);
    draft.task = Some(links.task);
    draft.run = links.run;
    draft.payload = json!(record);
    if store
        .append_as(draft, record.event_id, Uuid::nil())
        .is_err()
    {
        note(store, "features-refused", links.at);
    }
}

/// Whether a path holds something the extractor must not read.
fn unreadable(file: &str) -> bool {
    let path = PathBuf::from(file.replace('\\', "/"));
    if crate::projects::excluded(&path) {
        return true;
    }
    let name = |part: &std::ffi::OsStr| part.to_string_lossy().to_lowercase();
    let hidden = |text: &str| {
        SECRET_NAMES.contains(&text) || SECRET_WORDS.iter().any(|word| text.contains(word))
    };
    if path
        .components()
        .any(|part| hidden(&name(part.as_os_str())))
    {
        return true;
    }
    let leaf = name(path.file_name().unwrap_or_default());
    SECRET_ENDS.iter().any(|end| leaf.ends_with(end))
        || NOT_TEXT.iter().any(|end| leaf.ends_with(end))
        // A NUL or another control byte is a machine's output. No patch someone wrote holds one.
        || file
            .bytes()
            .any(|byte| byte < 14 && byte != b'\t' && byte != b'\n' && byte != b'\r')
}

/// A text within the caps, copied so the worker owns it and it dies with the record.
fn readable(text: &str) -> Option<String> {
    (text.len() <= MAX_TEXT_BYTES && text.lines().count() <= MAX_TEXT_LINES)
        .then(|| text.to_owned())
}

fn slug(name: &str) -> Slug {
    Slug::new(name).unwrap_or_else(|| Slug::new("local").expect("a short name is a slug"))
}

/// Whether this very prompt was already sent in this task: the one comparison the journal can make without
/// keeping the text. `None` means it was never compared, which a record reads as unknown rather than as new.
fn repeat(store: &Store, task: &str, text: &str) -> Option<SimilarityBucket> {
    let times: i64 = store
        .db
        .query_row(
            "SELECT times FROM prompts WHERE task = ?1 AND digest = ?2",
            rusqlite::params![task, store.hash("prompt", text.trim())],
            |r| r.get(0),
        )
        .ok()?;
    Some(match times {
        0 | 1 => SimilarityBucket::Distinct,
        _ => SimilarityBucket::Repeat,
    })
}

/// One prompt, read in the process that received it. The record is the only thing that outlives the call.
pub(crate) fn prompt(store: &Store, text: &str, links: &Links) {
    if !on(store) {
        return;
    }
    let Some(words) = readable(text) else {
        note(store, "features-too-large", links.at);
        return;
    };
    let mut identity = links.identity();
    identity.capabilities = vec![slug("prompt-lexicon"), slug("local-repeats")];
    let named = links.name.trim();
    let ctx = PromptContext {
        identity,
        similarity: repeat(store, links.task, &words),
        // The project's own folder name is the one component this journal tracks. Matching is local, and only
        // the closed label `referenced` survives it.
        name_known_components: !named.is_empty(),
        components: Opaque::new(links.project)
            .map(|id| {
                vec![ComponentRef {
                    alias: named.to_owned(),
                    id,
                }]
            })
            .unwrap_or_default(),
        ..Default::default()
    };
    let found = guarded(store, links.at, move || {
        extract_prompt_features(&words, &ctx)
    });
    write(store, links, found);
}

/// One patch, read in the process that received it. Structure leaves: which kinds of file moved, in what size
/// buckets, and whether lines came back again.
pub(crate) fn diff(store: &Store, patch: &str, file: &str, links: &Links) {
    if !on(store) {
        return;
    }
    if unreadable(file) {
        note(store, "features-skipped", links.at);
        return;
    }
    let Some(body) = readable(patch) else {
        note(store, "features-too-large", links.at);
        return;
    };
    let mut identity = links.identity();
    identity.capabilities = vec![slug("diff-structure")];
    let ctx = DiffContext {
        identity,
        attached_to_run: links.run.is_some(),
        // The change event was written by the same call, one step before this one.
        artifact_recorded: true,
        ..Default::default()
    };
    let found = guarded(store, links.at, move || extract_diff_features(&body, &ctx));
    write(store, links, found);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Journal {
        root: PathBuf,
        store: Store,
        project: String,
    }

    impl Journal {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("tandem-{name}-{}", Uuid::new_v4().simple()));
            let project = root.join("home/app");
            std::fs::create_dir_all(project.join(".git")).unwrap();
            let store = Store::open(&root.join("state"), &root.join("home")).unwrap();
            let id = store.add_project(&project).unwrap().id;
            Journal {
                root,
                store,
                project: id,
            }
        }
    }

    impl Drop for Journal {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn count(store: &Store, event_type: &str) -> i64 {
        store
            .db
            .query_row(
                "SELECT count(*) FROM events WHERE event_type = ?1",
                [event_type],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn notes(store: &Store) -> Vec<String> {
        store
            .db
            .prepare("SELECT body FROM events WHERE event_type = 'source.health'")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    fn links(journal: &Journal) -> Links<'_> {
        Links::new(
            &journal.store,
            "claude",
            "t-1",
            &journal.project,
            None,
            Actor::Human,
            1_795_903_200_000,
        )
        .expect("the project this journal just registered")
    }

    #[test]
    fn late_work_cannot_block_the_following_hook_or_queue_another_extraction() {
        let (release, blocked) = mpsc::channel::<u8>();
        let (returned, progress) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let mut pending = None;
                // No sleep or scheduling race: only the test supervisor can release this worker.
                assert_eq!(
                    within_budget(&mut pending, Duration::from_millis(1), move || {
                        blocked.recv().unwrap_or_default()
                    })
                    .unwrap(),
                    None
                );
                let (ran, ran_rx) = mpsc::channel();
                assert_eq!(
                    within_budget(&mut pending, Duration::from_secs(5), move || {
                        let _ = ran.send(());
                        9
                    })
                    .unwrap(),
                    None
                );
                assert_eq!(ran_rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
                // The hook owner can go away while work still owns its input and reply channel.
                drop(pending);
                returned.send(()).unwrap();
            });
            // A broken implementation fails this test rather than hanging the suite forever.
            let before_release = progress.recv_timeout(Duration::from_secs(10));
            let _ = release.send(7);
            before_release.expect("next hook blocked behind a late extractor");
        });
    }

    #[test]
    fn an_old_answer_or_disconnected_worker_is_never_attributed_to_a_new_report() {
        for answer in [Some(7_u8), None] {
            let (done, waiting) = mpsc::channel();
            if let Some(value) = answer {
                done.send(value).unwrap();
            }
            drop(done);
            let mut pending = Some(waiting);
            assert_eq!(
                within_budget(&mut pending, Duration::from_secs(10), || 9).unwrap(),
                Some(9)
            );
            assert!(pending.is_none());
        }
    }

    #[test]
    fn zero_budget_does_not_start_or_queue_work() {
        let (ran, ran_rx) = mpsc::channel();
        let mut pending = None;
        assert_eq!(
            within_budget(&mut pending, Duration::ZERO, move || ran.send(()).unwrap()).unwrap(),
            None
        );
        assert!(pending.is_none());
        assert_eq!(ran_rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    /// A record the schema would not sign off on never reaches the journal: the wire already refuses it, so
    /// writing it here would only fill the outbox with something a server drops.
    #[test]
    fn a_record_that_does_not_validate_is_never_journaled() {
        let journal = Journal::new("refused");
        let words = "why does the login redirect loop twice";
        let mut found = extract_prompt_features(words, &PromptContext::default());
        // One past the cap the record contract puts on a label set.
        found.features.evidence.capabilities = vec![slug("prompt-lexicon"); 17];
        assert!(found.validate().is_err());
        write(&journal.store, &links(&journal), Some(found));
        assert_eq!(count(&journal.store, "feature.record"), 0);
        assert!(
            notes(&journal.store)
                .iter()
                .any(|note| note.contains("features-refused")),
            "nothing says why: {:?}",
            notes(&journal.store)
        );

        // The same call with a record that is fine is written, so the refusal above is the reason.
        write(
            &journal.store,
            &links(&journal),
            Some(extract_prompt_features(words, &PromptContext::default())),
        );
        assert_eq!(count(&journal.store, "feature.record"), 1);
    }

    /// A project this journal was told to leave alone stops extraction as surely as the switch does.
    #[test]
    fn a_folder_that_is_not_here_has_no_links() {
        let mut journal = Journal::new("unknown");
        assert!(
            Links::new(
                &journal.store,
                "claude",
                "t-1",
                &Uuid::new_v4().to_string(),
                None,
                Actor::Human,
                1_795_903_200_000,
            )
            .is_none(),
            "a project nobody registered still made links"
        );

        let root = journal.root.join("home/app");
        journal.store.ignore(&root).unwrap();
        assert!(
            Links::new(
                &journal.store,
                "claude",
                "t-1",
                &journal.project,
                None,
                Actor::Human,
                1_795_903_200_000,
            )
            .is_none(),
            "an ignored folder still made links"
        );
    }

    #[test]
    fn an_explicitly_ignored_root_is_rejected_even_when_still_registered() {
        let journal = Journal::new("registered-and-ignored");
        assert_eq!(links(&journal).name, "app");
        journal
            .store
            .db
            .execute(
                "INSERT INTO ignored (root) VALUES (?1)",
                [journal.root.join("home/app").to_string_lossy()],
            )
            .unwrap();
        assert!(
            Links::new(
                &journal.store,
                "claude",
                "t-1",
                &journal.project,
                None,
                Actor::Human,
                0
            )
            .is_none()
        );
    }

    #[test]
    fn a_failed_ignore_lookup_cannot_authorize_feature_extraction() {
        let journal = Journal::new("unavailable-ignore-table");
        assert_eq!(links(&journal).name, "app");
        journal
            .store
            .db
            .execute("ALTER TABLE ignored RENAME TO unavailable_ignored", [])
            .unwrap();
        assert!(
            Links::new(
                &journal.store,
                "claude",
                "t-1",
                &journal.project,
                None,
                Actor::Human,
                0
            )
            .is_none()
        );
    }

    /// The names that keep a file out of the extractor, and the ones that do not.
    #[test]
    fn a_secret_file_or_a_binary_is_never_read() {
        for file in [
            ".env",
            "/srv/app/.env.local",
            "config/credentials.rs",
            "id_rsa",
            "tls/server.pem",
            "secrets/service-account.json",
            "assets/logo.png",
            "build/app.zip",
            "build/libssl.so",
            "raw/font.woff2",
            "\0/x.rs",
        ] {
            assert!(unreadable(file), "{file} would be read");
        }
        for file in [
            "src/login.rs",
            "docs/notes.md",
            "tests/api.rs",
            "app/controllers/sessions_controller.rb",
            "/home/dev/code/app/main.go",
        ] {
            assert!(!unreadable(file), "{file} would be skipped");
        }
    }

    /// Text is capped before it is copied, so an oversize report costs nothing and makes no record.
    #[test]
    fn text_past_the_cap_is_not_copied() {
        assert!(readable(&"a".repeat(MAX_TEXT_BYTES + 1)).is_none());
        assert!(readable(&"line\n".repeat(MAX_TEXT_LINES + 1)).is_none());
        assert!(
            readable(&"a".repeat(MAX_TEXT_BYTES)).is_some(),
            "the cap is the last size that fits"
        );
        assert!(readable("why does the login redirect loop twice").is_some());
    }

    /// Only the harnesses whose reports carry the text are read at all.
    #[test]
    fn only_a_source_that_supplies_text_is_read() {
        for source in ["claude", "codex", "cursor"] {
            assert!(extracts(source), "{source} sends text and is not read");
        }
        for source in [
            "gemini", "opencode", "kilo", "pi", "omp", "qwen", "droid", "hermes", "vscode",
        ] {
            assert!(
                !extracts(source),
                "{source} is read although it sends no text here"
            );
        }
    }
}

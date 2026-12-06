// SPDX-License-Identifier: AGPL-3.0-only
//! The feature extractor's switch, and the extractor itself, for the one setting a person has to throw by hand.
//!
//! Off unless `tandem features on` says otherwise, and what turns on is the record listed by [`disclose`]:
//! closed vocabulary labels, bounded numbers, and ids this journal already made. A prompt or a patch is an
//! argument to a function that ends here. It is never a stored value, so there is nothing to redact.

use crate::report;
use crate::store::Store;
use anyhow::Result;
use tandem_features::{
    DIFF_EXTRACTOR_ID, PROMPT_EXTRACTOR_ID, diff_rules_digest, prompt_rules_digest,
};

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
        println!(
            "  while        paused, or for an ignored project, nothing is read or written at all"
        );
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

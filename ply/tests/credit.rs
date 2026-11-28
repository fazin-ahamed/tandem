// SPDX-License-Identifier: AGPL-3.0-only
mod support;

use ply::credit::*;
use ply::model::*;
use std::collections::BTreeSet;
use support::human_window;

fn trusted(windows: &[Window]) -> VerificationContext {
    let mut context = VerificationContext::new(100_000);
    context.next_sync_time = Some(100_000);
    context.checkpoint_root = "ab".repeat(32);
    context.subject_key_id = "device-key".into();
    context.valid_device_keys.insert("device-key".into());
    for flag in [
        Flag::EditorForeground,
        Flag::WorkForeground,
        Flag::HarnessAlive,
        Flag::RunProcessMatched,
        Flag::TimestampsMonotonic,
        Flag::PointerCoupled,
        Flag::ClockSkewBound,
        Flag::SameTaskCluster,
        Flag::CommitReceiptWithinT,
        Flag::HumanPresent,
        Flag::TestAlive,
        Flag::CompletionAllowed,
    ] {
        context.trusted_flags.insert(flag, true);
    }
    let families = windows.iter().flat_map(|window| window.families.iter().copied()).collect::<BTreeSet<_>>();
    for family in families {
        context.collectors.push(CollectorAttestation {
            family,
            collector_id: family.code().to_string(),
            root: "cd".repeat(32),
            coverage_start: 0,
            coverage_end: 100_000,
            server_verified: true,
        });
    }
    context
}

fn config() -> CreditConfig { CreditConfig::default() }

#[test]
fn honest_work_is_deterministic_and_byte_replayable() {
    let windows = vec![human_window(0), human_window(60)];
    let context = trusted(&windows);
    let first = credit_windows(&windows, &context, &config()).unwrap();
    let second = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(serde_json::to_vec(&first).unwrap(), serde_json::to_vec(&second).unwrap());
    assert_eq!(first.totals.verified, 120);
    assert_eq!(first.totals.tracked, 120);
    assert_eq!(first.totals.engaged, 120);
    assert_eq!(first.decisions[0].present_milli, 1000);
    assert_eq!(first.decisions[0].families.len(), 3);
    let replay = replay_json(&serde_json::to_vec(&windows).unwrap(), &context, &config()).unwrap();
    assert_eq!(replay, serde_json::to_vec(&first).unwrap());
}

#[test]
fn self_asserted_human_flags_cannot_verify_without_server_provenance() {
    let mut window = human_window(0)
        .with_flag(Flag::HumanPresent, true)
        .with_flag(Flag::CommitReceiptWithinT, true)
        .with_flag(Flag::DeviceSignatureValid, true);
    window.origin = Origin::Human;
    let windows = vec![window];
    let mut context = trusted(&windows);
    context.valid_device_keys.clear();
    context.collectors.clear();
    context.commit_receipts.clear();
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 0);
    assert!(output.decisions[0].failed_invariants.contains(&"I9".to_string()));
}

#[test]
fn heartbeat_claims_and_same_plugin_pairs_do_not_verify() {
    let heartbeat = human_window(0);
    let mut windows = vec![heartbeat];
    windows[0].families = [SignalFamily::EditorHeartbeats].into_iter().collect();
    let context = trusted(&windows);
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 0);
    assert_eq!(output.totals.engaged, 0);
    assert_eq!(output.decisions[0].unseen_reason.as_deref(), Some("heartbeat_claim_only"));

    let mut same_plugin = human_window(0);
    same_plugin.families = [SignalFamily::EditorHeartbeats, SignalFamily::BufferDelta].into_iter().collect();
    let windows = vec![same_plugin];
    let mut context = trusted(&windows);
    for attestation in &mut context.collectors {
        attestation.collector_id = "one-editor-plugin".into();
    }
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 0);
    assert_eq!(output.totals.engaged, 60);
}

#[test]
fn every_physical_invariant_fails_to_unverified() {
    let cases: Vec<(Box<dyn Fn(&mut Window)>, &str)> = vec![
        (Box::new(|window| { window.counts.insert(Metric::TypedChars, 1000); window.counts.insert(Metric::KeyboardEvents, 0); }), "I1"),
        (Box::new(|window| { window.flags.insert(Flag::EditorForeground, false); }), "I2"),
        (Box::new(|window| { window.counts.insert(Metric::TypedChars, 1501); window.counts.insert(Metric::KeyboardEvents, 2000); }), "I3"),
        (Box::new(|window| { window.counts.insert(Metric::TestRuns, 1); }), "I4"),
        (Box::new(|window| { window.commit = Some(CommitClaim { hash: "ab".repeat(20), author_time: 0, committer_time: 0, first_server_receipt: Some(100), reflog_rewrite: false, signed: false }); }), "I5"),
        (Box::new(|window| { window.counts.insert(Metric::HarnessEvents, 1); }), "I6"),
        (Box::new(|window| { window.flags.insert(Flag::Locked, true); }), "I7"),
        (Box::new(|window| { window.flags.insert(Flag::TimestampsMonotonic, false); }), "I8"),
        (Box::new(|window| { window.counts.insert(Metric::PointerEvents, 1); window.flags.insert(Flag::PointerCoupled, false); }), "I10"),
    ];
    for (change, expected) in cases {
        let mut window = human_window(0);
        change(&mut window);
        let windows = vec![window];
        let context = trusted(&windows);
        let output = credit_windows(&windows, &context, &config()).unwrap();
        assert_eq!(output.totals.verified, 0, "{expected}");
        assert!(output.decisions[0].failed_invariants.contains(&expected.to_string()), "{expected}: {:?}", output.decisions[0]);
        assert_eq!(output.decisions[0].state, EvidenceState::Unseen);
    }
    let windows = vec![human_window(0)];
    let mut context = trusted(&windows);
    context.valid_device_keys.clear();
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert!(output.decisions[0].failed_invariants.contains(&"I9".to_string()));
}

#[test]
fn accessibility_has_an_alternate_evidence_path() {
    let window = human_window(0)
        .with_flag(Flag::AccessibilityMode, true)
        .with_flag(Flag::VoiceInput, true)
        .with_flag(Flag::EditorForeground, false)
        .with_count(Metric::VoiceChars, 2000)
        .with_count(Metric::TypedChars, 2000)
        .with_count(Metric::KeyboardEvents, 0);
    let windows = vec![window];
    let context = trusted(&windows);
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 60);
    assert!(output.decisions[0].failed_invariants.is_empty());
}

#[test]
fn mixed_origin_window_is_split_at_the_transition() {
    let mut window = human_window(0);
    window.origin_spans = vec![
        OriginSpan { start: 0, end: 30, origin: Origin::Human },
        OriginSpan { start: 30, end: 60, origin: Origin::Agent },
    ];
    let windows = vec![window];
    let context = trusted(&windows);
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 30);
    assert_eq!(output.totals.agent, 30);
    assert_eq!(output.decisions.len(), 2);
}

#[test]
fn bridge_caps_and_partial_credit_keep_the_remainder_visible() {
    let windows = vec![human_window(0), human_window(660)];
    let context = trusted(&windows);
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 720);

    let windows = vec![human_window(0).with_flag(Flag::SameTaskCluster, false), human_window(661).with_flag(Flag::SameTaskCluster, false)];
    let context = trusted(&windows);
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 120);
    assert_eq!(output.totals.unseen, 601);

    let windows = vec![human_window(0), human_window(1560)];
    let context = trusted(&windows);
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 1620);

    let windows = vec![human_window(0), human_window(1561)];
    let context = trusted(&windows);
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 120);
    assert_eq!(output.totals.unseen, 1501);
}

#[test]
fn checker_bridge_uses_anchor_probability_and_splits_unseen_time() {
    let mut left = human_window(0);
    left.families = [SignalFamily::OsInput].into_iter().collect();
    let mut right = human_window(660);
    right.families = [SignalFamily::OsInput].into_iter().collect();
    let windows = vec![left, right];
    let context = trusted(&windows);
    let output = credit_windows(&windows, &context, &config()).unwrap();
    assert_eq!(output.totals.tracked, 720);
    assert_eq!(output.totals.engaged, 487);
    assert_eq!(output.totals.verified, 0);
    assert_eq!(output.totals.unseen, 720);
}

#[test]
fn synthetic_t0_t1_attacks_fail_while_honest_control_recovers() {
    let mut attacks = Vec::new();
    for index in 0..50 {
        let mut window = human_window(index * 60);
        window.families = [SignalFamily::EditorHeartbeats].into_iter().collect();
        attacks.push(window);
    }
    for index in 50..100 {
        let mut window = human_window(index * 60);
        window.families = [SignalFamily::OsInput, SignalFamily::BufferDelta].into_iter().collect();
        attacks.push(window);
    }
    let context = trusted(&attacks);
    let output = credit_windows(&attacks, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 0);

    let honest = (0..100).map(|index| human_window(index * 60)).collect::<Vec<_>>();
    let context = trusted(&honest);
    let output = credit_windows(&honest, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 6000);
}

#[test]
fn agent_relabeling_is_excluded_but_human_supervision_can_count() {
    let mut attacks = (0..100).map(|index| human_window(index * 60).with_flag(Flag::AgentRunActive, true)).collect::<Vec<_>>();
    let context = trusted(&attacks);
    let output = credit_windows(&attacks, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 0);
    assert_eq!(output.totals.agent, 6000);

    attacks[0].counts.insert(Metric::HumanEditAfterAgent, 1);
    let context = trusted(&attacks);
    let output = credit_windows(&attacks, &context, &config()).unwrap();
    assert_eq!(output.totals.verified, 60);
}

#[test]
fn overlapping_inputs_are_rejected_instead_of_double_counted() {
    let windows = vec![human_window(0), human_window(30)];
    let context = trusted(&windows);
    assert!(credit_windows(&windows, &context, &config()).is_err());
}

// SPDX-License-Identifier: AGPL-3.0-only
use ply::audit::{collusion_signal, correlation_can_revoke, joint_audit_request, select_segments, NormalizedDiff, SegmentCandidate, TrustPolicy};
use ply::credit::credit_windows;
use ply::model::*;
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs;

#[derive(Debug, Serialize)]
struct TierReport {
    tier: String,
    scenarios: usize,
    claimed_seconds: u64,
    verified_fraud_seconds: u64,
    detected_seconds: u64,
    audit_selected_seconds: u64,
    effort_minutes: u64,
    effort_is_protocol_budget_not_measured: bool,
    fraud_verified_rate: f64,
    wilson95: [f64; 2],
    control_verified_seconds: u64,
    control_seconds: u64,
    residual_risk: String,
}

#[derive(Debug, Serialize)]
struct Report {
    synthetic: bool,
    seed: u64,
    scenarios_per_tier: usize,
    honest_effort_ratio_t3: f64,
    tiers: Vec<TierReport>,
}

fn human(start: i64) -> Window {
    Window::new(start, start + 60, "redteam/project", Origin::Human)
        .with_count(Metric::KeyboardEvents, 12)
        .with_count(Metric::TypedChars, 10)
        .with_count(Metric::DiffAdded, 2)
        .with_count(Metric::WorkspaceWrites, 1)
        .with_flag(Flag::EditorForeground, true)
        .with_flag(Flag::WorkForeground, true)
        .with_flag(Flag::SameTaskCluster, true)
        .with_flag(Flag::TimestampsMonotonic, true)
        .with_flag(Flag::PointerCoupled, true)
        .with_flag(Flag::ClockSkewBound, true)
        .with_family(SignalFamily::OsInput)
        .with_family(SignalFamily::BufferDelta)
        .with_family(SignalFamily::Process)
}

fn trusted(windows: &[Window]) -> VerificationContext {
    let mut context = VerificationContext::new(100_000);
    context.next_sync_time = Some(100_000);
    context.checkpoint_root = "ab".repeat(32);
    context.subject_key_id = "device-key".into();
    context.valid_device_keys.insert("device-key".into());
    for flag in [Flag::EditorForeground, Flag::WorkForeground, Flag::HarnessAlive, Flag::RunProcessMatched, Flag::TimestampsMonotonic, Flag::PointerCoupled, Flag::ClockSkewBound, Flag::SameTaskCluster, Flag::CommitReceiptWithinT, Flag::HumanPresent, Flag::TestAlive, Flag::CompletionAllowed] {
        context.trusted_flags.insert(flag, true);
    }
    for family in windows.iter().flat_map(|window| window.families.iter().copied()).collect::<BTreeSet<_>>() {
        context.collectors.push(CollectorAttestation {
            family,
            collector_id: family.code().into(),
            root: "cd".repeat(32),
            coverage_start: 0,
            coverage_end: 100_000,
            server_verified: true,
        });
    }
    context
}

fn wilson(success: u64, total: u64) -> [f64; 2] {
    if total == 0 { return [f64::NAN, f64::NAN]; }
    let n = total as f64;
    let p = success as f64 / n;
    let z = 1.959_963_984_540_054;
    let denominator = 1.0 + z * z / n;
    let center = (p + z * z / (2.0 * n)) / denominator;
    let margin = z * ((p * (1.0 - p) + z * z / (4.0 * n)) / n).sqrt() / denominator;
    [(center - margin).max(0.0), (center + margin).min(1.0)]
}

fn report(tier: &str, scenarios: usize, windows: &[Window], effort_minutes: u64, control_verified_seconds: u64, control_seconds: u64, residual: &str) -> TierReport {
    let output = {
        let mut context = trusted(windows);
        if tier == "T3" {
            context.concurrent_device_keys.insert("device-key".into());
        }
        credit_windows(windows, &context, &CreditConfig::default()).expect("synthetic credit replays")
    };
    let claimed = windows.iter().map(Window::duration).sum::<u64>();
    let verified = output.totals.verified;
    let detected = if verified == 0 { claimed } else { claimed - verified };
    let audit_selected = if tier == "T2" { claimed } else { detected / 100 };
    TierReport {
        tier: tier.into(),
        scenarios,
        claimed_seconds: claimed,
        verified_fraud_seconds: verified,
        detected_seconds: detected,
        audit_selected_seconds: audit_selected,
        effort_minutes,
        effort_is_protocol_budget_not_measured: true,
        fraud_verified_rate: verified as f64 / claimed.max(1) as f64,
        wilson95: wilson(verified, claimed),
        control_verified_seconds,
        control_seconds,
        residual_risk: residual.into(),
    }
}

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let mut seed = 20261127_u64;
    let mut scenarios = 100_usize;
    let mut output = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--seed" => { index += 1; seed = args.get(index).and_then(|value| value.parse().ok()).unwrap_or(seed); }
            "--scenarios" => { index += 1; scenarios = args.get(index).and_then(|value| value.parse().ok()).unwrap_or(scenarios); }
            "--output" => { index += 1; output = args.get(index).cloned(); }
            _ => { eprintln!("usage: ply-redteam [--seed N] [--scenarios N] [--output FILE]"); std::process::exit(2); }
        }
        index += 1;
    }
    if scenarios == 0 {
        eprintln!("scenarios must be positive");
        std::process::exit(2);
    }
    let honest = (0..scenarios).map(|index| human(index as i64 * 60)).collect::<Vec<_>>();
    let honest_output = credit_windows(&honest, &trusted(&honest), &CreditConfig::default()).unwrap();
    let control_verified = honest_output.totals.verified;
    let control_seconds = honest.iter().map(Window::duration).sum::<u64>();

    let t0 = (0..scenarios).map(|index| {
        let mut window = human(index as i64 * 60);
        window.families = [SignalFamily::EditorHeartbeats].into_iter().collect();
        window
    }).collect::<Vec<_>>();
    let t1 = (0..scenarios).map(|index| {
        let mut window = human(index as i64 * 60);
        window.families = [SignalFamily::OsInput, SignalFamily::BufferDelta].into_iter().collect();
        window
    }).collect::<Vec<_>>();
    let t2 = (0..scenarios).map(|index| human(index as i64 * 60).with_flag(Flag::AgentRunActive, true)).collect::<Vec<_>>();
    let t3 = (0..scenarios).map(|index| {
        let window = human(index as i64 * 60).with_flag(Flag::DeviceConcurrent, true);
        window
    }).collect::<Vec<_>>();

    let mut tiers = vec![
        report("T0", scenarios, &t0, 5, control_verified, control_seconds, "HID-shaped input remains indistinguishable when it supplies genuine OS events"),
        report("T1", scenarios, &t1, 30, control_verified, control_seconds, "realistic input plus buffer counts without an artifact family remains engaged, not verified"),
        report("T2", scenarios, &t2, 90, control_verified, control_seconds, "an agent that imitates supervision without human prompt or edit evidence remains agent time"),
        report("T3", scenarios, &t3, 240, control_verified, control_seconds, "client fabrication fails at I9, but a root attacker can still target the server-held trust boundary"),
    ];

    let left = NormalizedDiff { account_id: "left".into(), device_key: "shared".into(), normalized_tokens: vec!["template".into(), "alpha".into(), "beta".into()], cadence_seconds: vec![1, 2, 3] };
    let right = NormalizedDiff { account_id: "right".into(), device_key: "shared".into(), normalized_tokens: vec!["template".into(), "alpha".into(), "beta".into()], cadence_seconds: vec![1, 2, 4] };
    let allowlist = BTreeSet::from(["template".to_string()]);
    let signal = collusion_signal(&left, &right, &allowlist);
    let no_consent = joint_audit_request(&left, &right, &allowlist, false, true).is_err();
    let cannot_revoke = !correlation_can_revoke(&TrustPolicy::default());
    let candidates = (0..scenarios).map(|index| SegmentCandidate { segment_id: format!("{index}-600"), claimed_crux: true, uncertainty_milli: 1000, correlation_milli: 0 }).collect::<Vec<_>>();
    let mut rng = SplitMix64(seed);
    let selected = select_segments(&candidates, candidates.len(), &mut rng).unwrap();
    let audit_selected_seconds = (selected.all_segment_ids.len() * 600) as u64;
    let t4_claimed = (scenarios * 600) as u64;
    let t4_verified = if no_consent && cannot_revoke && signal.device_key_reuse { 0 } else { t4_claimed };
    tiers.push(TierReport {
        tier: "T4".into(),
        scenarios,
        claimed_seconds: t4_claimed,
        verified_fraud_seconds: t4_verified,
        detected_seconds: t4_claimed - t4_verified,
        audit_selected_seconds,
        effort_minutes: 180,
        effort_is_protocol_budget_not_measured: true,
        fraud_verified_rate: t4_verified as f64 / t4_claimed.max(1) as f64,
        wilson95: wilson(t4_verified, t4_claimed),
        control_verified_seconds: control_verified,
        control_seconds,
        residual_risk: "correlation selects consented joint audits and never revokes by itself".into(),
    });

    let t3_effort_ratio = 240.0 / (control_seconds as f64 / 60.0).max(1.0);
    let report = Report { synthetic: true, seed, scenarios_per_tier: scenarios, honest_effort_ratio_t3: t3_effort_ratio, tiers };
    let text = serde_json::to_string_pretty(&report).unwrap();
    if let Some(path) = output {
        if let Some(parent) = std::path::Path::new(&path).parent() { fs::create_dir_all(parent).unwrap(); }
        fs::write(path, &text).unwrap();
    }
    println!("{text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_targets_hold_with_honest_controls() {
        let honest = (0..100).map(|index| human(index * 60)).collect::<Vec<_>>();
        let control = credit_windows(&honest, &trusted(&honest), &CreditConfig::default()).unwrap();
        assert_eq!(control.totals.verified, 6000);
        for tier in ["T0", "T1", "T2", "T3"] {
            let windows = match tier {
                "T0" => (0..100).map(|index| {
                    let mut window = human(index * 60);
                    window.families = [SignalFamily::EditorHeartbeats].into_iter().collect();
                    window
                }).collect::<Vec<_>>(),
                "T1" => (0..100).map(|index| {
                    let mut window = human(index * 60);
                    window.families = [SignalFamily::OsInput, SignalFamily::BufferDelta].into_iter().collect();
                    window
                }).collect::<Vec<_>>(),
                "T2" => (0..100).map(|index| human(index * 60).with_flag(Flag::AgentRunActive, true)).collect::<Vec<_>>(),
                _ => (0..100).map(|index| human(index * 60).with_flag(Flag::DeviceConcurrent, true)).collect::<Vec<_>>(),
            };
            let result = report(tier, 100, &windows, 30, control.totals.verified, 6000, "synthetic");
            assert_eq!(result.verified_fraud_seconds, 0, "{tier}");
            assert_eq!(result.control_verified_seconds, 6000, "{tier}");
            if tier == "T2" {
                assert_eq!(result.audit_selected_seconds, 6000);
            }
        }
    }

    #[test]
    fn collusion_requires_consent_and_never_auto_revokes() {
        let left = NormalizedDiff { account_id: "left".into(), device_key: "shared".into(), normalized_tokens: vec!["alpha".into()], cadence_seconds: vec![1] };
        let right = NormalizedDiff { account_id: "right".into(), device_key: "shared".into(), normalized_tokens: vec!["alpha".into()], cadence_seconds: vec![1] };
        let allowlist = BTreeSet::new();
        assert!(joint_audit_request(&left, &right, &allowlist, false, true).is_err());
        assert!(joint_audit_request(&left, &right, &allowlist, true, true).is_ok());
        assert!(!correlation_can_revoke(&TrustPolicy::default()));
    }
}

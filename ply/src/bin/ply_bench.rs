// SPDX-License-Identifier: AGPL-3.0-only
use ply::credit::credit_windows;
use ply::model::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;
use std::time::Instant;

fn window(start: i64) -> Window {
    Window::new(start, start + 60, "benchmark/project", Origin::Human)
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

fn context(windows: &[Window]) -> VerificationContext {
    let mut context = VerificationContext::new(100_000);
    context.next_sync_time = Some(100_000);
    context.checkpoint_root = "ab".repeat(32);
    context.subject_key_id = "benchmark-key".into();
    context.valid_device_keys.insert("benchmark-key".into());
    for flag in [Flag::EditorForeground, Flag::WorkForeground, Flag::SameTaskCluster, Flag::TimestampsMonotonic, Flag::PointerCoupled, Flag::ClockSkewBound] {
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

fn rss() -> (u64, u64) {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let find = |name: &str| status.lines().find_map(|line| line.strip_prefix(name).and_then(|value| value.trim().strip_suffix("kB")).and_then(|value| value.trim().parse::<u64>().ok())).unwrap_or(0);
    (find("VmRSS:") * 1024, find("VmHWM:") * 1024)
}

fn clock_ticks() -> u64 {
    std::process::Command::new("getconf").arg("CLK_TCK").output().ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(100)
}

fn cpu_micros() -> u64 {
    let stat = fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields = stat.split_whitespace().collect::<Vec<_>>();
    let user = fields.get(13).and_then(|value| value.parse::<u64>().ok()).unwrap_or(0);
    let system = fields.get(14).and_then(|value| value.parse::<u64>().ok()).unwrap_or(0);
    (user + system) * 1_000_000 / clock_ticks()
}

fn percentile(sorted: &[u128], numerator: usize, denominator: usize) -> u128 {
    if sorted.is_empty() { 0 } else { sorted[(sorted.len() - 1) * numerator / denominator] }
}

fn main() {
    let windows = (0..100).map(|index| window(index * 60)).collect::<Vec<_>>();
    let context = context(&windows);
    let config = CreditConfig::default();
    for _ in 0..10 {
        let output = credit_windows(&windows, &context, &config).unwrap();
        assert_eq!(output.totals.verified, 6000);
    }
    let (rss_after_warmup, _) = rss();
    let cpu_start = cpu_micros();
    let wall_start = Instant::now();
    let mut durations = Vec::new();
    let mut trivial_durations = Vec::new();
    let mut checksum = 0_u64;
    for _ in 0..100 {
        let start = Instant::now();
        let output = credit_windows(&windows, &context, &config).unwrap();
        durations.push(start.elapsed().as_micros());
        checksum += output.totals.verified;
        let trivial = Instant::now();
        let control = windows.iter().map(Window::duration).sum::<u64>();
        trivial_durations.push(trivial.elapsed().as_micros());
        assert_eq!(control, 6000);
    }
    if checksum != 600_000 {
        eprintln!("benchmark checksum failed: {checksum}");
        std::process::exit(2);
    }
    let wall_micros = wall_start.elapsed().as_micros();
    let cpu_elapsed = cpu_micros() - cpu_start;
    durations.sort_unstable();
    trivial_durations.sort_unstable();
    let (current_rss, peak_rss) = rss();
    let cpu = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = cpu.lines().find(|line| line.starts_with("model name")).unwrap_or("unknown CPU");
    let report = json!({
        "synthetic": true,
        "measurement_scope": "credit_windows with invariants, provenance filtering and bridges; no network, database, JSON parsing or screen rendering",
        "host": model,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "iterations": 100,
        "windows_per_iteration": windows.len(),
        "checksum_verified_seconds": checksum,
        "input_payload_bytes": serde_json::to_vec(&windows).unwrap().len(),
        "config_payload_bytes": serde_json::to_vec(&config).unwrap().len(),
        "current_rss_bytes": current_rss,
        "peak_rss_bytes": peak_rss,
        "rss_delta_after_warmup_bytes": current_rss.saturating_sub(rss_after_warmup),
        "credit_p50_micros": percentile(&durations, 50, 100),
        "credit_p95_micros": percentile(&durations, 95, 100),
        "credit_max_micros": durations.last().copied().unwrap_or(0),
        "trivial_control_p50_micros": percentile(&trivial_durations, 50, 100),
        "trivial_control_p95_micros": percentile(&trivial_durations, 95, 100),
        "wall_micros": wall_micros,
        "cpu_micros": cpu_elapsed,
        "cpu_percent_of_one_core": cpu_elapsed as f64 * 100.0 / wall_micros.max(1) as f64,
        "physical_low_spec_validated": false,
        "capacity_claim": "none"
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

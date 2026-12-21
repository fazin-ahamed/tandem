// SPDX-License-Identifier: AGPL-3.0-only
//! Try it with: cargo run --locked -p tandem-research --example work_evidence
//! No accounts, devices, recorded events, models, or databases are accessed by the example.
use tandem_research::work_evidence::{Signal, Surface, WEIGHT_SCALE, project};

fn show(name: &str, signals: &[Signal]) {
    let r = project(0, 120_000, signals);
    let observed = r.observed_ms.values().sum::<u64>();
    let measured_unassigned = r.observed_ms.get(&None).copied().unwrap_or(0);
    let window = r.candidate_window_ms.values().sum::<u64>();
    let candidate_mass = r.candidate_mass.values().sum::<u64>() / WEIGHT_SCALE;
    println!(
        "{name}:\n  observed interaction: {observed} ms ({measured_unassigned} ms project-unassigned)"
    );
    println!(
        "  eligible context window: {window} ms; model-free hypothesis within it: {candidate_mass} ms"
    );
    println!(
        "  no admitted evidence: {} ms; machine context only: {} ms; withheld: {} ms",
        r.unknown_ms, r.agent_context_only_ms, r.withheld_ms
    );
    println!(
        "  separate machine elapsed time, overlaps permitted: {} ms\n",
        r.agent_elapsed_ms
    );
}

fn main() {
    println!("SYNTHETIC research demonstration. No official hours, no measurement of thinking.\n");
    let surface = Surface {
        device: 1,
        project: 2,
        epoch: 3,
    };
    let first = Signal::Action {
        surface,
        source: 11,
        at: 0,
    };
    let last = Signal::Action {
        surface,
        source: 11,
        at: 120_000,
    };
    show(
        "Same observations whether reading on paper or away",
        &[first, last],
    );
    show(
        "Same actions plus independent continuous review context",
        &[
            first,
            last,
            Signal::Support {
                surface,
                source: 12,
                start: 0,
                end: 120_000,
            },
        ],
    );
    show(
        "Duplicated agent intervals alongside observed human interaction",
        &[
            Signal::Agent {
                start: 10_000,
                end: 110_000,
            },
            Signal::Agent {
                start: 10_000,
                end: 110_000,
            },
            Signal::Observed {
                device: 1,
                project: Some(2),
                start: 0,
                end: 15_000,
            },
            Signal::Observed {
                device: 2,
                project: Some(9),
                start: 5_000,
                end: 10_000,
            },
        ],
    );
}

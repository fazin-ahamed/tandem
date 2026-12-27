// SPDX-License-Identifier: AGPL-3.0-only
//! A common-observation control independent of the study's recording simulators.
//! No input, prompt, tool call, file change, visible words or inferred presence.
use chrono::{DateTime, Utc};
use hindsight_core::{Event as H, EventKind, Source, attention, rollup};
use kairos_core::{
    credit::credit_v18,
    event::{Event as K, Kind},
};
use serde_json::json;
use tandem_engine::{Policy, Span, compute};
use tandem_events::Event;
use uuid::Uuid;

type Edge = (i64, u8, u8, bool); // UTC second offset, project, session (one run each), completed

fn main() {
    let start = "2026-12-27T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
    let end = start + chrono::Duration::hours(1);
    let window = Span::new(start.timestamp_millis(), end.timestamp_millis());
    let a = (180, 1, 1, false);
    let b = (2460, 1, 1, true);
    let c = (280, 2, 2, false);
    let d = (2360, 2, 2, true);
    let cases: &[(&str, &[Edge])] = &[
        ("empty", &[]),
        ("short", &[a, (195, 1, 1, true)]),
        ("quiet_38min", &[a, b]),
        ("nested_different_projects", &[a, c, d, b]),
        ("start_only", &[a]),
        ("end_only", &[b]),
        ("different_sessions", &[a, (2460, 1, 2, true)]),
        ("different_projects", &[a, (2460, 2, 1, true)]),
        (
            "nested_same_project",
            &[a, (280, 1, 2, false), (2360, 1, 2, true), b],
        ),
    ];
    for &(name, edges) in cases {
        let (mut tandem, mut kairos, mut hindsight) = (Vec::new(), Vec::new(), Vec::new());
        for (i, &(second, project, run, done)) in edges.iter().enumerate() {
            let t = start + chrono::Duration::seconds(second);
            let p = Some(format!("p{project}"));
            let s = format!("s{run}");
            let mut he = H::new(
                t,
                Source::ClaudeCode,
                if done {
                    EventKind::AgentRunFinished
                } else {
                    EventKind::AgentRunStarted
                },
            )
            .with_project(p.clone());
            he.meta.session_hash = Some(s.clone());
            if done {
                he.meta.reply_len = Some(0);
            }
            hindsight.push(he);
            let mut ke = K::new(
                t.timestamp() as f64,
                p,
                if done {
                    Kind::ReplyDone {
                        session: s.clone(),
                        reply_words: 0,
                        tools: 0,
                        files_changed: 0,
                        model: None,
                    }
                } else {
                    Kind::AgentStart { session: s.clone() }
                },
            );
            ke.harness = Some("claude-code".into());
            kairos.push(ke);
            let (kind, payload) = if done {
                (
                    "agent.run.end",
                    json!({"status":"completed","visible_words":0}),
                )
            } else {
                ("agent.run.start", json!({"harness":"claude"}))
            };
            tandem.push(Event::parse(&json!({
                "schema_version":1,"event_id":Uuid::from_u128(100+i as u128),
                "device_id":Uuid::from_u128(1),"boot_id":Uuid::from_u128(2),
                "source_id":"claude","source_version":"synthetic","sequence":i+1,
                "event_type":kind,"actor":"agent","actor_basis":"observed_interaction",
                "project_basis":"local_root","project_id":Uuid::from_u128(10+u128::from(project)),
                "occurred_at_ms":t.timestamp_millis(),"root_task_id":s,"run_id":s,"payload":payload
            })).unwrap());
        }
        assert_eq!(
            [tandem.len(), kairos.len(), hindsight.len()],
            [edges.len(); 3]
        );
        let ledger = compute(&tandem, &Policy::strict_v5(), end.timestamp_millis());
        let totals = ledger.totals(None, window);
        let union_ms: i64 = tandem_engine::span::union(
            ledger
                .agent_wall
                .values()
                .flatten()
                .filter_map(|s| s.clip(window)),
        )
        .iter()
        .map(|s| s.len())
        .sum();
        if name == "nested_different_projects" {
            assert_eq!((union_ms, totals.agent_wall_ms), (2280000, 4360000));
        }
        assert_eq!(totals.credit_ms, 0, "{name} supplied no human action");
        let cfg = attention::AttentionConfig::default();
        let day = rollup::compute(&hindsight, &cfg, start, end, end, "2026-12-27");
        let effort: i64 = attention::credit(&hindsight, &cfg, end)
            .iter()
            .map(|c| {
                (c.end.min(end) - c.start.max(start))
                    .num_milliseconds()
                    .max(0)
            })
            .sum();
        let credit: f64 = credit_v18(&kairos, &[])
            .iter()
            .map(|c| {
                (c.end.min(end.timestamp() as f64) - c.start.max(start.timestamp() as f64)).max(0.0)
            })
            .sum();
        println!(
            "{}",
            json!({"case":name,"edges":edges,"tandem_human_ms":totals.credit_ms,
            "tandem_project_sum_ms":totals.agent_wall_ms,"tandem_agent_union_ms":union_ms,"kairos_credit_ms":(credit*1000.0).round() as i64,
            "hindsight_effort_ms":effort,"hindsight_agent_seconds":day.agent_seconds})
        );
    }
}

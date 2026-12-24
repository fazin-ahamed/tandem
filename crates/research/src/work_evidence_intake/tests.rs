// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::work_evidence::{WEIGHT_SCALE, project};
use serde_json::{Value, json};
use uuid::Uuid;

const A: Surface = Surface {
    device: 1,
    project: 7,
    epoch: 42,
};

struct Row {
    e: Event,
    at: Ms,
    family: Id,
    epoch: Option<Id>,
}
impl Row {
    fn frame(&self) -> Frame<'_> {
        Frame {
            event: &self.e,
            at: self.at,
            family: self.family,
            foreground_epoch: self.epoch,
        }
    }
    fn patch(mut self, change: impl FnOnce(&mut tandem_events::Envelope)) -> Self {
        change(&mut self.e.envelope);
        self.e = Event::check(self.e.envelope).unwrap();
        self
    }
    fn fam(mut self, family: Id) -> Self {
        self.family = family;
        self
    }
    fn unmapped(mut self) -> Self {
        self.epoch = None;
        self
    }
    fn device(self, d: Id) -> Self {
        self.patch(|e| e.device_id = Uuid::from_u128(d.into()))
    }
    fn project(self, p: Id) -> Self {
        self.patch(|e| e.project_id = Some(Uuid::from_u128(p.into())))
    }
    fn inferred(self) -> Self {
        self.patch(|e| e.actor_basis = ActorBasis::InferredCorrelation)
    }
}

fn row(kind: &str, at: Ms, payload: Value) -> Row {
    let e = Event::check(
        serde_json::from_value(json!({
            "schema_version":1,"event_id":Uuid::from_u128(100+u128::from(at)),
            "device_id":Uuid::from_u128(1),"boot_id":Uuid::from_u128(8),
            "session_id":"shell-a","source_id":"fixture.direction","source_version":"1","sequence":at,"event_type":kind,
            "actor":"human","actor_basis":"observed_interaction","project_id":Uuid::from_u128(7),
            "project_basis":"explicit_mapping","occurred_at_ms":at,
            "duration_ms":(kind=="human.activity.span").then_some(1000),"payload":payload
        }))
        .unwrap(),
    )
    .unwrap();
    Row {
        e,
        at,
        family: 11,
        epoch: Some(42),
    }
}
fn decision(at: Ms, kind: &str) -> Row {
    row("human.intervention", at, json!({"kind":kind}))
}
fn launch(at: Ms) -> Row {
    row("terminal.run.start", at, json!({"operation_id":"alpha"}))
}
fn end(at: Ms, category: &str, status: &str) -> Row {
    row(
        "terminal.run.end",
        at,
        json!({"operation_id":"alpha","status":status,"category":category}),
    )
}
fn focus(at: Ms, p: Id, yes: bool) -> Row {
    row(
        "focus.sample",
        at,
        json!({"surface":"editor","focused":yes}),
    )
    .project(p)
}
fn presence(at: Ms, s: &str) -> Row {
    row("presence.change", at, json!({"state":s})).fam(6)
}
fn norm(rows: &[Row], cutoff: Ms) -> Result<Intake, Reject> {
    normalize(&rows.iter().map(Row::frame).collect::<Vec<_>>(), cutoff)
}
fn supported(mut signals: Vec<Signal>, surface: Surface, source: Id) -> u64 {
    signals.push(Signal::Support {
        surface,
        source,
        start: 0,
        end: 120_000,
    });
    project(0, 120_000, &signals)
        .candidate_mass
        .values()
        .sum::<u64>()
        / WEIGHT_SCALE
}

#[test]
fn actual_wire_decision_and_retroactive_verification_are_points_not_durations() {
    for result in ["ok", "error", "interrupted", "unknown"] {
        let rows = [
            decision(0, "redirect"),
            launch(50_000),
            end(110_000, "test", result).unmapped(),
        ];
        let before = norm(&rows, 109_999).unwrap();
        assert_eq!(
            before.points.iter().map(|p| p.act).collect::<Vec<_>>(),
            [Act::Direction]
        );
        let done = norm(&rows, 120_000).unwrap();
        assert_eq!(
            done.points
                .into_iter()
                .map(|p| (p.at, p.act))
                .collect::<Vec<_>>(),
            [(0, Act::Direction), (50_000, Act::StartedCheck)]
        );
        let r = project(0, 120_000, &done.signals);
        assert_eq!(r.unknown_ms, 120_000);
        assert!(r.observed_ms.is_empty() && r.candidate_mass.is_empty());
        assert_eq!(supported(done.signals, A, 99), 50_000);
    }
}

#[test]
fn direct_launch_only_when_unique_operation_family_project_and_attribution_agree() {
    let wrong = vec![
        vec![end(9, "test", "ok")],
        vec![launch(10), end(9, "test", "ok")],
        vec![launch(0).inferred(), end(9, "test", "ok")],
        vec![launch(0).unmapped(), end(9, "test", "ok")],
        vec![launch(0), end(9, "other", "ok")],
        vec![launch(0), end(9, "test", "ok").project(8)],
        vec![launch(0), end(9, "test", "ok").device(2)],
        vec![launch(0), end(9, "test", "ok").fam(12)],
        vec![
            launch(0),
            end(9, "test", "ok").patch(|e| e.session_id = tandem_events::Opaque::new("shell-b")),
        ],
        vec![
            launch(0).patch(|e| e.session_id = None),
            end(9, "test", "ok").patch(|e| e.session_id = None),
        ],
        vec![
            launch(0),
            end(9, "test", "ok").patch(|e| e.run_id = tandem_events::Opaque::new("other-run")),
        ],
        vec![
            launch(0),
            end(9, "test", "ok").patch(|e| e.project_basis = ProjectBasis::Inferred),
        ],
        vec![
            launch(0),
            end(9, "test", "ok").patch(|e| {
                e.actor = Actor::Agent;
                e.actor_basis = ActorBasis::NativeAgentEvent;
            }),
        ],
        vec![launch(0), launch(1), end(9, "test", "ok")],
        vec![launch(0), end(9, "build", "ok"), end(9, "test", "error")],
        vec![launch(0), end(9, "test", "ok"), end(11, "test", "ok")],
        vec![
            launch(0),
            row(
                "test.result",
                9,
                json!({"outcome":"pass","operation_id":"alpha"}),
            ),
        ],
    ];
    for rows in wrong {
        assert!(norm(&rows, 120_000).unwrap().points.is_empty());
    }
    let rows = [
        end(9, "lint", "error"),
        launch(0),
        launch(0),
        end(9, "lint", "error"),
    ];
    assert_eq!(norm(&rows, 9).unwrap().points.len(), 1);
}

#[test]
fn accessible_semantic_actions_are_equivalent_and_playback_is_not_work_evidence() {
    let mut answers = vec![];
    for source in ["fixture.keyboard", "fixture.voice", "fixture.switch"] {
        let rows = [decision(0, "plan_change"), decision(120_000, "review")]
            .map(|r| r.patch(|e| e.source_id = tandem_events::Slug::new(source).unwrap()));
        let r = norm(&rows, 120_000).unwrap();
        assert!(r.points.contains(&Point {
            surface: A,
            at: 120_000,
            act: Act::RequestedReview
        }));
        assert_eq!(project(0, 120_000, &r.signals).unknown_ms, 120_000);
        answers.push(r);
    }
    assert!(answers.windows(2).all(|w| w[0] == w[1]));
    let passive = [
        row(
            "human.activity.span",
            5,
            json!({"surface":"editor","activity":"read"}),
        ),
        row(
            "preview.activity",
            10,
            json!({"surface":"preview","interaction":"view"}),
        ),
        focus(20, 7, true),
        decision(30, "approve"),
        decision(40, "reject"),
        row("build.result", 50, json!({"outcome":"fail"})),
        decision(60, "review").inferred(),
    ];
    let r = norm(&passive, 120_000).unwrap();
    assert!(r.points.is_empty());
    assert_eq!(project(0, 120_000, &r.signals).unknown_ms, 120_000);
}

#[test]
fn foreground_is_a_negative_constraint_not_an_anchor_or_independent_support() {
    for (middle, expected) in [
        (focus(80_000, 8, true), 0),
        (focus(80_000, 7, false), 0),
        (focus(80_000, 8, false), 60_000),
        (focus(80_000, 7, true), 60_000),
        (decision(80_000, "interrupt"), 0),
        (decision(80_000, "approve").project(8), 0),
        (decision(80_000, "review").unmapped(), 0),
        (focus(80_000, 8, true).device(2), 60_000),
    ] {
        let rows = [decision(0, "redirect"), middle, decision(120_000, "review")];
        let r = norm(&rows, 120_000).unwrap();
        assert_eq!(project(0, 120_000, &r.signals).unknown_ms, 120_000);
        assert_eq!(supported(r.signals, A, 99), expected);
    }
    // A simultaneous contradictory binding must not export either as a project-specific receipt.
    let rows = [decision(7, "redirect"), decision(7, "review").project(8)];
    assert!(norm(&rows, 10).unwrap().points.is_empty());
}

#[test]
fn explicit_stop_is_local_and_unknown_coverage_is_not_absence() {
    let rows = [
        presence(10, "lock"),
        presence(15, "suspend"),
        decision(20, "review"),
        decision(20, "redirect").device(2),
        presence(30, "unlock"),
        decision(35, "review"),
        presence(40, "resume"),
        decision(45, "review"),
    ];
    let r = norm(&rows, 60).unwrap();
    assert_eq!(r.device_stop_points, BTreeSet::from([(1, 10), (1, 15)]));
    let pts = r
        .points
        .iter()
        .map(|p| (p.surface.device, p.at))
        .collect::<Vec<_>>();
    assert_eq!(pts, [(2, 20), (1, 45)]);
    assert_eq!(project(0, 60, &r.signals).unknown_ms, 60);
    let silent = norm(&[presence(10, "idle"), presence(40, "active")], 60).unwrap();
    assert!(silent.device_stop_points.is_empty());
    assert_eq!(project(0, 60, &silent.signals), project(0, 60, &[]));
    let open = norm(
        &[
            presence(10, "lock"),
            presence(30, "unlock").fam(5),
            decision(60, "review"),
        ],
        60,
    )
    .unwrap();
    assert!(
        open.points.is_empty(),
        "unmatched same-family unlock; even the cutoff point is uncertain"
    );
    let ambiguous = norm(
        &[
            presence(10, "lock"),
            presence(10, "unlock"),
            decision(20, "review"),
        ],
        20,
    )
    .unwrap();
    assert!(ambiguous.points.is_empty());
}

#[test]
fn missing_subsource_does_not_erase_a_different_sources_observation() {
    let rows = [
        decision(0, "plan_change"),
        decision(120_000, "review"),
        row(
            "source.health",
            70_000,
            json!({"gap_ms":25,"code":"queue-trimmed"}),
        )
        .fam(99),
    ];
    let r = norm(&rows, 120_000).unwrap();
    assert!(r.device_stop_points.is_empty());
    assert_eq!(r.points.len(), 2);
    assert_eq!(supported(r.signals.clone(), A, 99), 0);
    assert_eq!(supported(r.signals, A, 100), 60_000);
}

#[test]
fn refuse_real_rows_opt_out_and_cross_boot_clock_guessing() {
    assert_eq!(
        norm(
            &[decision(0, "review")
                .patch(|e| e.source_id = tandem_events::Slug::new("vscode").unwrap())],
            1
        ),
        Err(Reject::NotSynthetic)
    );
    assert_eq!(
        norm(&[presence(0, "pause")], 1),
        Err(Reject::NeedsPrivacySplit)
    );
    assert_eq!(
        norm(&[presence(0, "unpause")], 1),
        Err(Reject::NeedsPrivacySplit)
    );
    assert_eq!(
        norm(
            &[
                launch(0),
                end(1, "test", "ok").patch(|e| e.boot_id = Uuid::from_u128(9))
            ],
            1
        ),
        Err(Reject::MixedBoots)
    );
    assert_eq!(
        norm(
            &[decision(0, "review").patch(|e| e.device_id = Uuid::from_u128(u128::MAX))],
            1
        ),
        Err(Reject::NonLocalId)
    );
}

fn in_epoch(mut r: Row, epoch: Id) -> Row {
    r.epoch = Some(epoch);
    r
}
fn unknown_report(r: Row) -> Row {
    r.patch(|e| {
        e.actor = Actor::Unknown;
        e.actor_basis = ActorBasis::Unknown;
    })
}
fn native_agent(r: Row) -> Row {
    r.patch(|e| {
        e.actor = Actor::Agent;
        e.actor_basis = ActorBasis::NativeAgentEvent;
    })
}
fn switch_input(r: Row) -> Row {
    r.device(2)
        .patch(|e| e.source_id = tandem_events::Slug::new("fixture.switch").unwrap())
}
fn asserted_points(rows: &[Row], cutoff: Ms) -> BTreeSet<(Id, Ms, Act)> {
    let r = norm(rows, cutoff).unwrap();
    let partition = project(0, cutoff, &r.signals);
    assert_eq!(partition.unknown_ms, u64::from(cutoff));
    assert!(partition.observed_ms.is_empty() && partition.candidate_mass.is_empty());
    assert!(partition.candidate_window_ms.is_empty());
    r.points
        .iter()
        .map(|p| (p.surface.device, p.at, p.act))
        .collect()
}

#[test]
fn terminal_witness_handoff_same_opaque_key_is_not_an_independent_human_check_witness() {
    // Same device, family, session, operation and project on the two raw endpoints. The old
    // terminal closed; the test end was reported by the replacement terminal in another epoch.
    // The lost start might have been from an agent. The end alone cannot type the earlier launch.
    let mut rows = vec![
        launch(10),
        focus(20, 7, false),
        in_epoch(focus(25, 8, true), 43),
        native_agent(launch(30))
            .patch(|e| e.session_id = tandem_events::Opaque::new("known-agent-shell")),
        in_epoch(focus(42, 7, true), 44),
        in_epoch(unknown_report(end(80, "test", "error")), 44),
        native_agent(end(83, "build", "ok"))
            .patch(|e| e.session_id = tandem_events::Opaque::new("known-agent-shell")),
        // A separate, genuinely witnessed switch-input review and check use the same short key.
        switch_input(decision(45, "review")),
        switch_input(launch(50)),
        switch_input(unknown_report(end(85, "lint", "error"))).unmapped(),
    ];
    let gold = BTreeSet::from([(2, 45, Act::RequestedReview), (2, 50, Act::StartedCheck)]);
    assert_eq!(
        asserted_points(&rows, 49),
        BTreeSet::from([(2, 45, Act::RequestedReview)])
    );
    assert_eq!(asserted_points(&rows, 100), gold);
    rows.reverse();
    assert_eq!(asserted_points(&rows, 100), gold);
}

#[test]
fn terminal_witness_later_unmapped_end_does_not_restore_a_broken_binding() {
    for (label, boundary) in [
        ("left", vec![focus(20, 7, false)]),
        ("switched project", vec![in_epoch(focus(20, 8, true), 43)]),
        ("switched terminal", vec![in_epoch(focus(20, 7, true), 43)]),
        (
            "remap",
            vec![row(
                "project.mapping",
                20,
                json!({"mapping_version":2, "action":"bind"}),
            )],
        ),
        (
            "lock and resume",
            vec![presence(20, "lock"), presence(30, "unlock")],
        ),
        (
            "conflicting end-time focus",
            vec![in_epoch(focus(80, 8, true), 43)],
        ),
    ] {
        let mut rows = vec![launch(10)];
        rows.extend(boundary);
        rows.push(unknown_report(end(80, "test", "ok")).unmapped());
        assert!(asserted_points(&rows, 100).is_empty(), "{label}");
    }
    // A different device's handoff and an irrelevant blur do NOT destroy the witnessed pairing.
    let rows = [
        launch(10),
        in_epoch(focus(20, 8, true).device(2), 5),
        focus(30, 8, false),
        focus(40, 7, true),
        unknown_report(end(80, "test", "error")).unmapped(),
    ];
    assert_eq!(
        asserted_points(&rows, 100),
        BTreeSet::from([(1, 10, Act::StartedCheck)])
    );
}

#[test]
fn terminal_witness_evidence_epoch_disagreement_and_unordered_equal_clock_endpoints_abstain() {
    for rows in [
        vec![
            launch(10),
            in_epoch(unknown_report(end(80, "lint", "error")), 43),
        ],
        vec![
            launch(10),
            unknown_report(end(10, "test", "ok")).patch(|e| {
                e.event_id = Uuid::from_u128(888);
                e.sequence = 1; // The end actually precedes the launch in the same envelope stream.
            }),
        ],
    ] {
        assert!(asserted_points(&rows, 100).is_empty());
    }
}

#[test]
fn terminal_witness_different_records_at_one_instant_are_not_identical_retransmissions() {
    let distinct = |r: Row| {
        r.patch(|e| {
            e.event_id = Uuid::from_u128(888);
            e.sequence += 1;
        })
    };
    for rows in [
        vec![
            launch(10),
            distinct(launch(10)),
            unknown_report(end(80, "test", "ok")),
        ],
        vec![
            launch(10),
            unknown_report(end(80, "test", "ok")),
            distinct(unknown_report(end(80, "test", "ok"))),
        ],
    ] {
        assert!(asserted_points(&rows, 100).is_empty());
    }
    // Actual replay of the very same envelopes remains idempotent.
    let duplicate = [
        launch(10),
        launch(10),
        unknown_report(end(80, "test", "ok")),
        unknown_report(end(80, "test", "ok")),
    ];
    assert_eq!(
        asserted_points(&duplicate, 100),
        BTreeSet::from([(1, 10, Act::StartedCheck)])
    );
}

#[test]
fn terminal_witness_known_data_loss_parent_disagreement_and_event_id_alias() {
    let gap = || row("source.health", 40, json!({"gap_ms":5,"code":"trimmed"}));
    for rows in [
        vec![launch(10), gap(), unknown_report(end(80, "test", "ok"))],
        vec![
            launch(10),
            end(80, "test", "ok")
                .patch(|e| e.parent_run_id = tandem_events::Opaque::new("other-parent")),
        ],
        vec![
            launch(10),
            end(80, "test", "ok").patch(|e| e.event_id = Uuid::from_u128(110)),
        ],
    ] {
        assert!(asserted_points(&rows, 100).is_empty());
    }
    let direct = decision(15, "review");
    let rows = [
        launch(10),
        direct,
        gap().fam(13),
        unknown_report(end(80, "test", "ok")),
    ];
    assert_eq!(
        asserted_points(&rows, 100),
        BTreeSet::from([(1, 10, Act::StartedCheck), (1, 15, Act::RequestedReview)])
    );
    // Same-family data loss does not erase what was directly seen; it only defeats the composite.
    let rows = [
        launch(10),
        decision(15, "review"),
        gap(),
        unknown_report(end(80, "test", "ok")),
    ];
    assert_eq!(
        asserted_points(&rows, 100),
        BTreeSet::from([(1, 15, Act::RequestedReview)])
    );
}

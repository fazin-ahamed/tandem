// SPDX-License-Identifier: AGPL-3.0-only
//! Evidence graph (PRD §4.1, §4.2): what may be linked, what must stay apart, and what the graph is
//! allowed to say when the evidence is thin. Acceptance tests M19, M20, M21, M27, M34.

mod common;

use common::{Ev, H, M, S, T0, opaque, project, shuffled, trace};
use proptest::prelude::*;
use serde_json::json;
use std::collections::BTreeMap;
use tandem_features::graph::{DEFAULT_HORIZON_MS, MAX_GROUP_LINKS};
use tandem_features::{
    EdgeBasis, EdgeModel, Graph, GraphOptions, NodeKind, NodeRef, Objective, ObjectiveGap,
    ObjectiveId, Observation, SourceGroup, Trace, Uuid, Veto, build_graph, build_graph_online,
};

fn options() -> GraphOptions {
    GraphOptions::default()
}

fn graph(list: &[Ev]) -> Graph {
    build_graph(&trace(list), &options(), None)
}

/// Event ids come straight from the fixture sequence.
fn id(seq: u64) -> Uuid {
    Uuid::from_u128(1_000 + u128::from(seq))
}

fn objective(graph: &Graph, seq: u64) -> &Objective {
    graph
        .objective_of(id(seq))
        .expect("every event sits in exactly one objective")
}

fn sizes(graph: &Graph) -> Vec<usize> {
    graph
        .objectives
        .iter()
        .map(|objective| objective.events.len())
        .collect()
}

fn vetoes(graph: &Graph) -> Vec<Veto> {
    graph.rejected.iter().map(|(_, _, veto)| *veto).collect()
}

fn soft_degree(graph: &Graph, event: Uuid) -> usize {
    graph
        .edges
        .iter()
        .filter(|edge| !edge.hard && (edge.from == event || edge.to == event))
        .count()
}

/// One run reported by the harness: the native id is enough, and no timing claim is needed.
#[test]
fn a_native_run_id_binds_the_events_of_that_run() {
    let list = [
        Ev::new(1, T0, "agent.run.start").run("run-1"),
        Ev::new(2, T0 + 5 * S, "agent.tool.start").run("run-1"),
        Ev::new(3, T0 + 10 * S, "agent.tool.end").run("run-1"),
        Ev::new(4, T0 + 20 * S, "agent.run.end").run("run-1"),
    ];
    let out = graph(&list);
    let one = objective(&out, 1);
    assert_eq!(one.events.len(), 4, "one run id, one objective");
    assert_eq!(one.basis, Some(EdgeBasis::NativeRunId));
    assert!(one.natively_linked());
    assert!(one.hard_links > 0);
    assert!(one.score_ppm >= options().model.threshold_ppm);
    assert!(!one.gaps.contains(&ObjectiveGap::NoNativeId));
    assert!(out.edges.iter().all(|edge| edge.hard), "{:?}", out.edges);
    assert_eq!(out.linked(), 1);
    assert_eq!(out.isolated(), 0);
    // Nothing here was measured on a resource, so the objective says so instead of guessing.
    assert!(one.resources.is_empty());
    assert!(one.gaps.contains(&ObjectiveGap::NoResource));
}

/// M19: two requests in one conversation are two objectives, and the split is on the record.
#[test]
fn one_conversation_with_two_requests_stays_two_objectives() {
    let list = [
        Ev::new(1, T0, "human.prompt.submit")
            .session("sess-1")
            .task("task-a"),
        Ev::new(2, T0 + 10 * S, "human.prompt.submit")
            .session("sess-1")
            .task("task-b"),
        Ev::new(3, T0 + 20 * S, "artifact.change")
            .session("sess-1")
            .task("task-b")
            .field("resource", json!("res-b")),
    ];
    let out = graph(&list);
    assert_eq!(
        sizes(&out),
        vec![1, 2],
        "the second request keeps its artifact"
    );
    assert_eq!(objective(&out, 1).tasks.len(), 1);
    assert_eq!(objective(&out, 2).events, vec![id(2), id(3)]);
    assert_ne!(
        objective(&out, 1).id,
        objective(&out, 2).id,
        "a split is a different objective"
    );
    assert!(
        out.objectives
            .iter()
            .all(|objective| objective.tasks.len() <= 1),
        "one objective never holds two native tasks"
    );
    // The conversation id is the strongest evidence there is here, and it still does not win.
    assert!(out.edges.iter().any(|edge| edge.hard));
    assert_eq!(
        vetoes(&out),
        vec![Veto::TaskMismatch, Veto::TaskMismatch],
        "the same-session joins are refused and recorded"
    );
}

/// M20: one request across two conversations is one objective, joined on the native task id.
#[test]
fn two_conversations_about_one_request_join() {
    let list = [
        Ev::new(1, T0, "human.prompt.submit")
            .session("sess-1")
            .task("task-x"),
        Ev::new(2, T0 + 10 * S, "artifact.change")
            .session("sess-2")
            .task("task-x")
            .field("resource", json!("res-x")),
        Ev::new(3, T0 + 20 * S, "test.result")
            .session("sess-3")
            .task("task-x")
            .field("target", json!("chk-x")),
    ];
    let out = graph(&list);
    assert_eq!(
        sizes(&out),
        vec![3],
        "the task id outvotes three conversations"
    );
    let one = objective(&out, 1);
    assert_eq!(one.basis, Some(EdgeBasis::RecentObjective));
    assert_eq!(one.events, vec![id(1), id(2), id(3)]);
    assert_eq!(one.tasks, vec![opaque("task-x")]);
    // Soft evidence is honest about what it is: no native run id was reported.
    assert!(!one.natively_linked());
    assert!(one.gaps.contains(&ObjectiveGap::NoNativeId));
    assert!(one.gaps.contains(&ObjectiveGap::ProjectInferred));
}

/// M21: two unrelated objectives running at once in one repo do not chain through the project.
#[test]
fn concurrent_objectives_in_one_project_do_not_chain() {
    let list = [
        Ev::new(1, T0, "artifact.change")
            .task("task-a")
            .field("resource", json!("res-a")),
        // Interleaved on the clock, in one repo, with no id that reaches across the two.
        Ev::new(3, T0 + 10 * S, "artifact.change")
            .task("task-b")
            .field("resource", json!("res-b")),
        Ev::new(2, T0 + 20 * S, "test.result")
            .task("task-a")
            .field("target", json!("chk-a")),
        Ev::new(4, T0 + 30 * S, "test.result")
            .task("task-b")
            .field("target", json!("chk-b")),
        // A hub event on one of the same files: real evidence, and it joins the task it touches.
        Ev::new(5, T0 + 40 * S, "artifact.change").field("resource", json!("res-a")),
    ];
    let out = graph(&list);
    assert_eq!(sizes(&out), vec![3, 2], "{:?}", out.edges);
    assert_eq!(
        objective(&out, 1).events,
        vec![id(1), id(2), id(5)],
        "the task id pairs its own events and the file pulls the hub in"
    );
    assert_eq!(objective(&out, 3).events, vec![id(3), id(4)]);
    assert!(
        out.objectives
            .iter()
            .all(|objective| objective.tasks.len() <= 1),
        "two concurrent tasks never become one objective"
    );
    assert!(
        out.objectives
            .iter()
            .all(|objective| !(objective.events.contains(&id(1))
                && objective.events.contains(&id(3)))),
        "the hub chained two unrelated objectives"
    );
    // Project proximity was offered between the two and refused, not silently ignored.
    let crossed = out
        .edges
        .iter()
        .filter(|edge| edge.basis == EdgeBasis::SameProject)
        .count();
    assert!(crossed > 0, "the weak candidates are still reported");
    assert!(
        out.edges
            .iter()
            .filter(|edge| edge.basis == EdgeBasis::SameProject)
            .all(|edge| edge.score_ppm < options().model.threshold_ppm),
        "a project id alone would be enough"
    );
}

/// M34: the graph is a function of the evidence, never of the order it arrived in.
#[test]
fn shuffled_input_builds_the_identical_graph() {
    let list = [
        Ev::new(1, T0, "human.prompt.submit")
            .session("sess-1")
            .task("task-a"),
        Ev::new(2, T0 + 4 * S, "agent.run.start")
            .run("run-1")
            .task("task-a"),
        Ev::new(3, T0 + 8 * S, "agent.tool.start").run("run-1"),
        Ev::new(4, T0 + 12 * S, "artifact.change")
            .run("run-1")
            .field("resource", json!("res-1")),
        Ev::new(5, T0 + 20 * S, "agent.tool.end").run("run-1"),
        Ev::new(6, T0 + 26 * S, "test.result")
            .task("task-a")
            .field("target", json!("chk-1")),
        Ev::new(7, T0 + 40 * S, "human.prompt.submit")
            .session("sess-2")
            .task("task-b"),
        Ev::new(8, T0 + 55 * S, "artifact.change")
            .task("task-b")
            .field("resource", json!("res-2")),
        Ev::new(9, T0 + 70 * S, "presence.change").field("state", json!("idle")),
        Ev::new(10, T0 + 80 * S, "editor.heartbeat"),
    ];
    let base = trace(&list);
    let reference = build_graph(&base, &options(), None);
    for seed in 0..8u64 {
        let events = shuffled(
            base.observations
                .iter()
                .map(|observation| observation.event_id)
                .collect::<Vec<Uuid>>(),
            seed,
        );
        let by_id: BTreeMap<Uuid, Observation> = base
            .observations
            .iter()
            .map(|observation| (observation.event_id, observation.clone()))
            .collect();
        let shuffled = Trace::from(
            events
                .iter()
                .filter_map(|event| by_id.get(event))
                .cloned()
                .collect(),
        );
        let out = build_graph(&shuffled, &options(), None);
        assert_eq!(out.digest(), reference.digest(), "seed {seed}");
        assert_eq!(
            out.objectives
                .iter()
                .map(|objective| (objective.id.clone(), objective.events.clone()))
                .collect::<Vec<_>>(),
            reference
                .objectives
                .iter()
                .map(|objective| (objective.id.clone(), objective.events.clone()))
                .collect::<Vec<_>>(),
            "seed {seed}"
        );
    }
    // Shuffling the events themselves, before the trace is built, changes nothing either.
    let events = common::events(&shuffled(list.to_vec(), 99));
    let out = build_graph(&Trace::new(&events), &options(), None);
    assert_eq!(out.digest(), reference.digest());
}

/// M27: evidence that was never reported is a flag on the objective, not a claim against it.
#[test]
fn missing_evidence_is_a_flag_and_not_a_negative_label() {
    let list = [
        Ev::new(1, T0, "human.prompt.submit"),
        Ev::new(2, T0 + 10 * S, "editor.heartbeat"),
    ];
    let out = graph(&list);
    assert_eq!(sizes(&out), vec![1, 1], "nothing here links");
    for seq in [1u64, 2] {
        let one = objective(&out, seq);
        assert_eq!(one.basis, None, "an unlinked event claims no basis");
        assert_eq!(one.score_ppm, 0);
        assert_eq!(one.hard_links, 0);
        assert!(one.runs.is_empty() && one.resources.is_empty() && one.checks.is_empty());
        assert!(one.gaps.contains(&ObjectiveGap::Isolated));
        assert!(one.gaps.contains(&ObjectiveGap::NoNativeId));
        assert!(one.gaps.contains(&ObjectiveGap::NoResource));
        // The event is still in the graph: a gap never deletes the observation it explains.
        assert_eq!(one.events.len(), 1);
    }
    assert!(
        out.objectives
            .iter()
            .all(|objective| objective.gaps.windows(2).all(|w| w[0] < w[1]))
    );
}

#[test]
fn the_model_is_transparent_and_time_alone_cannot_link() {
    let model = EdgeModel::default();
    assert_eq!(model.version, 1);
    assert_eq!(model.threshold_ppm, 625);
    assert_eq!(
        model.weights.iter().map(|(basis, _)| *basis).count(),
        8,
        "every basis is priced"
    );
    for (basis, weight) in &model.weights {
        assert_eq!(&model.weight(*basis), weight);
    }
    // Nothing but the same project, however close, stays under the join threshold.
    assert_eq!(model.score(EdgeBasis::SameProject, 1_000, 1), 500);
    assert!(model.score(EdgeBasis::SameProject, 1_000, 3) < model.threshold_ppm);
    assert_eq!(model.score(EdgeBasis::RecentObjective, 1_000, 1), 645);
    assert_eq!(model.score(EdgeBasis::MatchingCheckTarget, 1_000, 1), 667);
    assert_eq!(model.score(EdgeBasis::SharedResource, 1_000, 1), 710);
    // A native id joins even a horizon away; a shared project never does, even simultaneous.
    assert!(model.score(EdgeBasis::NativeRunId, 0, 1) >= model.threshold_ppm);
    assert!(
        model.score(EdgeBasis::NativeRunId, 0, 1) > model.score(EdgeBasis::SameProject, 1_000, 3)
    );
    // Scoring is monotonic in weight, in proximity and in corroboration, and repeatable.
    let mut by_weight = model.weights.clone();
    by_weight.sort_by_key(|(_, weight)| std::cmp::Reverse(*weight));
    for pair in by_weight.windows(2) {
        assert!(
            model.score(pair[0].0, 1_000, 1) >= model.score(pair[1].0, 1_000, 1),
            "{:?} then {:?}",
            pair[0].0,
            pair[1].0
        );
    }
    assert!(
        model.score(EdgeBasis::SharedResource, 1_000, 1)
            > model.score(EdgeBasis::SharedResource, 100, 1)
    );
    assert!(
        model.score(EdgeBasis::SharedResource, 1_000, 2)
            > model.score(EdgeBasis::SharedResource, 1_000, 1)
    );
    assert_eq!(
        model.score(EdgeBasis::SharedResource, 640, 2),
        model.score(EdgeBasis::SharedResource, 640, 2)
    );
    assert_eq!(
        model.score(EdgeBasis::SameProject, 0, 1),
        401,
        "a horizon away is noise"
    );
}

#[test]
fn proximity_and_a_shared_project_never_join_on_their_own() {
    let list = [
        Ev::new(1, T0, "human.prompt.submit"),
        Ev::new(2, T0 + S, "human.prompt.submit"),
        Ev::new(3, T0 + 2 * S, "human.prompt.submit"),
    ];
    let out = graph(&list);
    assert!(!out.edges.is_empty(), "the candidates are still offered");
    assert!(
        out.edges
            .iter()
            .all(|edge| edge.basis == EdgeBasis::SameProject),
        "{:?}",
        out.edges
    );
    assert!(
        out.edges
            .iter()
            .all(|edge| edge.score_ppm < options().model.threshold_ppm)
    );
    assert_eq!(sizes(&out), vec![1, 1, 1], "timing alone links nothing");
    assert_eq!(out.linked(), 0);
    assert_eq!(out.isolated(), 3);
}

#[test]
fn the_horizon_bounds_a_hard_id_and_a_veto_still_beats_it() {
    assert_eq!(u64::try_from(24 * H).expect("positive"), DEFAULT_HORIZON_MS);
    let past = [
        Ev::new(1, T0, "agent.run.start").run("run-1"),
        Ev::new(2, T0 + 24 * H + S, "agent.run.end").run("run-1"),
    ];
    let out = graph(&past);
    assert!(
        out.edges.is_empty(),
        "beyond the horizon the id offers no edge"
    );
    assert_eq!(sizes(&out), vec![1, 1]);

    let at_the_edge = [
        Ev::new(1, T0, "agent.run.start").run("run-2"),
        Ev::new(2, T0 + 24 * H, "agent.run.end").run("run-2"),
    ];
    let out = graph(&at_the_edge);
    assert_eq!(out.edges.len(), 1);
    assert!(out.edges[0].hard);
    assert_eq!(out.edges[0].proximity_ppm, 0);
    // A native id reaches the clustering stage, and the day-long span still refuses the join.
    assert_eq!(
        sizes(&out),
        vec![1, 1],
        "a hard edge does not outrank a veto"
    );
    assert_eq!(vetoes(&out), vec![Veto::TemporalDiameter]);

    let within = [
        Ev::new(1, T0, "agent.run.start").run("run-3"),
        Ev::new(2, T0 + 5 * H, "agent.run.end").run("run-3"),
    ];
    let out = graph(&within);
    assert_eq!(
        sizes(&out),
        vec![2],
        "five hours is inside one objective's span"
    );
}

#[test]
fn the_degree_cap_keeps_the_best_soft_edges_per_event() {
    let list: Vec<Ev> = (0..12)
        .map(|i| {
            Ev::new(i + 1, T0 + i as i64 * S, "artifact.change")
                .project(Some(project(1)))
                .field("resource", json!("res-1"))
        })
        .collect();
    let tight = GraphOptions {
        max_degree: 2,
        ..Default::default()
    };
    let out = build_graph(&trace(&list), &tight, None);
    for observation in &trace(&list).observations {
        assert!(
            soft_degree(&out, observation.event_id) <= tight.max_degree,
            "{:?} exceeds the cap",
            soft_degree(&out, observation.event_id)
        );
    }
    assert!(out.edges.len() < 12 * 11 / 2, "the cap actually cut");
    assert!(!out.edges.is_empty());
    assert!(
        sizes(&out).iter().all(|size| *size <= 1 + tight.max_degree),
        "an event cannot hold a whole day of work behind a cap of two: {:?}",
        sizes(&out)
    );
    // With room to link, the same evidence is one objective: the cap split it, not the score.
    let loose = build_graph(
        &trace(&list),
        &GraphOptions {
            max_degree: 20,
            complete_link_from: 20,
            ..Default::default()
        },
        None,
    );
    assert_eq!(
        sizes(&loose),
        vec![12],
        "one shared file id is one objective"
    );
}

#[test]
fn candidates_come_from_an_index_and_not_from_all_pairs() {
    let list: Vec<Ev> = (0..40)
        .map(|i| Ev::new(i + 1, T0 + i as i64 * S, "human.prompt.submit").project(Some(project(1))))
        .collect();
    let wide = GraphOptions {
        max_degree: MAX_GROUP_LINKS * 8,
        ..Default::default()
    };
    let out = build_graph(&trace(&list), &wide, None);
    let all_pairs = 40 * 39 / 2;
    assert!(
        out.edges.len() <= 40 * MAX_GROUP_LINKS,
        "{} edges over 40 events",
        out.edges.len()
    );
    assert!(
        out.edges.len() < all_pairs,
        "an all-pairs scan would find {all_pairs}"
    );
    assert_eq!(out.objectives.len(), 40, "none of them joined");
}

#[test]
fn two_reports_from_one_origin_group_are_one_report() {
    let list = [
        Ev::new(1, T0, "human.prompt.submit")
            .source("vscode")
            .session("sess-1"),
        Ev::new(2, T0 + 5 * S, "human.prompt.submit")
            .source("cursor")
            .session("sess-1"),
        Ev::new(3, T0 + 10 * S, "human.prompt.submit")
            .source("wakatime")
            .session("sess-1"),
    ];
    let out = graph(&list);
    let model = EdgeModel::default();
    let same_origin = out
        .edges
        .iter()
        .find(|edge| edge.from == id(1) && edge.to == id(2))
        .expect("an edge");
    let other_origin = out
        .edges
        .iter()
        .find(|edge| edge.from == id(1) && edge.to == id(3))
        .expect("an edge");
    // Two editor extensions are one origin, so a second one adds no corroboration.
    assert_eq!(same_origin.groups, 1);
    assert_eq!(
        same_origin.score_ppm,
        model.score(EdgeBasis::SameProviderObject, same_origin.proximity_ppm, 1)
    );
    assert_eq!(other_origin.groups, 2);
    assert_eq!(
        other_origin.score_ppm,
        model.score(EdgeBasis::SameProviderObject, other_origin.proximity_ppm, 2)
    );
    assert!(other_origin.score_ppm > same_origin.score_ppm);
    assert_eq!(same_origin.basis, EdgeBasis::SameProviderObject);

    // The same holds for the object node: its report list is deduplicated by origin.
    let session = out
        .nodes
        .iter()
        .find(|node| node.id == NodeRef::Session(opaque("sess-1")))
        .expect("a session node");
    assert_eq!(session.observations, 3);
    assert_eq!(session.groups.len(), 2, "two origins, not three reports");
    assert!(session.groups.contains(&SourceGroup::EditorExtension));
    assert!(session.groups.contains(&SourceGroup::LocalDaemon));
}

#[test]
fn a_stated_mapping_joins_where_two_guessed_projects_refuse() {
    let stated = [
        Ev::new(1, T0, "artifact.change")
            .project(Some(project(1)))
            .mapped()
            .field("resource", json!("res-1")),
        Ev::new(2, T0 + 10 * S, "artifact.change")
            .project(Some(project(2)))
            .field("resource", json!("res-1")),
    ];
    let out = graph(&stated);
    assert_eq!(
        sizes(&out),
        vec![2],
        "a stated binding outranks a guessed project"
    );
    assert!(!vetoes(&out).contains(&Veto::ProjectMismatch));
    let one = objective(&out, 1);
    assert_eq!(
        one.project_id, None,
        "two projects is not one project claim"
    );
    assert!(one.gaps.contains(&ObjectiveGap::ProjectInferred));

    let guessed = [
        Ev::new(1, T0, "artifact.change")
            .project(Some(project(1)))
            .field("resource", json!("res-1")),
        Ev::new(2, T0 + 10 * S, "artifact.change")
            .project(Some(project(2)))
            .field("resource", json!("res-1")),
    ];
    let out = graph(&guessed);
    assert_eq!(
        sizes(&out),
        vec![1, 1],
        "two guessed projects stay two objectives"
    );
    assert_eq!(vetoes(&out), vec![Veto::ProjectMismatch]);

    // A mapping report itself joins only to another report of the same binding.
    let mappings = [
        Ev::new(1, T0, "project.mapping")
            .project(Some(project(7)))
            .mapped(),
        Ev::new(2, T0 + 5 * S, "project.mapping")
            .project(Some(project(7)))
            .mapped(),
        Ev::new(3, T0 + 10 * S, "artifact.change")
            .project(Some(project(7)))
            .mapped(),
    ];
    let out = graph(&mappings);
    assert_eq!(objective(&out, 1).events, vec![id(1), id(2)]);
    assert_eq!(objective(&out, 3).events, vec![id(3)]);
    assert_eq!(
        objective(&out, 1).basis,
        Some(EdgeBasis::ExplicitProjectMapping)
    );
}

#[test]
fn objective_ids_survive_until_the_membership_changes() {
    let base = [
        Ev::new(1, T0, "human.prompt.submit")
            .session("sess-1")
            .task("task-1"),
        Ev::new(2, T0 + 10 * S, "artifact.change")
            .task("task-1")
            .field("resource", json!("res-1")),
        Ev::new(3, T0 + 20 * S, "test.result")
            .task("task-1")
            .field("target", json!("chk-1")),
        Ev::new(4, T0 + 30 * S, "human.prompt.submit")
            .session("sess-2")
            .task("task-2"),
    ];
    let first = graph(&base);
    assert_eq!(first.revision, 0);
    assert_eq!(sizes(&first), vec![3, 1]);

    let same = build_graph(&trace(&base), &options(), Some(&first));
    assert_eq!(same.revision, 0, "the same members keep the same ids");
    assert_eq!(same.digest(), first.digest());
    assert_eq!(
        same.objectives
            .iter()
            .map(|objective| objective.id.clone())
            .collect::<Vec<_>>(),
        first
            .objectives
            .iter()
            .map(|objective| objective.id.clone())
            .collect::<Vec<_>>()
    );

    // One more event in the first group renames that group only, and the revision moves.
    let mut grown: Vec<Ev> = base.to_vec();
    grown.push(
        Ev::new(5, T0 + 40 * S, "artifact.change")
            .task("task-1")
            .field("resource", json!("res-2")),
    );
    let grown = build_graph(&trace(&grown), &options(), Some(&first));
    assert_eq!(grown.revision, 1);
    assert_eq!(sizes(&grown), vec![4, 1]);
    assert_eq!(
        grown.objectives[1].id, first.objectives[1].id,
        "the untouched objective keeps its id"
    );
    assert_ne!(grown.objectives[0].id, first.objectives[0].id);

    // The id is the member set: any merge or split necessarily renames it.
    assert_eq!(
        ObjectiveId::of(&[id(1), id(2)]),
        ObjectiveId::of(&[id(2), id(1)])
    );
    assert_ne!(ObjectiveId::of(&[id(1), id(2)]), ObjectiveId::of(&[id(1)]));
    assert!(ObjectiveId::of(&[id(1)]).as_str().starts_with("obj-"));
}

#[test]
fn a_growing_objective_only_accepts_an_edge_that_stands_on_its_own() {
    let list = [
        Ev::new(1, T0, "artifact.change").field("resource", json!("res-a")),
        Ev::new(2, T0 + 5 * S, "artifact.change").field("resource", json!("res-a")),
        Ev::new(3, T0 + 10 * S, "artifact.change").field("resource", json!("res-a")),
    ];
    let strict = GraphOptions {
        complete_link_from: 1,
        strong_edge_ppm: 900,
        ..Default::default()
    };
    let out = build_graph(&trace(&list), &strict, None);
    assert_eq!(sizes(&out), vec![2, 1], "{:?}", vetoes(&out));
    assert_eq!(
        vetoes(&out),
        vec![Veto::CompleteLink, Veto::CompleteLink],
        "both joins into the grown cluster are refused"
    );
    assert!(objective(&out, 3).gaps.contains(&ObjectiveGap::Isolated));

    // A native id does stand on its own, so the same shape joins.
    let native = [
        Ev::new(1, T0, "artifact.change").field("resource", json!("res-a")),
        Ev::new(2, T0 + 5 * S, "artifact.change").field("resource", json!("res-a")),
        Ev::new(3, T0 + 10 * S, "agent.run.start").run("run-1"),
        Ev::new(4, T0 + 15 * S, "agent.run.end").run("run-1"),
    ];
    let out = build_graph(&trace(&native), &strict, None);
    assert_eq!(sizes(&out), vec![2, 2]);
    assert!(!vetoes(&out).contains(&Veto::CompleteLink));
}

#[test]
fn a_cluster_at_the_size_cap_refuses_more_members() {
    let list: Vec<Ev> = (0..4)
        .map(|i| Ev::new(i + 1, T0 + i as i64 * S, "agent.run.liveness").run("run-1"))
        .collect();
    let small = GraphOptions {
        max_cluster_size: 2,
        ..Default::default()
    };
    let out = build_graph(&trace(&list), &small, None);
    assert!(
        out.objectives
            .iter()
            .all(|objective| objective.events.len() <= 2),
        "{:?}",
        sizes(&out)
    );
    assert!(vetoes(&out).contains(&Veto::ClusterSize));
    // The refused evidence is still in the graph as an edge, so a reviewer can see it.
    assert!(!out.edges.is_empty());
}

#[test]
fn a_resource_over_the_structural_cap_splits_instead() {
    // One task, five different files: the task id links them, the resource cap decides how far.
    let list: Vec<Ev> = (0..5)
        .map(|i| {
            Ev::new(i + 1, T0 + i as i64 * S, "artifact.change")
                .task("task-1")
                .field("resource", json!(format!("res-{i}")))
        })
        .collect();
    let narrow = GraphOptions {
        max_structural_diameter: 2,
        ..Default::default()
    };
    let out = build_graph(&trace(&list), &narrow, None);
    assert!(
        out.objectives
            .iter()
            .all(|objective| objective.resources.len() <= 3),
        "{:?}",
        out.objectives
            .iter()
            .map(|o| o.resources.len())
            .collect::<Vec<_>>()
    );
    assert!(vetoes(&out).contains(&Veto::StructuralDiameter));
}

#[test]
fn nodes_are_objects_and_hold_ids_only() {
    let list = [
        Ev::new(1, T0, "human.activity.span")
            .span_ms(2_000)
            .session("sess-1")
            .task("task-1"),
        Ev::new(2, T0 + 5 * S, "agent.run.start").run("run-1"),
        Ev::new(3, T0 + 10 * S, "agent.tool.start")
            .run("run-1")
            .field("signature", json!("res-9")),
        Ev::new(4, T0 + 15 * S, "artifact.change").field("resource", json!("res-1")),
        Ev::new(5, T0 + 20 * S, "test.result").field("target", json!("chk-1")),
        Ev::new(6, T0 + 25 * S, "editor.heartbeat"),
    ];
    let out = graph(&list);
    let kinds = out
        .nodes
        .iter()
        .map(|node| (node.id.clone(), node.kind))
        .collect::<Vec<_>>();
    let kind_of = |needle: &NodeRef| -> Option<NodeKind> {
        kinds
            .iter()
            .find(|(id, _)| id == needle)
            .map(|(_, kind)| *kind)
    };
    assert_eq!(
        kind_of(&NodeRef::Project(project(1))),
        Some(NodeKind::Project)
    );
    assert_eq!(
        kind_of(&NodeRef::Run(opaque("run-1"))),
        Some(NodeKind::AgentRun)
    );
    assert_eq!(
        kind_of(&NodeRef::Resource(opaque("res-1"))),
        Some(NodeKind::Resource)
    );
    assert_eq!(
        kind_of(&NodeRef::Check(opaque("chk-1"))),
        Some(NodeKind::Check)
    );
    assert_eq!(
        kind_of(&NodeRef::Session(opaque("sess-1"))),
        Some(NodeKind::Session)
    );
    assert_eq!(
        kind_of(&NodeRef::Task(opaque("task-1"))),
        Some(NodeKind::Task)
    );
    assert_eq!(kind_of(&NodeRef::Event(id(1))), Some(NodeKind::HumanAction));
    assert_eq!(kind_of(&NodeRef::Event(id(2))), Some(NodeKind::AgentRun));
    assert_eq!(kind_of(&NodeRef::Event(id(3))), Some(NodeKind::Operation));
    assert_eq!(kind_of(&NodeRef::Event(id(4))), Some(NodeKind::Resource));
    assert_eq!(kind_of(&NodeRef::Event(id(5))), Some(NodeKind::Check));
    assert_eq!(kind_of(&NodeRef::Event(id(6))), Some(NodeKind::Signal));

    // One node per distinct id, and the run node knows every report that reached it.
    let ids = out
        .nodes
        .iter()
        .map(|node| node.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), out.nodes.len(), "nodes are unique by id");
    let run = out
        .nodes
        .iter()
        .find(|node| node.id == NodeRef::Run(opaque("run-1")))
        .expect("a run node");
    assert_eq!(run.observations, 2, "the start and the tool named the run");
    assert_eq!((run.first_ms, run.last_ms), (T0 + 5 * S, T0 + 10 * S));
    assert_eq!(run.project_id, Some(project(1)));

    // The node list is ids only: no path, no name, no free text anywhere in a serialized graph.
    let text = serde_json::to_string(&out.nodes).expect("serializable");
    for needle in [
        "/",
        "home",
        "artifact.change",
        "human.activity.span",
        "cargo test",
    ] {
        assert!(!text.contains(needle), "the graph leaked {needle}");
    }
}

#[test]
fn the_online_pass_cannot_read_past_its_cutoff() {
    let list = [
        Ev::new(1, T0, "human.prompt.submit").task("task-1"),
        Ev::new(2, T0 + 5 * S, "artifact.change")
            .task("task-1")
            .field("resource", json!("res-1")),
        Ev::new(3, T0 + 10 * S, "test.result")
            .task("task-1")
            .field("target", json!("chk-1")),
        Ev::new(4, T0 + 60 * S, "human.prompt.submit").task("task-2"),
        Ev::new(5, T0 + 70 * S, "artifact.change")
            .task("task-2")
            .field("resource", json!("res-2")),
    ];
    let observations = trace(&list).observations.clone();
    let cutoff = T0 + 10 * S;
    let early = build_graph_online(&observations, cutoff, &options(), None);
    assert_eq!(
        early.objectives.len(),
        1,
        "the first task is already one objective"
    );
    assert_eq!(early.objectives[0].events, vec![id(1), id(2), id(3)]);
    for seq in [4u64, 5] {
        assert_eq!(
            early.objective_of(id(seq)),
            None,
            "event {seq} is after the cutoff"
        );
        assert!(
            !early
                .nodes
                .iter()
                .any(|node| node.id == NodeRef::Event(id(seq))),
            "the future is not even a node"
        );
        assert!(
            !early
                .edges
                .iter()
                .any(|edge| edge.from == id(seq) || edge.to == id(seq))
        );
    }
    assert!(
        early
            .nodes
            .iter()
            .all(|node| node.first_ms <= cutoff && node.last_ms <= cutoff),
        "{:?}",
        early
            .nodes
            .iter()
            .map(|node| (node.first_ms, node.last_ms))
            .collect::<Vec<_>>()
    );

    // Arrival order cannot matter, and a later cutoff only ever adds to the prefix it was given.
    let arrived = build_graph_online(&shuffled(observations.clone(), 5), cutoff, &options(), None);
    assert_eq!(arrived.digest(), early.digest());
    let grown = build_graph_online(&observations, T0 + 70 * S, &options(), Some(&early));
    assert_eq!(
        grown.objectives[0].id, early.objectives[0].id,
        "the finished objective is carried"
    );
    assert_eq!(grown.revision, 1, "a new objective moved the revision");
    assert_eq!(sizes(&grown), vec![3, 2]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(120))]

    /// M34 over shapes rather than one fixture: for any set of reports, the order they arrived in
    /// is not part of the answer.
    #[test]
    fn any_set_of_reports_builds_one_graph(seed in 0u64..1_000, stem in "[a-z0-9]{1,5}") {
        let count = 4 + (seed % 7) as usize;
        let mut list: Vec<Ev> = Vec::new();
        for slot in 0..count {
            let seq = slot as u64 + 1;
            let at = T0 + slot as i64 * S;
            let task = format!("t-{stem}{}", slot % 2);
            let event = match slot % 3 {
                0 => Ev::new(seq, at, "human.prompt.submit").task(task),
                1 => Ev::new(seq, at, "artifact.change")
                    .task(task)
                    .field("resource", json!(format!("r-{stem}{}", slot % 4))),
                _ => Ev::new(seq, at, "agent.run.start").run(format!("run-{}", slot % 3)),
            };
            list.push(event);
        }
        let base = trace(&list);
        let reference = build_graph(&base, &options(), None);
        let by_id: BTreeMap<Uuid, Observation> = base
            .observations
            .iter()
            .map(|observation| (observation.event_id, observation.clone()))
            .collect();
        for round in 0..3u64 {
            let order = shuffled(
                base.observations
                    .iter()
                    .map(|observation| observation.event_id)
                    .collect::<Vec<Uuid>>(),
                seed.wrapping_add(round),
            );
            let rebuilt =
                Trace::from(order.iter().filter_map(|event| by_id.get(event)).cloned().collect());
            let out = build_graph(&rebuilt, &options(), None);
            prop_assert_eq!(out.digest(), reference.digest());
            prop_assert_eq!(
                out.objectives
                    .iter()
                    .map(|objective| objective.id.clone())
                    .collect::<Vec<_>>(),
                reference
                    .objectives
                    .iter()
                    .map(|objective| objective.id.clone())
                    .collect::<Vec<_>>()
            );
        }
    }

    /// The online pass is a function of its prefix: no cutoff can name an event after it, and the
    /// prefix alone decides the answer however the reports were delivered.
    #[test]
    fn the_online_prefix_decides_the_graph(seed in 0u64..1_000, offset in 1i64..60) {
        let list = [
            Ev::new(1, T0, "human.prompt.submit").task("task-1"),
            Ev::new(2, T0 + 5 * S, "artifact.change").task("task-1").field("resource", json!("res-1")),
            Ev::new(3, T0 + 10 * S, "test.result").task("task-1").field("target", json!("chk-1")),
            Ev::new(4, T0 + offset * M, "human.prompt.submit").task("task-2"),
            Ev::new(5, T0 + offset * M + S, "artifact.change").task("task-2").field("resource", json!("res-2")),
        ];
        let cutoff = T0 + 10 * S;
        let observations = trace(&list).observations;
        let out = build_graph_online(&shuffled(observations.clone(), seed), cutoff, &options(), None);
        prop_assert_eq!(
            out.digest(),
            build_graph_online(&observations, cutoff, &options(), None).digest()
        );
        for observation in observations.iter().filter(|o| o.occurred_at_ms > cutoff) {
            let event = observation.event_id;
            prop_assert!(out.objective_of(event).is_none());
            prop_assert!(
                !out
                    .nodes
                    .iter()
                    .any(|node| node.id == NodeRef::Event(event))
            );
            prop_assert!(
                !out.edges.iter().any(|edge| edge.from == event || edge.to == event)
            );
        }
    }
}

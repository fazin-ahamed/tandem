// SPDX-License-Identifier: AGPL-3.0-only
//! The evidence graph (PRD §4.1, §4.2, §4.3). Observations become objects, objects become scored
//! edges, and edges that clear both the score and every veto become one objective.
//!
//! Three properties are load bearing:
//! - Candidates come from indexes (run, operation, session, task, resource, check, project) and each
//!   index links a member only to its nearest few neighbours, so a thousand events never make a
//!   million pairs.
//! - Every number is an integer. The same events in any arrival order give byte-identical output:
//!   the same edges, the same clusters, the same objective ids (M34).
//! - A join that would break a rule is refused and recorded, not papered over. Refusals land in
//!   [`Graph::rejected`] so a reviewer can see a split was deliberate.

use crate::observe::{ObsKind, Observation, Trace, human_initiated};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use tandem_events::Opaque;
use tandem_events::feature::SourceGroup;
use uuid::Uuid;

/// How far back a candidate edge may reach. Past it, work starts a new objective.
pub const DEFAULT_HORIZON_MS: u64 = 24 * 60 * 60 * 1000;
/// Soft edges kept per event, best first.
pub const DEFAULT_MAX_DEGREE: usize = 8;
/// Nearest neighbours each index offers a member. This is the bound that replaces an all-pairs scan.
pub const MAX_GROUP_LINKS: usize = 8;
/// The prefix on a report id. `Opaque` allows it and caps the length well above it.
const ID_PREFIX: &str = "obj";

/// What an edge is built from. Order is the tie-break order, strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeBasis {
    /// A run id the harness reported.
    NativeRunId,
    /// A tool or terminal operation id the harness reported.
    NativeOperationId,
    /// The same provider object, such as a session the provider named.
    SameProviderObject,
    /// A workspace-to-project mapping the person or the provider stated.
    ExplicitProjectMapping,
    /// The same opaque resource token, such as one file id.
    SharedResource,
    /// The same check target, such as one named test.
    MatchingCheckTarget,
    /// The same native objective or task id.
    RecentObjective,
    /// Nothing but the same project.
    SameProject,
}

impl EdgeBasis {
    /// An id the harness itself reported is not a coincidence of timing.
    pub fn is_hard(self) -> bool {
        matches!(
            self,
            EdgeBasis::NativeRunId
                | EdgeBasis::NativeOperationId
                | EdgeBasis::SameProviderObject
                | EdgeBasis::ExplicitProjectMapping
        )
    }
}

/// What a node is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Project,
    Objective,
    HumanAction,
    AgentRun,
    Operation,
    Resource,
    Check,
    Session,
    Task,
    /// A signal from the machine rather than an act by a person or an agent: presence, focus,
    /// heartbeats, source health, a mapping report, a feature record.
    Signal,
}

/// Identity of a node. Every arm holds an id, never a name or a path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeRef {
    Event(Uuid),
    Project(Uuid),
    Run(Opaque),
    Operation(Opaque),
    Resource(Opaque),
    Check(Opaque),
    Session(Opaque),
    Task(Opaque),
}

/// A node plus what reached it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeRef,
    pub kind: NodeKind,
    pub project_id: Option<Uuid>,
    pub first_ms: i64,
    pub last_ms: i64,
    pub observations: u32,
    /// Origin groups that reported this node, so several reports from one group stay one report.
    pub groups: Vec<SourceGroup>,
}

/// One scored link between two event nodes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub from: Uuid,
    pub to: Uuid,
    pub basis: EdgeBasis,
    /// Whether the basis is a native id. Hard edges skip the join threshold but never a veto.
    pub hard: bool,
    /// Join likelihood from [`EdgeModel::score`], in per-mille.
    pub score_ppm: u16,
    /// How close the two ends were in time, in per-mille of the horizon.
    pub proximity_ppm: u16,
    /// Distinct origin groups that support it. Two reports from one group count once.
    pub groups: u8,
}

/// Transparent edge scorer: fixed integer weights, a fixed bias, a fixed logistic table. Same input,
/// same output, on every machine, with no floating point anywhere. Training later means replacing
/// this struct's numbers, not the algorithm.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeModel {
    /// Bump this when a weight moves, so a stored score can be traced to the build that made it.
    pub version: u32,
    pub bias_ppm: i32,
    /// Logit added when two ends are simultaneous, scaled away across the horizon.
    pub proximity_gain_ppm: i32,
    /// Extra logit per supporting origin group beyond the first.
    pub corroboration_gain_ppm: i32,
    pub weights: Vec<(EdgeBasis, i32)>,
    /// Per-mille join likelihood an edge must reach to be used at all.
    pub threshold_ppm: u16,
}

impl Default for EdgeModel {
    fn default() -> Self {
        EdgeModel {
            version: 1,
            bias_ppm: -700,
            proximity_gain_ppm: 400,
            corroboration_gain_ppm: 150,
            weights: vec![
                (EdgeBasis::NativeRunId, 3_000),
                (EdgeBasis::NativeOperationId, 2_500),
                (EdgeBasis::SameProviderObject, 2_000),
                (EdgeBasis::ExplicitProjectMapping, 1_500),
                (EdgeBasis::SharedResource, 1_200),
                (EdgeBasis::MatchingCheckTarget, 1_000),
                (EdgeBasis::RecentObjective, 900),
                (EdgeBasis::SameProject, 300),
            ],
            threshold_ppm: 625,
        }
    }
}

impl EdgeModel {
    pub fn weight(&self, basis: EdgeBasis) -> i32 {
        self.weights
            .iter()
            .find(|(known, _)| *known == basis)
            .map(|(_, value)| *value)
            .unwrap_or(0)
    }

    /// Per-mille odds that two observations belong to one objective. Time only scales: nothing but
    /// the same project, however close, stays under the join threshold.
    ///
    /// With the defaults, at the same instant: same project 500, recent objective 645, matching
    /// check 667, shared resource 702, against a threshold of 625. Only timing, never a join.
    pub fn score(&self, basis: EdgeBasis, proximity_ppm: u16, groups: u8) -> u16 {
        let proximity = self.proximity_gain_ppm * i32::from(proximity_ppm.min(1_000)) / 1_000;
        // One extra origin group helps. A tenth report from the same group cannot.
        let extra = groups.saturating_sub(1).min(2) as i32;
        let z =
            self.bias_ppm + self.weight(basis) + proximity + self.corroboration_gain_ppm * extra;
        logistic_ppm(z)
    }
}

/// 1 / (1 + e^-z) in per-mille, over a fixed table from -5.0 to +5.0 in quarter steps with linear
/// interpolation between rows. Outside the range the ends are clamped, which is where a native id
/// lands. Every value below is the rounded per-mille sigmoid at that z.
fn logistic_ppm(z_ppm: i32) -> u16 {
    const TABLE: [u32; 41] = [
        6_693, 8_577, 10_987, 14_064, 17_986, 22_977, 29_312, 37_327, 47_426, 60_087, 75_858,
        95_349, 119_203, 148_047, 182_426, 222_700, 268_941, 320_821, 377_541, 437_823, 500_000,
        562_177, 622_459, 679_179, 731_059, 777_300, 817_574, 851_953, 880_797, 904_651, 924_142,
        939_913, 952_574, 962_673, 970_688, 977_023, 982_014, 985_936, 989_013, 991_423, 993_307,
    ];
    const STEP: i32 = 250;
    const FLOOR: i32 = -5_000;
    const TOP: i32 = FLOOR + STEP * 40;
    let ppm = if z_ppm <= FLOOR {
        TABLE[0]
    } else if z_ppm >= TOP {
        TABLE[40]
    } else {
        let offset = z_ppm - FLOOR;
        let index = (offset / STEP) as usize;
        let below = TABLE[index];
        let above = TABLE[(index + 1).min(TABLE.len() - 1)];
        below + (above - below) * (offset % STEP) as u32 / STEP as u32
    };
    (ppm / 1_000).min(1_000) as u16
}

/// A rule that stopped two pieces of evidence from joining. Kept in the graph, because a split that
/// a reviewer cannot see looks exactly like a mistake.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Veto {
    /// The two sides name different native tasks, and nothing mapped them together.
    TaskMismatch,
    /// The two sides belong to different projects, and nothing mapped them together.
    ProjectMismatch,
    /// Joined, they would span more time than one objective may cover.
    TemporalDiameter,
    /// Joined, they would touch more resources than one objective may cover.
    StructuralDiameter,
    /// The objective is already at the member cap.
    ClusterSize,
    /// A large objective only grows through an edge that stands on its own.
    CompleteLink,
}

/// Why an objective cannot claim more than it was shown. Absence is a flag, never a negative label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveGap {
    /// No native id placed these events; only soft evidence joined them.
    NoNativeId,
    /// Nothing here carried a resource token, so the object worked on is unknown.
    NoResource,
    /// Project identity was inferred from a workspace rather than stated.
    ProjectInferred,
    /// No edge reached the threshold: this objective is a single unlinked event.
    Isolated,
}

/// A stable objective id within one graph revision.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ObjectiveId(Opaque);

impl ObjectiveId {
    /// Derived from the exact member set, so the same members always name the same objective and a
    /// merge or a split necessarily changes the name.
    pub fn of(members: &[Uuid]) -> Self {
        let mut ordered = members.to_vec();
        ordered.sort_unstable();
        let mut hasher = Sha256::new();
        hasher.update(ID_PREFIX.as_bytes());
        for member in &ordered {
            hasher.update(member.as_bytes());
        }
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(32);
        for byte in digest.iter().take(16) {
            hex.push_str(&format!("{byte:02x}"));
        }
        ObjectiveId(Opaque::new(format!("{ID_PREFIX}-{hex}")).expect("hex fits an opaque id"))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// One clustered objective.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Objective {
    pub id: ObjectiveId,
    /// Set only when every member agrees on one project.
    pub project_id: Option<Uuid>,
    pub events: Vec<Uuid>,
    pub runs: Vec<Opaque>,
    pub resources: Vec<Opaque>,
    pub checks: Vec<Opaque>,
    pub tasks: Vec<Opaque>,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Strongest basis that joined this cluster, if any edge did.
    pub basis: Option<EdgeBasis>,
    /// Mean score across the edges that built it, in per-mille. Zero when nothing joined.
    pub score_ppm: u16,
    pub hard_links: u32,
    pub groups: Vec<SourceGroup>,
    pub gaps: Vec<ObjectiveGap>,
}

impl Objective {
    pub fn duration_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms).max(0) as u64
    }

    /// Whether a native id placed the work here rather than an inference.
    pub fn natively_linked(&self) -> bool {
        self.basis.is_some_and(|basis| basis.is_hard())
    }
}

/// Knobs for one build. The defaults are the spec's numbers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphOptions {
    pub horizon_ms: u64,
    pub max_degree: usize,
    /// Longest span an objective may cover.
    pub max_span_ms: u64,
    /// Most distinct resources one objective may hold.
    pub max_structural_diameter: usize,
    /// Most events one objective may hold.
    pub max_cluster_size: usize,
    /// Past this size, a new member must arrive on a hard or strong edge (complete-link).
    pub complete_link_from: usize,
    /// Per-mille an edge must reach to join a cluster past `complete_link_from`.
    pub strong_edge_ppm: u16,
    pub model: EdgeModel,
}

impl Default for GraphOptions {
    fn default() -> Self {
        GraphOptions {
            horizon_ms: DEFAULT_HORIZON_MS,
            max_degree: DEFAULT_MAX_DEGREE,
            max_span_ms: 6 * 60 * 60 * 1000,
            max_structural_diameter: 24,
            max_cluster_size: 256,
            complete_link_from: 8,
            strong_edge_ppm: 800,
            model: EdgeModel::default(),
        }
    }
}

/// The built graph.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Graph {
    /// Which pass produced this. Surviving objectives keep their ids; a change bumps the revision.
    pub revision: u64,
    pub horizon_ms: u64,
    pub model_version: u32,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub objectives: Vec<Objective>,
    /// Links refused by a rule, so a deliberate split is visible rather than silent.
    pub rejected: Vec<(Uuid, Uuid, Veto)>,
}

impl Graph {
    pub fn objective_of(&self, event_id: Uuid) -> Option<&Objective> {
        self.objectives
            .iter()
            .find(|o| o.events.contains(&event_id))
    }

    pub fn linked(&self) -> usize {
        self.objectives
            .iter()
            .filter(|o| o.events.len() > 1)
            .count()
    }

    pub fn isolated(&self) -> usize {
        self.objectives
            .iter()
            .filter(|o| o.events.len() == 1)
            .count()
    }

    /// Order-independent fingerprint: ids, memberships and scores. Two builds of one event set that
    /// differ in any way differ here.
    pub fn digest(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(self.model_version.to_le_bytes());
        for objective in &self.objectives {
            hasher.update(objective.id.as_str().as_bytes());
            for event in &objective.events {
                hasher.update(event.as_bytes());
            }
            hasher.update([b';']);
        }
        for edge in &self.edges {
            hasher.update(edge.from.as_bytes());
            hasher.update(edge.to.as_bytes());
            hasher.update([edge.basis as u8]);
            hasher.update(edge.score_ppm.to_le_bytes());
        }
        hasher.finalize().into()
    }
}

/// Build the graph over a checked trace. `previous` lets surviving objectives keep their ids: an
/// identical member set is carried, a merge or a split mints a new id and bumps the revision.
pub fn build_graph(trace: &Trace, options: &GraphOptions, previous: Option<&Graph>) -> Graph {
    build_from(&trace.observations, options, previous)
}

/// The same over a prefix. Events after `cutoff_ms` are dropped before any index is built, so the
/// result cannot depend on the future.
pub fn build_graph_online(
    observations: &[Observation],
    cutoff_ms: i64,
    options: &GraphOptions,
    previous: Option<&Graph>,
) -> Graph {
    let mut prefix: Vec<Observation> = observations
        .iter()
        .filter(|observation| observation.occurred_at_ms <= cutoff_ms)
        .cloned()
        .collect();
    // The index windows follow canonical order, so an event that arrived late still lands in the
    // same place it would have in a finalized trace.
    prefix.sort_by(|a, b| {
        (
            a.occurred_at_ms,
            a.end_ms,
            a.source_id.as_str(),
            a.sequence,
            a.event_id,
        )
            .cmp(&(
                b.occurred_at_ms,
                b.end_ms,
                b.source_id.as_str(),
                b.sequence,
                b.event_id,
            ))
    });
    build_from(&prefix, options, previous)
}

/// Position of an observation in canonical order.
type Slot = usize;

/// One scored link before the degree cap.
struct Candidate {
    basis: EdgeBasis,
    proximity_ppm: u16,
    groups: BTreeSet<SourceGroup>,
}

fn build_from(
    observations: &[Observation],
    options: &GraphOptions,
    previous: Option<&Graph>,
) -> Graph {
    let candidates = candidates(observations, options);
    // A trace holds one observation per event id, so an id resolves to its slot directly.
    let slots: BTreeMap<Uuid, Slot> = observations
        .iter()
        .enumerate()
        .map(|(slot, observation)| (observation.event_id, slot))
        .collect();

    let mut edges: Vec<Edge> = Vec::new();
    for ((from, to), candidate) in candidates {
        let basis = candidate.basis;
        let score_ppm =
            options
                .model
                .score(basis, candidate.proximity_ppm, candidate.groups.len() as u8);
        edges.push(Edge {
            from,
            to,
            basis,
            hard: basis.is_hard(),
            score_ppm,
            proximity_ppm: candidate.proximity_ppm,
            groups: candidate.groups.len().min(u8::MAX as usize) as u8,
        });
    }

    // Keep the strongest few per event. The sort is total, so the kept set does not depend on order.
    edges.sort_by(|a, b| {
        (b.score_ppm, a.basis, a.from, a.to).cmp(&(b.score_ppm, b.basis, b.from, b.to))
    });
    let mut kept: Vec<Edge> = Vec::with_capacity(edges.len());
    let mut degree: BTreeMap<Uuid, usize> = BTreeMap::new();
    for edge in edges {
        if !edge.hard {
            let left = degree.get(&edge.from).copied().unwrap_or(0);
            let right = degree.get(&edge.to).copied().unwrap_or(0);
            // Neither end may carry more than `max_degree` soft links, so an event keeps its best
            // few candidates and a hub cannot accumulate the whole trace.
            if left >= options.max_degree || right >= options.max_degree {
                continue;
            }
            *degree.entry(edge.from).or_default() += 1;
            *degree.entry(edge.to).or_default() += 1;
        }
        kept.push(edge);
    }
    kept.sort_by(|a, b| (a.from, a.to, a.basis).cmp(&(b.from, b.to, b.basis)));

    let mut clusters = Clusters::new(observations);
    let mut rejected: Vec<(Uuid, Uuid, Veto)> = Vec::new();
    let threshold = options.model.threshold_ppm;
    for edge in &kept {
        // A hard id joins whatever the score says; nothing outranks a veto.
        if edge.score_ppm < threshold && !edge.hard {
            continue;
        }
        let a = slots[&edge.from];
        let b = slots[&edge.to];
        match clusters.why_reject(a, b, edge, observations, options) {
            None => clusters.join(a, b),
            Some(veto) => rejected.push((edge.from, edge.to, veto)),
        }
    }
    rejected.sort_unstable();
    rejected.dedup();

    let objectives = clusters.objectives(observations, &slots, &kept, previous);
    let mut graph = Graph {
        revision: previous.map_or(0, |graph| graph.revision),
        horizon_ms: options.horizon_ms,
        model_version: options.model.version,
        nodes: nodes_of(observations),
        edges: kept,
        objectives,
        rejected,
    };
    if previous.is_some_and(|past| {
        past.objectives
            .iter()
            .map(|o| &o.id)
            .ne(graph.objectives.iter().map(|o| &o.id))
    }) {
        graph.revision = previous.map_or(0, |past| past.revision) + 1;
    }
    graph
}

/// Indexed candidate edges. Each index group links a member to its nearest `MAX_GROUP_LINKS`
/// earlier members only, which is what keeps this linear in events rather than quadratic.
fn candidates(
    observations: &[Observation],
    options: &GraphOptions,
) -> BTreeMap<(Uuid, Uuid), Candidate> {
    let mut out: BTreeMap<(Uuid, Uuid), Candidate> = BTreeMap::new();
    let mut groups: BTreeMap<(&str, String), Vec<Slot>> = BTreeMap::new();
    let mut project_slots: BTreeMap<Uuid, Vec<Slot>> = BTreeMap::new();
    let mut mappings: BTreeMap<Uuid, Vec<Slot>> = BTreeMap::new();

    for (slot, observation) in observations.iter().enumerate() {
        let mut keys: Vec<(&'static str, Option<&Opaque>)> = vec![
            ("run", observation.run_id.as_ref()),
            ("operation", observation.operation_id.as_ref()),
            ("session", observation.session_id.as_ref()),
            ("task", observation.root_task_id.as_ref()),
            ("resource", observation.resource.as_ref()),
            ("check", observation.check_target.as_ref()),
        ];
        keys.retain(|(_, key)| key.is_some());
        for (family, key) in keys {
            groups
                .entry((family, key.expect("retained").as_str().to_owned()))
                .or_default()
                .push(slot);
        }
        if let Some(project) = observation.project_id {
            project_slots.entry(project).or_default().push(slot);
            // A mapping report states one binding between one workspace and one project. Two reports
            // of that binding are one object, so they link to each other and to nothing else.
            if observation.kind == ObsKind::ProjectMapping {
                mappings.entry(project).or_default().push(slot);
            }
        }
    }

    for ((family, _), members) in &groups {
        let basis = basis_of(family);
        for (position, &slot) in members.iter().enumerate() {
            let window = position.saturating_sub(MAX_GROUP_LINKS);
            for &peer in &members[window..position] {
                offer(&mut out, observations, slot, peer, basis, options);
            }
        }
    }
    for members in mappings.values() {
        for (position, &slot) in members.iter().enumerate() {
            let window = position.saturating_sub(MAX_GROUP_LINKS);
            for &peer in &members[window..position] {
                offer(
                    &mut out,
                    observations,
                    slot,
                    peer,
                    EdgeBasis::ExplicitProjectMapping,
                    options,
                );
            }
        }
    }
    for members in project_slots.values() {
        for (position, &slot) in members.iter().enumerate() {
            let window = position.saturating_sub(MAX_GROUP_LINKS);
            for &peer in &members[window..position] {
                offer(
                    &mut out,
                    observations,
                    slot,
                    peer,
                    EdgeBasis::SameProject,
                    options,
                );
            }
        }
    }
    out
}

fn offer(
    out: &mut BTreeMap<(Uuid, Uuid), Candidate>,
    observations: &[Observation],
    a: Slot,
    b: Slot,
    basis: EdgeBasis,
    options: &GraphOptions,
) {
    let (first, second) = (a.min(b), a.max(b));
    let elapsed = observations[second]
        .occurred_at_ms
        .saturating_sub(observations[first].occurred_at_ms)
        .max(0) as u64;
    if elapsed > options.horizon_ms {
        return;
    }
    let key = (observations[first].event_id, observations[second].event_id);
    if key.0 == key.1 {
        return;
    }
    let entry = out.entry(key).or_insert_with(|| Candidate {
        basis,
        proximity_ppm: proximity_ppm(elapsed, options.horizon_ms),
        groups: BTreeSet::new(),
    });
    // One basis cannot be downgraded by a second sighting of the same pair.
    if basis < entry.basis {
        entry.basis = basis;
    }
    entry.groups.insert(observations[first].source_group);
    entry.groups.insert(observations[second].source_group);
}

fn basis_of(family: &str) -> EdgeBasis {
    match family {
        "run" => EdgeBasis::NativeRunId,
        "operation" => EdgeBasis::NativeOperationId,
        "session" => EdgeBasis::SameProviderObject,
        "task" => EdgeBasis::RecentObjective,
        "resource" => EdgeBasis::SharedResource,
        _ => EdgeBasis::MatchingCheckTarget,
    }
}

/// 1000 at the same instant, 0 a horizon away, linear between.
fn proximity_ppm(elapsed_ms: u64, horizon_ms: u64) -> u16 {
    if horizon_ms == 0 {
        return 1_000;
    }
    (1_000u64.saturating_mul(horizon_ms.saturating_sub(elapsed_ms.min(horizon_ms))) / horizon_ms)
        as u16
}

/// One object node per distinct id, with the reports that reached it.
fn nodes_of(observations: &[Observation]) -> Vec<Node> {
    let mut nodes: BTreeMap<NodeRef, Node> = BTreeMap::new();
    for observation in observations {
        let mut add = |id: NodeRef, kind: NodeKind| {
            let node = nodes.entry(id.clone()).or_insert_with(|| Node {
                id,
                kind,
                project_id: observation.project_id,
                first_ms: observation.occurred_at_ms,
                last_ms: observation.end_ms,
                observations: 0,
                groups: Vec::new(),
            });
            node.first_ms = node.first_ms.min(observation.occurred_at_ms);
            node.last_ms = node.last_ms.max(observation.end_ms);
            node.observations = node.observations.saturating_add(1);
            if !node.groups.contains(&observation.source_group) {
                node.groups.push(observation.source_group);
                node.groups.sort();
            }
        };
        add(
            NodeRef::Event(observation.event_id),
            event_node_kind(observation),
        );
        if let Some(run) = &observation.run_id {
            add(NodeRef::Run(run.clone()), NodeKind::AgentRun);
        }
        if let Some(operation) = &observation.operation_id {
            add(NodeRef::Operation(operation.clone()), NodeKind::Operation);
        }
        if let Some(resource) = &observation.resource {
            add(NodeRef::Resource(resource.clone()), NodeKind::Resource);
        }
        if let Some(check) = &observation.check_target {
            add(NodeRef::Check(check.clone()), NodeKind::Check);
        }
        if let Some(session) = &observation.session_id {
            add(NodeRef::Session(session.clone()), NodeKind::Session);
        }
        if let Some(task) = &observation.root_task_id {
            add(NodeRef::Task(task.clone()), NodeKind::Task);
        }
        if let Some(project) = observation.project_id {
            add(NodeRef::Project(project), NodeKind::Project);
        }
    }
    nodes.into_values().collect()
}

fn is_human_action(observation: &Observation) -> bool {
    human_initiated(observation.kind, observation.actor)
}

/// What kind of object an event node is. A person acting, an agent running, an operation, a check,
/// a resource touched, or a signal the machine emitted on its own.
fn event_node_kind(observation: &Observation) -> NodeKind {
    if is_human_action(observation) {
        return NodeKind::HumanAction;
    }
    match observation.kind {
        ObsKind::RunStart
        | ObsKind::RunEnd
        | ObsKind::Liveness
        | ObsKind::WaitStart
        | ObsKind::WaitEnd => NodeKind::AgentRun,
        ObsKind::ToolStart | ObsKind::ToolEnd | ObsKind::TerminalStart | ObsKind::TerminalEnd => {
            NodeKind::Operation
        }
        ObsKind::Check => NodeKind::Check,
        ObsKind::Artifact => NodeKind::Resource,
        ObsKind::GitRef => NodeKind::Resource,
        _ => NodeKind::Signal,
    }
}

/// Union-find that refuses a join rather than invent a boundary. Each root carries the aggregates the
/// vetoes need, so a check costs no more than the join it guards.
struct Clusters {
    parent: Vec<Slot>,
    roots: BTreeMap<Slot, Aggregate>,
}

#[derive(Clone, Debug)]
struct Aggregate {
    members: Vec<Slot>,
    tasks: BTreeSet<String>,
    projects: BTreeSet<Uuid>,
    resources: BTreeSet<String>,
    min_start_ms: i64,
    max_end_ms: i64,
}

impl Clusters {
    fn new(observations: &[Observation]) -> Self {
        let mut roots: BTreeMap<Slot, Aggregate> = BTreeMap::new();
        for (slot, observation) in observations.iter().enumerate() {
            roots.insert(
                slot,
                Aggregate {
                    members: vec![slot],
                    tasks: observation
                        .root_task_id
                        .as_ref()
                        .map(|task| BTreeSet::from([task.as_str().to_owned()]))
                        .unwrap_or_default(),
                    projects: observation
                        .project_id
                        .map(|project| BTreeSet::from([project]))
                        .unwrap_or_default(),
                    resources: observation
                        .resource
                        .as_ref()
                        .map(|resource| BTreeSet::from([resource.as_str().to_owned()]))
                        .unwrap_or_default(),
                    min_start_ms: observation.occurred_at_ms,
                    max_end_ms: observation.end_ms,
                },
            );
        }
        Clusters {
            parent: (0..observations.len()).collect(),
            roots,
        }
    }

    fn find(&self, slot: Slot) -> Slot {
        let mut root = slot;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        root
    }

    fn join(&mut self, a: Slot, b: Slot) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra == rb {
            return;
        }
        // The lower root always wins, so the same joins always build the same tree.
        let (low, high) = (ra.min(rb), ra.max(rb));
        let mut merged = self
            .roots
            .remove(&high)
            .expect("a root holds its aggregate");
        merged
            .members
            .extend(self.roots[&low].members.iter().copied());
        merged.tasks.extend(self.roots[&low].tasks.iter().cloned());
        merged
            .projects
            .extend(self.roots[&low].projects.iter().copied());
        merged
            .resources
            .extend(self.roots[&low].resources.iter().cloned());
        merged.min_start_ms = merged.min_start_ms.min(self.roots[&low].min_start_ms);
        merged.max_end_ms = merged.max_end_ms.max(self.roots[&low].max_end_ms);
        self.roots.insert(low, merged);
        self.parent[high] = low;
    }

    /// The rule that stops this join, if one does. A veto outranks a native id: an agent run does not
    /// get to merge two tasks the person kept apart.
    fn why_reject(
        &self,
        a: Slot,
        b: Slot,
        edge: &Edge,
        observations: &[Observation],
        options: &GraphOptions,
    ) -> Option<Veto> {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra == rb {
            return None;
        }
        let left = self.roots.get(&ra).expect("a root holds its aggregate");
        let right = self.roots.get(&rb).expect("a root holds its aggregate");
        if left.members.len() + right.members.len() > options.max_cluster_size {
            return Some(Veto::ClusterSize);
        }
        // Complete-link: a big objective only grows through an edge that stands on its own.
        let big = left.members.len().max(right.members.len()) > options.complete_link_from;
        if big && !edge.hard && edge.score_ppm < options.strong_edge_ppm {
            return Some(Veto::CompleteLink);
        }
        // Two distinct native tasks are two objectives. A mapping says where work lives, not that two
        // requests were one, so nothing outranks this split.
        if !left.tasks.is_empty() && !right.tasks.is_empty() && left.tasks.is_disjoint(&right.tasks)
        {
            return Some(Veto::TaskMismatch);
        }
        // Two projects stay apart unless one side states its mapping while the other only inferred
        // one: the stated claim outranks the guess, so the join takes the mapped project.
        let clash = !left.projects.is_empty()
            && !right.projects.is_empty()
            && left.projects.is_disjoint(&right.projects);
        if clash && observations[a].explicitly_mapped() == observations[b].explicitly_mapped() {
            return Some(Veto::ProjectMismatch);
        }
        let span =
            left.max_end_ms.max(right.max_end_ms) - left.min_start_ms.min(right.min_start_ms);
        if span.max(0) as u64 > options.max_span_ms {
            return Some(Veto::TemporalDiameter);
        }
        let joined: BTreeSet<&String> = left.resources.union(&right.resources).collect();
        if joined.len() > options.max_structural_diameter {
            return Some(Veto::StructuralDiameter);
        }
        None
    }

    fn objectives(
        &mut self,
        observations: &[Observation],
        slots: &BTreeMap<Uuid, Slot>,
        edges: &[Edge],
        previous: Option<&Graph>,
    ) -> Vec<Objective> {
        let mut by_root: BTreeMap<Slot, Vec<Slot>> = BTreeMap::new();
        for slot in 0..observations.len() {
            by_root.entry(self.find(slot)).or_default().push(slot);
        }
        // Each edge inside one objective, found once rather than searched for by every objective.
        let mut inside: BTreeMap<Slot, Vec<&Edge>> = BTreeMap::new();
        for edge in edges {
            let root = self.find(slots[&edge.from]);
            if root == self.find(slots[&edge.to]) {
                inside.entry(root).or_default().push(edge);
            }
        }
        let carried: BTreeMap<Vec<Uuid>, ObjectiveId> = previous
            .map(|graph| {
                graph
                    .objectives
                    .iter()
                    .map(|o| (o.events.clone(), o.id.clone()))
                    .collect()
            })
            .unwrap_or_default();

        let mut objectives: Vec<Objective> = Vec::new();
        for (root, members) in &by_root {
            let mut events: Vec<Uuid> = members
                .iter()
                .map(|slot| observations[*slot].event_id)
                .collect();
            events.sort_unstable();
            let id = carried
                .get(&events)
                .cloned()
                .unwrap_or_else(|| ObjectiveId::of(&events));
            let collect = |pick: fn(&Observation) -> Option<&Opaque>| -> Vec<Opaque> {
                let mut ids: Vec<Opaque> = members
                    .iter()
                    .filter_map(|slot| pick(&observations[*slot]).cloned())
                    .collect();
                ids.sort();
                ids.dedup();
                ids
            };
            let runs = collect(|o| o.run_id.as_ref());
            let resources = collect(|o| o.resource.as_ref());
            let checks = collect(|o| o.check_target.as_ref());
            let tasks = collect(|o| o.root_task_id.as_ref());

            let joined = inside.remove(root).unwrap_or_default();
            let score_ppm = if joined.is_empty() {
                0
            } else {
                let sum: u32 = joined.iter().map(|edge| u32::from(edge.score_ppm)).sum();
                (sum / joined.len() as u32) as u16
            };
            let basis = joined
                .iter()
                .map(|edge| edge.basis)
                .min_by_key(|basis| (!basis.is_hard(), *basis));
            let mut groups: Vec<SourceGroup> = members
                .iter()
                .map(|slot| observations[*slot].source_group)
                .collect();
            groups.sort();
            groups.dedup();

            let projects: Vec<Uuid> = members
                .iter()
                .filter_map(|slot| observations[*slot].project_id)
                .collect::<BTreeSet<Uuid>>()
                .into_iter()
                .collect();
            let mut gaps = Vec::new();
            if events.len() == 1 && joined.is_empty() {
                gaps.push(ObjectiveGap::Isolated);
            }
            if resources.is_empty() {
                gaps.push(ObjectiveGap::NoResource);
            }
            if !basis.is_some_and(|basis| basis.is_hard()) {
                gaps.push(ObjectiveGap::NoNativeId);
            }
            if members
                .iter()
                .any(|slot| !observations[*slot].explicitly_mapped())
            {
                gaps.push(ObjectiveGap::ProjectInferred);
            }
            gaps.sort();
            objectives.push(Objective {
                id,
                project_id: projects.first().copied().filter(|_| projects.len() == 1),
                events,
                runs,
                resources,
                checks,
                tasks,
                start_ms: members
                    .iter()
                    .map(|s| observations[*s].occurred_at_ms)
                    .min()
                    .unwrap_or(0),
                end_ms: members
                    .iter()
                    .map(|s| observations[*s].end_ms)
                    .max()
                    .unwrap_or(0),
                basis,
                score_ppm,
                hard_links: joined.iter().filter(|edge| edge.hard).count() as u32,
                groups,
                gaps,
            });
        }
        objectives.sort_by(|a, b| (a.start_ms, &a.id).cmp(&(b.start_ms, &b.id)));
        objectives
    }
}

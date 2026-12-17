// SPDX-License-Identifier: AGPL-3.0-only
//! Shared fixtures for the feature-crate tests. These build real checked events, so every test runs
//! through the same envelope rules the server will apply.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::collections::BTreeMap;
use tandem_features::{Event, Opaque, Trace, Uuid};

pub const T0: i64 = 1_795_903_200_000;
pub const S: i64 = 1_000;
pub const M: i64 = 60 * S;
pub const H: i64 = 60 * M;

pub fn project(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

#[derive(Clone)]
/// One event under construction. Defaults are the ones an adapter would actually send, and every
/// generated id is unique to the sequence so two fixtures never share an anchor by accident.
pub struct Ev {
    seq: u64,
    at: i64,
    kind: &'static str,
    actor: &'static str,
    actor_basis: &'static str,
    source: &'static str,
    project: Option<Uuid>,
    project_basis: &'static str,
    session: Option<String>,
    task: Option<String>,
    run: Option<String>,
    parent: Option<String>,
    duration: Option<u64>,
    fields: BTreeMap<&'static str, Value>,
}

impl Ev {
    pub fn new(seq: u64, at: i64, kind: &'static str) -> Self {
        Ev {
            seq,
            at,
            kind,
            actor: actor_of(kind),
            actor_basis: "observed_interaction",
            source: "vscode",
            project: Some(project(1)),
            project_basis: "workspace",
            session: None,
            task: None,
            run: None,
            parent: None,
            duration: None,
            fields: BTreeMap::new(),
        }
    }

    pub fn at(mut self, at: i64) -> Self {
        self.at = at;
        self
    }

    pub fn actor(mut self, actor: &'static str) -> Self {
        self.actor = actor;
        self
    }

    /// How the actor was established. `inferred_correlation` marks a reported time, not a measured one.
    pub fn actor_basis(mut self, basis: &'static str) -> Self {
        self.actor_basis = basis;
        self
    }

    pub fn source(mut self, source: &'static str) -> Self {
        self.source = source;
        self
    }

    pub fn project(mut self, project: Option<Uuid>) -> Self {
        self.project = project;
        self
    }

    /// The project attribution was stated, not guessed from a directory.
    pub fn mapped(mut self) -> Self {
        self.project_basis = "explicit_mapping";
        self
    }

    pub fn session(mut self, id: impl Into<String>) -> Self {
        self.session = Some(id.into());
        self
    }

    pub fn task(mut self, id: impl Into<String>) -> Self {
        self.task = Some(id.into());
        self
    }

    pub fn run(mut self, id: impl Into<String>) -> Self {
        self.run = Some(id.into());
        self
    }

    /// The run that started this one, as a nested agent reports it.
    pub fn parent(mut self, id: impl Into<String>) -> Self {
        self.parent = Some(id.into());
        self
    }

    /// Offset from the fixture epoch, so a scenario reads as seconds rather than as epochs.
    pub fn seconds(mut self, seconds: i64) -> Self {
        self.at = T0 + seconds * S;
        self
    }

    pub fn span_ms(mut self, ms: u64) -> Self {
        self.duration = Some(ms);
        self
    }

    /// A payload field beyond the ones the builder knows. Overrides the generated default.
    pub fn field(mut self, key: &'static str, value: impl Into<Value>) -> Self {
        self.fields.insert(key, value.into());
        self
    }

    pub fn event_id(&self) -> Uuid {
        Uuid::from_u128(1_000 + u128::from(self.seq))
    }

    pub fn json(&self) -> Value {
        let mut payload = json!({});
        for (key, value) in self.payload() {
            payload[key] = value;
        }
        for (key, value) in &self.fields {
            payload[key] = value.clone();
        }
        let mut envelope = json!({
            "schema_version": 1,
            "event_id": self.event_id(),
            "device_id": Uuid::from_u128(2),
            "boot_id": Uuid::from_u128(3),
            "source_id": self.source,
            "source_version": "1",
            "sequence": self.seq,
            "event_type": self.kind,
            "actor": self.actor,
            "actor_basis": self.actor_basis,
            "project_basis": self.project_basis,
            "occurred_at_ms": self.at,
            "payload": payload,
        });
        if let Some(project) = self.project {
            envelope["project_id"] = json!(project);
        }
        for (key, value) in [
            ("session_id", &self.session),
            ("root_task_id", &self.task),
            ("run_id", &self.run),
            ("parent_run_id", &self.parent),
        ] {
            if let Some(id) = value {
                envelope[key] = json!(opaque(id));
            }
        }
        if let Some(ms) = self.duration {
            envelope["duration_ms"] = json!(ms);
        }
        envelope
    }

    pub fn build(&self) -> Event {
        let envelope = self.json();
        Event::parse(&envelope).unwrap_or_else(|error| panic!("{error}: {envelope}"))
    }

    /// The body an adapter has to send for this event type, with unique ids where one is needed.
    fn payload(&self) -> Vec<(&'static str, Value)> {
        let unique = |stem: &str| json!(format!("{stem}-{}", self.seq));
        let list: Vec<(&'static str, Value)> = match self.kind {
            "editor.heartbeat" => vec![("write", json!(false))],
            "human.activity.span" => {
                vec![("surface", json!("editor")), ("activity", json!("edit"))]
            }
            "focus.sample" => vec![("surface", json!("editor")), ("focused", json!(true))],
            "presence.change" => vec![("state", json!("active"))],
            "human.prompt.submit" => vec![("turn_id", unique("turn"))],
            "human.intervention" => vec![("kind", json!("approve"))],
            "agent.run.start" => vec![("harness", json!("claude"))],
            "agent.run.end" => vec![("status", json!("completed"))],
            "agent.run.liveness" | "agent.wait.end" => Vec::new(),
            "agent.tool.start" => vec![("tool", json!("edit")), ("operation_id", unique("op"))],
            "agent.tool.end" => vec![
                ("tool", json!("edit")),
                ("operation_id", unique("op")),
                ("result", json!("ok")),
            ],
            "agent.wait.start" => vec![("reason", json!("approval"))],
            "artifact.change" => vec![("category", json!("source"))],
            "terminal.run.start" => vec![("operation_id", unique("op"))],
            "terminal.run.end" => vec![
                ("operation_id", unique("op")),
                ("status", json!("ok")),
                ("category", json!("test")),
            ],
            "test.result" | "build.result" => {
                vec![("outcome", json!("pass")), ("broad", json!(false))]
            }
            "preview.activity" | "research.activity" => {
                vec![
                    ("surface", json!("preview")),
                    ("interaction", json!("view")),
                ]
            }
            "git.commit" | "git.push" | "ci.result" => vec![("reference", unique("ref"))],
            "source.health" => vec![("capabilities", json!([]))],
            "project.mapping" => vec![("mapping_version", json!(1)), ("action", json!("bind"))],
            _ => Vec::new(),
        };
        list
    }
}

/// Which actor may report which event type, per the envelope rules.
fn actor_of(kind: &str) -> &'static str {
    match kind {
        "human.activity.span" | "human.intervention" => "human",
        "agent.run.start" | "agent.run.end" | "agent.tool.start" | "agent.tool.end"
        | "agent.wait.start" | "agent.wait.end" | "agent.run.liveness" => "agent",
        _ => "unknown",
    }
}

pub fn opaque(value: &str) -> Opaque {
    Opaque::new(value.to_owned()).expect("fixture ids fit")
}

pub fn events(list: &[Ev]) -> Vec<Event> {
    list.iter().map(Ev::build).collect()
}

pub fn trace(list: &[Ev]) -> Trace {
    Trace::new(&events(list))
}

/// A deterministic shuffle, so an order-invariance test fails only when the order mattered.
pub fn shuffled<T>(mut items: Vec<T>, seed: u64) -> Vec<T> {
    let mut state = seed;
    for last in (1..items.len()).rev() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        items.swap(last, (state >> 33) as usize % (last + 1));
    }
    items
}

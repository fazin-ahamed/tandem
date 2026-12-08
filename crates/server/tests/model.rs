// SPDX-License-Identifier: AGPL-3.0-only

//! A signed model all the way through: a synthetic dataset, the server's own feature export, calibration and
//! signing, loading, and the figures an owner then reads. The tree is `testdata/synthetic-tree.json`, trained by
//! `research/train.py` on synthetic days. It shows the pipeline works. It says nothing about real work.

mod common;

use axum::Router;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_manifest::SigningKey;
use tandem_manifest::sign::TrustedKey;
use tandem_research::bundle::{Evidence, Mode};
use tandem_research::release_model::{Release, package};
use tandem_research::{dataset, synthetic};
use tandem_server::models::{Models, Source};
use tandem_server::{AppState, Config, MIGRATOR, app, export};
use uuid::Uuid;

const HOUR: i64 = 3_600_000;

struct Bundle {
    root: tempfile::TempDir,
    release: String,
    manifest: String,
}

impl Bundle {
    fn source(&self, allow_synthetic: bool) -> Source {
        Source {
            dir: self.root.path().join("bundle"),
            trust: self.root.path().join("trust.json"),
            allow_synthetic,
        }
    }
}

/// Any `evidence` but synthetic only relabels the synthetic rows, to reach the checks such a model would meet.
fn trained(evidence: Evidence) -> Bundle {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    synthetic::write(&data, 7, 10, 2).unwrap();
    let rows_path = root.path().join("rows.jsonl");
    assert!(export::features(&data, &rows_path).unwrap() > 100);
    let (mut header, rows) = dataset::read_rows(&rows_path).unwrap();
    header.data = evidence;
    let key = SigningKey::from_bytes(&[9; 32]);
    let trust = [TrustedKey {
        key_id: key.key_id(),
        public_key: key.verifying_key().to_hex(),
        label: "test".into(),
        valid_from_ms: 0,
        valid_until_ms: None,
        revoked_at_ms: None,
        replaced_by: None,
    }];
    std::fs::write(
        root.path().join("trust.json"),
        serde_json::to_vec(&trust).unwrap(),
    )
    .unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let report = package(
        &root.path().join("bundle"),
        &header,
        &rows,
        include_bytes!("../testdata/synthetic-tree.json"),
        &Release {
            name: "synthetic-test",
            modes: vec![Mode::Strict, Mode::DelegationInclusive],
            expires_at_ms: now + 24 * HOUR,
            created_at_ms: now,
        },
        &key,
    )
    .unwrap();
    // The held-out synthetic builders are ones the tree never saw.
    assert!(report.delegated.recall.unwrap() > 0.9, "{report:?}");
    assert!(report.human.precision.unwrap() > 0.9, "{report:?}");
    let loaded = tandem_research::bundle::load(
        &root.path().join("bundle"),
        &tandem_manifest::TrustStore::from_keys(trust).unwrap(),
        now,
    )
    .unwrap();
    Bundle {
        root,
        release: loaded.release.fingerprint().to_string(),
        manifest: report.manifest_digest,
    }
}

fn harness(db: PgPool, models: Models) -> Harness {
    let mut state = AppState::new(
        db,
        Config::new(ORIGIN, tandem_engine::Policy::strict()).unwrap(),
    );
    state.models = models;
    let routes: Router = app(state.clone());
    Harness { state, app: routes }
}

/// A prompt, a lock, thirty minutes of agent work, an unlock and a check.
fn delegated(events: &mut Events, project: Uuid, start: i64, task: &str) -> Vec<Value> {
    let run = format!("run-{task}");
    let tagged = |mut event: Value, running: bool| {
        event["root_task_id"] = json!(task);
        if running {
            event["run_id"] = json!(run);
        }
        event
    };
    let mut out = vec![tagged(
        events.event(
            start,
            "human.prompt.submit",
            "human",
            Some(project),
            json!({"turn_id": task}),
        ),
        false,
    )];
    out.push(events.event(
        start + 20_000,
        "presence.change",
        "unknown",
        None,
        json!({"state": "lock"}),
    ));
    out.push(tagged(
        events.event(
            start + M,
            "agent.run.start",
            "agent",
            Some(project),
            json!({"harness": "claude"}),
        ),
        true,
    ));
    for minute in 2..31 {
        out.push(tagged(
            events.event(
                start + minute * M,
                "agent.run.liveness",
                "agent",
                Some(project),
                json!({}),
            ),
            true,
        ));
    }
    out.push(tagged(
        events.event(
            start + 31 * M,
            "agent.run.end",
            "agent",
            Some(project),
            json!({"status": "completed"}),
        ),
        true,
    ));
    out.push(events.event(
        start + 33 * M,
        "presence.change",
        "unknown",
        None,
        json!({"state": "unlock"}),
    ));
    out.push(tagged(
        events.event(
            start + 34 * M,
            "test.result",
            "human",
            Some(project),
            json!({"outcome": "pass"}),
        ),
        false,
    ));
    out
}

async fn send(h: &Harness, device: &Auth, batch: Vec<Value>) {
    let sent = h
        .post("/api/v1/events/batch", device, json!({"events": batch}))
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    assert!(
        statuses(&sent).iter().all(|s| s == "accepted"),
        "{}",
        sent.body
    );
    h.drain().await;
}

async fn read(h: &Harness, member: &Auth, now: i64) -> Value {
    let reply = h
        .get(
            &format!(
                "/api/v1/experimental/time?from={}&to={}",
                iso(now - 12 * HOUR),
                iso(now + HOUR)
            ),
            member,
        )
        .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.body
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_signed_synthetic_model_decides_the_shadow_figures_and_nothing_official(db: PgPool) {
    let bundle = trained(Evidence::Synthetic);
    let models = Models::from_source(bundle.source(true));
    models.refresh(&db).await.unwrap();
    let h = harness(db.clone(), models);
    let member = h.sign_in("ada").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let mut batch = vec![events.typing(now - 4 * HOUR, 20 * M, project)];
    batch.extend(delegated(&mut events, project, now - 3 * HOUR, "task-1"));
    send(&h, &device, batch).await;

    let body = read(&h, &member, now).await;
    let learned = &body["learned"]["release"];
    assert_eq!(learned["learned_model"], json!(true), "{body}");
    assert_eq!(learned["synthetic_model"], json!(true));
    assert_eq!(learned["release_digest"], json!(bundle.release));
    assert_eq!(body["learned"]["delegated_milliseconds"], json!(0));

    let delegation = &body["delegated"];
    assert_eq!(delegation["policy_id"], json!("learned-delegated-v1"));
    assert_eq!(delegation["release_digest"], json!(bundle.release));
    assert_eq!(delegation["synthetic_model"], json!(true));
    let minutes = delegation["delegated_milliseconds"].as_i64().unwrap() / M;
    assert!((20..=31).contains(&minutes), "{body}");

    // The official figure is what a server without any model computes, to the millisecond.
    let plain = harness(db.clone(), Models::default());
    let without = read(&plain, &plain.sign_in("ada").await, now).await;
    assert_eq!(
        without["strict"]["total_milliseconds"],
        body["strict"]["total_milliseconds"]
    );
    assert_eq!(without["delegated"], Value::Null);
    assert_eq!(body["official"], json!(false));

    // Asking again computes nothing new; new evidence does.
    assert_eq!(h.state.experimental.delegated.len(), 1);
    assert_eq!(read(&h, &member, now).await["delegated"], body["delegated"]);
    send(
        &h,
        &device,
        delegated(&mut events, project, now - 2 * HOUR, "task-2"),
    )
    .await;
    let after = read(&h, &member, now).await;
    assert!(
        after["delegated"]["delegated_milliseconds"]
            .as_i64()
            .unwrap()
            > body["delegated"]["delegated_milliseconds"]
                .as_i64()
                .unwrap()
                + 15 * M,
        "{after}"
    );
}

/// A model loaded after the events arrived reaches an owner's stored figure when they look, and only theirs.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_new_release_recomputes_only_members_who_look(db: PgPool) {
    let plain = harness(db.clone(), Models::default());
    let now = chrono::Utc::now().timestamp_millis();
    let mut members = Vec::new();
    for handle in ["ada", "grace"] {
        let member = plain.sign_in(handle).await;
        let (device, device_id) = plain.pair(&member).await;
        let project = plain.project(&device, "Orchard").await;
        let mut events = Events {
            device: device_id,
            sequence: 0,
        };
        let batch = vec![events.typing(now - 2 * HOUR, 20 * M, project)];
        send(&plain, &device, batch).await;
        members.push(member);
    }
    let bundle = trained(Evidence::Synthetic);
    let models = Models::from_source(bundle.source(true));
    models.refresh(&db).await.unwrap();
    let h = harness(db.clone(), models);
    let ada = h.sign_in("ada").await;
    let before = read(&h, &ada, now).await;
    assert_eq!(before["learned"]["release"]["learned_model"], json!(false));
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM dirty_users")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(waiting, 1);
    h.drain().await;
    let after = read(&h, &ada, now).await;
    assert_eq!(
        after["learned"]["release"]["release_digest"],
        json!(bundle.release)
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_server_refuses_models_it_has_no_authority_to_serve(db: PgPool) {
    let synthetic = trained(Evidence::Synthetic);
    let models = Models::from_source(synthetic.source(false));
    let refused = models.refresh(&db).await.unwrap_err().to_string();
    assert!(refused.contains("representative"), "{refused}");
    assert!(models.current().is_none());

    // One person's labels are no more fit for a deployment than made-up ones: both need the operator to say so.
    let personal = trained(Evidence::Personal);
    let models = Models::from_source(personal.source(false));
    assert!(models.refresh(&db).await.is_err());
    assert!(models.current().is_none());
    let models = Models::from_source(personal.source(true));
    models.refresh(&db).await.unwrap();
    assert!(!models.current().unwrap().representative());

    // A trusted signature is not enough for a model that claims real data: the registry must point at it.
    let real = trained(Evidence::Representative);
    let models = Models::from_source(real.source(false));
    let refused = models.refresh(&db).await.unwrap_err().to_string();
    assert!(refused.contains("registry"), "{refused}");
    assert!(models.current().is_none());
    sqlx::query(
        "INSERT INTO release_pointers (id, artifact_digest, estimator_version, policy_digest, revision,
             promoted_at_ms) VALUES (1, $1, 'test', $1, 0, 0)",
    )
    .bind(&real.manifest)
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(
        models.refresh(&db).await.unwrap(),
        Some(real.manifest.clone())
    );
    // Taking the files away takes the model out of service rather than keeping the old one.
    std::fs::remove_file(real.root.path().join("bundle/model.json")).unwrap();
    assert!(models.refresh(&db).await.is_err());
    assert!(models.current().is_none());
}

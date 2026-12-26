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
            members: Vec::new(),
        }
    }
}

/// Any `evidence` but synthetic only relabels the synthetic rows, to reach the checks such a model would meet.
fn trained(evidence: Evidence) -> Bundle {
    trained_for(evidence, vec![Mode::Strict, Mode::DelegationInclusive])
}

fn trained_for(evidence: Evidence, modes: Vec<Mode>) -> Bundle {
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
            modes,
            expires_at_ms: now + 24 * HOUR,
            created_at_ms: now,
        },
        &key,
    )
    .unwrap();
    // The held-out synthetic builders are ones the tree never saw. The days are ambiguous on purpose and this
    // tree learned from six builders, so these only say it learned something.
    assert!(report.delegated.recall.unwrap() > 0.5, "{report:?}");
    assert!(report.human.precision.unwrap() > 0.7, "{report:?}");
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
async fn agent_history_uses_a_verified_strict_specialist_until_revoked(db: PgPool) {
    let primary = trained(Evidence::Synthetic);
    let agent = trained_for(Evidence::Synthetic, vec![Mode::Strict]);
    assert_ne!(primary.release, agent.release);
    let path = primary.root.path().join("agent-only");
    std::fs::rename(agent.source(true).dir, &path).unwrap();
    let models = Models::from_source(primary.source(true));
    models.refresh(&db).await.unwrap();
    let h = harness(db.clone(), models.clone());
    let member = h.sign_in("ada").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let mut batch = delegated(&mut events, project, now - 3 * HOUR, "task-1");
    batch.retain(|e| e["actor"] == "agent" || e["event_type"] == "human.prompt.submit");
    send(&h, &device, batch).await;
    let body = read(&h, &member, now).await;
    assert_eq!(
        body["learned"]["release"]["release_digest"],
        json!(agent.release)
    );
    assert_eq!(body["delegated"]["release_digest"], json!(primary.release));
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM dirty_users")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(waiting, 0);
    std::fs::write(path.join("model.json"), b"{}").unwrap();
    models.refresh(&db).await.unwrap();
    read(&h, &member, now).await;
    h.drain().await;
    let body = read(&h, &member, now).await;
    assert_eq!(
        body["learned"]["release"]["release_digest"],
        json!(primary.release)
    );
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

    let path = "/api/v1/me/time-feedback";
    assert_eq!(h.get(path, &member).await.status, 403);
    assert_eq!(h.get(path, &device).await.status, 403);
    sqlx::query("INSERT INTO learning_members(user_id,joined_at) SELECT id,now()-interval '1 day' FROM users WHERE handle='ada'").execute(&db).await.unwrap();
    let review = h.get(path, &member).await;
    let at = review.body["starts"][0]
        .as_i64()
        .expect("closed model window");
    let answer = json!({"start_ms":at,"minutes":4,"release":review.body["release"]}).to_string();
    assert_eq!(
        h.send("PUT", path, &member, answer.clone()).await.status,
        204
    );
    assert_eq!(h.send("PUT", path, &member, answer).await.status, 409);
    sqlx::raw_sql("INSERT INTO users(id,handle)
            SELECT (lpad(to_hex(i),2,'0')||repeat('0',30))::uuid,'fixture'||i FROM generate_series(1,40) i;
        INSERT INTO learning_members(user_id) SELECT id FROM users WHERE handle LIKE 'fixture%';")
        .execute(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO time_reviews SELECT id, i*600000,$1,300000,120000,4
        FROM users CROSS JOIN generate_series(1,4) i WHERE handle LIKE 'fixture%'",
    )
    .bind(&bundle.release)
    .execute(&db)
    .await
    .unwrap();
    tandem_server::time_learning::fit(&db).await.unwrap();
    let calibrated = read(&h, &member, now).await;
    assert_eq!(calibrated["strict"], body["strict"]);
    assert_eq!(
        calibrated["calibrated_time"]["original_ms"],
        body["learned"]["human_milliseconds"]
    );
    let ada_in_test: bool =
        sqlx::query_scalar("SELECT get_byte(uuid_send(id),0)%4=0 FROM users WHERE handle='ada'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        calibrated["calibrated_time"]["test_windows"],
        40 + i32::from(ada_in_test)
    );

    let mut lock = db.begin().await.unwrap();
    sqlx::query("LOCK time_review_scores IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let delayed = tokio::time::timeout(std::time::Duration::from_secs(5), read(&h, &member, now))
        .await
        .expect("calibration lock must not stall the original estimate");
    lock.rollback().await.unwrap();
    assert!(delayed["calibrated_time"].is_null());
    assert_eq!(delayed["learned"], body["learned"]);

    // The official figure is what a server without any model computes, to the millisecond.
    let plain = harness(db.clone(), Models::default());
    let without = read(&plain, &plain.sign_in("ada").await, now).await;
    assert_eq!(
        without["strict"]["total_milliseconds"],
        body["strict"]["total_milliseconds"]
    );
    assert_eq!(without["delegated"], Value::Null);
    assert_eq!(body["official"], json!(false));

    // The cache cutoff advances on the minute even for identical evidence.
    // Check that timestamp against the clock, and compare every other field exactly.
    assert_eq!(h.state.experimental.delegated.len(), 1);
    let mut repeated = read(&h, &member, now).await["delegated"].clone();
    let cutoff = |ms: i64| ms - ms.rem_euclid(M);
    let stamp = |v: &Value| {
        chrono::DateTime::parse_from_rfc3339(v["as_of"].as_str().unwrap())
            .unwrap()
            .timestamp_millis()
    };
    let first = stamp(&body["delegated"]);
    let last = stamp(&repeated);
    assert_eq!(first, cutoff(first));
    assert_eq!(last, cutoff(last));
    assert!(
        cutoff(now) <= first
            && first <= last
            && last <= cutoff(chrono::Utc::now().timestamp_millis())
    );
    repeated["as_of"] = body["delegated"]["as_of"].clone();
    assert_eq!(repeated, body["delegated"]);
    assert_eq!(h.state.experimental.delegated.len(), 1);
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
    // Even then it serves only the members named for it.
    let models = Models::from_source(personal.source(true));
    let refused = models.refresh(&db).await.unwrap_err().to_string();
    assert!(refused.contains("named"), "{refused}");
    let (owner, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let models = Models::from_source(Source {
        members: vec![owner],
        ..personal.source(true)
    });
    models.refresh(&db).await.unwrap();
    assert!(!models.serving(owner).unwrap().representative());
    assert!(models.serving(other).is_none());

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

/// A server whose published figure a model estimates, over an account the strict rules had already counted.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_model_can_set_the_published_figure_and_is_named_when_it_does(db: PgPool) {
    let strict = harness(db.clone(), Models::default());
    let member = strict.sign_in("switched").await;
    let (device, device_id) = strict.pair(&member).await;
    let project = strict.project(&device, "app").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    let start = recent(180);
    // A prompt every few minutes with nothing recorded between them.
    let batch: Vec<Value> = (0..12)
        .map(|n| {
            events.event(
                start + n * 4 * M,
                "human.prompt.submit",
                "human",
                Some(project),
                json!({"turn_id": format!("t{n}")}),
            )
        })
        .collect();
    send(&strict, &device, batch).await;
    let path = format!(
        "/api/v1/time?from={}&to={}",
        iso(recent(240)),
        iso(recent(-5))
    );
    let before = strict.get(&path, &member).await.body;
    assert_eq!(before["policy_id"], "strict-v1");

    let bundle = trained(Evidence::Synthetic);
    let models = Models::from_source(bundle.source(true));
    models.refresh(&db).await.unwrap();
    // A model nobody approved sets nothing, whatever policy the server was told to publish.
    let mut state = AppState::new(
        db.clone(),
        Config::new(ORIGIN, tandem_engine::Policy::model()).unwrap(),
    );
    state.models = models.clone();
    let refused = Harness {
        app: app(state.clone()),
        state,
    };
    assert_eq!(
        tandem_server::reconcile::queue_unpublished(&refused.state)
            .await
            .unwrap(),
        1
    );
    refused.drain().await;
    let unapproved = refused.get(&path, &member).await.body;
    assert_eq!(
        unapproved["metric_definition"],
        "human_productive_time_estimate"
    );
    assert_eq!(
        unapproved["total_milliseconds"],
        before["total_milliseconds"]
    );
    let methods = refused.get("/api/v1/auth/methods", &member).await.body;
    assert_eq!(methods["model_estimated"], false);

    let mut config = Config::new(ORIGIN, tandem_engine::Policy::model()).unwrap();
    config.unapproved_official = true;
    let mut state = AppState::new(db.clone(), config);
    state.models = models;
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    let mut tx = db.begin().await.unwrap();
    tandem_server::reconcile::recompute(&h.state, &mut tx, user)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let after = h.get(&path, &member).await.body;
    assert_eq!(after["policy_id"], "model-v1", "{after}");
    assert_eq!(after["metric_definition"], "model_estimated_human_time");
    assert!(
        after["estimator_version"]
            .as_str()
            .unwrap()
            .contains("model"),
        "{after}"
    );
    assert_ne!(
        after["total_milliseconds"], before["total_milliseconds"],
        "the model decided it"
    );
    // Partial credit stays spread over its interval, so any cut of the range adds back to the whole exactly.
    let partial: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM credit_spans WHERE policy_id = 'model-v1' AND weight_ppm < 1000000",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(partial > 0, "the model counted part of some interval");
    let whole = after["total_milliseconds"].as_i64().unwrap();
    for cut in [start + 90_000, start + 17 * M + 1_000, start + 30 * M] {
        let mut parts = 0;
        for (from, to) in [(recent(240), cut), (cut, recent(-5))] {
            let path = format!("/api/v1/time?from={}&to={}", iso(from), iso(to));
            parts += h.get(&path, &member).await.body["total_milliseconds"]
                .as_i64()
                .unwrap();
        }
        assert_eq!(parts, whole, "cut at {cut}");
    }
    let methods = h.get("/api/v1/auth/methods", &member).await.body;
    assert_eq!(methods["model_estimated"], true);
    assert_eq!(methods["model_synthetic"], true);
    // The strict figure is still there to switch back to.
    let kept: i64 =
        sqlx::query_scalar("SELECT count(*) FROM current_ledgers WHERE policy_id = 'strict-v1'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(kept, 1);

    // With no model to ask, the same policy publishes what the rules count, and says that is what it is.
    let bare = harness(db.clone(), Models::default());
    let mut state = bare.state.clone();
    state.config =
        std::sync::Arc::new(Config::new(ORIGIN, tandem_engine::Policy::model()).unwrap());
    let mut tx = db.begin().await.unwrap();
    tandem_server::reconcile::recompute(&state, &mut tx, user)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let rules = h.get(&path, &member).await.body;
    assert_eq!(rules["metric_definition"], "human_productive_time_estimate");
    assert_eq!(rules["total_milliseconds"], before["total_milliseconds"]);
}

/// Switching the published policy must not lose history whose raw events are already gone.
#[sqlx::test(migrator = "MIGRATOR")]
async fn history_frozen_under_the_strict_rules_survives_the_switch(db: PgPool) {
    let strict = harness(db.clone(), Models::default());
    let member = strict.sign_in("long-standing").await;
    let (device, device_id) = strict.pair(&member).await;
    let project = strict.project(&device, "app").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    send(
        &strict,
        &device,
        vec![events.typing(recent(180), M, project)],
    )
    .await;
    let path = format!(
        "/api/v1/time?from={}&to={}",
        iso(recent(240)),
        iso(recent(-5))
    );
    let before = strict.get(&path, &member).await.body;
    assert_eq!(before["total_seconds"], 60, "{before}");
    // As retention leaves an old account: frozen, with the events gone.
    sqlx::query("INSERT INTO retention (user_id, frozen_before_ms) SELECT id, $1 FROM users")
        .bind(recent(60))
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM events")
        .execute(&db)
        .await
        .unwrap();

    let state = AppState::new(
        db.clone(),
        Config::new(ORIGIN, tandem_engine::Policy::model()).unwrap(),
    );
    let h = Harness {
        app: app(state.clone()),
        state,
    };
    let after = h.get(&path, &member).await.body;
    assert_eq!(after["policy_id"], "model-v1", "{after}");
    assert_eq!(after["total_seconds"], 60, "{after}");
}

/// Half of an hour is half of each half hour, never all of the first one.
#[sqlx::test(migrator = "MIGRATOR")]
async fn partial_credit_is_read_in_proportion_to_the_part_asked_for(db: PgPool) {
    let h = harness(db.clone(), Models::default());
    let member = h.sign_in("weighted").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "app").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    send(&h, &device, vec![events.typing(recent(180), M, project)]).await;
    // Whole seconds, which is all a request can name.
    let start = recent(120) / 1000 * 1000;
    let path = |from, to| format!("/api/v1/time?from={}&to={}", iso(from), iso(to));
    // Seeds one hour at half weight into the current revision, in place of what was counted.
    h.get(&path(start, start + HOUR), &member).await;
    sqlx::query("UPDATE credit_chunk_spans SET span = int8range($1, $2), weight_ppm = 500000")
        .bind(start)
        .bind(start + HOUR)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM dirty_users")
        .execute(&db)
        .await
        .unwrap();
    for half in [start, start + HOUR / 2] {
        let body = h.get(&path(half, half + HOUR / 2), &member).await.body;
        assert_eq!(body["total_seconds"], 900, "{body}");
    }
    for (a, b, c) in [(start, start + HOUR, 999_999), (start + 1, start + 7, 3)] {
        let ms: i64 =
            sqlx::query_scalar("SELECT credit_ms(int8range($1, $2), $3, int8range($4, $5))")
                .bind(start)
                .bind(start + HOUR)
                .bind(c as i32)
                .bind(a)
                .bind(b)
                .fetch_one(&db)
                .await
                .unwrap();
        let whole = tandem_engine::Span::new(start, start + HOUR);
        assert_eq!(
            ms,
            tandem_engine::share_ms(whole, c, tandem_engine::Span::new(a, b)),
            "the database and the engine share by one rule"
        );
    }
}

/// A policy that was off for a while takes the rules' history for that stretch, and its own for the rest.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_policy_switched_back_on_keeps_what_the_rules_counted_meanwhile(db: PgPool) {
    let strict = harness(db.clone(), Models::default());
    let member = strict.sign_in("returning").await;
    let (device, device_id) = strict.pair(&member).await;
    let project = strict.project(&device, "app").await;
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    let model = AppState::new(
        db.clone(),
        Config::new(ORIGIN, tandem_engine::Policy::model()).unwrap(),
    );
    let recount = async |state: &AppState| {
        let mut tx = db.begin().await.unwrap();
        tandem_server::reconcile::recompute(state, &mut tx, user)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    // The policy was published once, long ago, then switched off.
    recount(&model).await;
    sqlx::query("UPDATE current_ledgers SET input_cutoff_ms = $1 WHERE policy_id = 'model-v1'")
        .bind(recent(200))
        .execute(&db)
        .await
        .unwrap();
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    send(
        &strict,
        &device,
        vec![events.typing(recent(180), M, project)],
    )
    .await;
    recount(&strict.state).await;
    // Retention freezes that stretch and removes its events.
    sqlx::query("INSERT INTO retention (user_id, frozen_before_ms) VALUES ($1, $2)")
        .bind(user)
        .bind(recent(60))
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM events")
        .execute(&db)
        .await
        .unwrap();
    recount(&model).await;
    let kept: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(credit_ms(s.span, s.weight_ppm, s.span)), 0)::bigint FROM credit_spans s
         JOIN current_ledgers c USING (user_id, policy_id, revision) WHERE s.policy_id = 'model-v1'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(kept, M);
}

/// What the training cycle's last step runs: a candidate it made, loaded as a server would, reading one held-out
/// day of made-up events in shadow. Skipped unless the cycle names its files.
///
/// `TANDEM_CANDIDATE_BUNDLE`, `_TRUST` and `_EVENTS`, all set together. It prints the release digest it served.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "run by research/cycle.py"]
async fn a_cycle_candidate_is_served_in_shadow_and_changes_nothing_official(db: PgPool) {
    let Ok(dir) = std::env::var("TANDEM_CANDIDATE_BUNDLE") else {
        return;
    };
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let models = Models::from_source(Source {
        dir: dir.into(),
        trust: var("TANDEM_CANDIDATE_TRUST").into(),
        allow_synthetic: true,
        members: Vec::new(),
    });
    models.refresh(&db).await.unwrap();
    let h = harness(db.clone(), models);
    let member = h.sign_in("ada").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Orchard").await;

    // The day's own events, moved to end an hour ago and pointed at this device and project.
    let mut events: Vec<Value> = std::fs::read_to_string(var("TANDEM_CANDIDATE_EVENTS"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let now = chrono::Utc::now().timestamp_millis();
    let last = events
        .iter()
        .map(|e| e["occurred_at_ms"].as_i64().unwrap())
        .max()
        .unwrap();
    let shift = now - HOUR - last;
    for (n, event) in events.iter_mut().enumerate() {
        event["occurred_at_ms"] = json!(event["occurred_at_ms"].as_i64().unwrap() + shift);
        event["device_id"] = json!(device_id);
        event["sequence"] = json!(n as u64 + 1);
        event["event_id"] = json!(Uuid::from_u128(0xc0de_0000 + n as u128));
        if event.get("project_id").is_some() {
            event["project_id"] = json!(project);
        }
    }
    let first = events[0]["occurred_at_ms"].as_i64().unwrap();
    for chunk in events.chunks(200) {
        send(&h, &device, chunk.to_vec()).await;
    }

    let body = read_between(&h, &member, first - HOUR, now + HOUR).await;
    assert_eq!(body["official"], json!(false), "{body}");
    assert_eq!(body["learned"]["release"]["learned_model"], json!(true));
    let release = body["learned"]["release"]["release_digest"]
        .as_str()
        .unwrap();
    assert_eq!(release.len(), 64, "{body}");
    assert_eq!(body["delegated"]["release_digest"], json!(release));
    assert_eq!(
        body["delegated"]["policy_id"],
        json!("learned-delegated-v1")
    );

    // A server with no model counts the same official time, to the millisecond.
    let plain = harness(db.clone(), Models::default());
    let without = read_between(
        &plain,
        &plain.sign_in("ada").await,
        first - HOUR,
        now + HOUR,
    )
    .await;
    assert_eq!(
        without["strict"]["total_milliseconds"],
        body["strict"]["total_milliseconds"]
    );
    println!(
        "shadow: release {release} strict {} ms, model human {} ms, model delegated {} ms",
        body["strict"]["total_milliseconds"],
        body["learned"]["human_milliseconds"],
        body["delegated"]["delegated_milliseconds"]
    );
}

async fn read_between(h: &Harness, member: &Auth, from: i64, to: i64) -> Value {
    let reply = h
        .get(
            &format!(
                "/api/v1/experimental/time?from={}&to={}",
                iso(from),
                iso(to)
            ),
            member,
        )
        .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.body
}

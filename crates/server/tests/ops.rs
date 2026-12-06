// SPDX-License-Identifier: AGPL-3.0-only
//! The operator surface: `/api/v1/ops/` opens to nobody until the deployment names its operators, answers with
//! aggregates and registry rows only, and holds one switch that pauses research and nothing else.
//!
//! Two rules hold this page together. A page is not a permission, so every route checks the handle itself
//! rather than trusting the dashboard to hide it. And an operator is not a participant: the answer to "how is
//! the machine running" never contains whose machine it is, so each response is passed through the same
//! person-free rule the research registry uses, and checked for handles and identifiers besides.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_research::privacy::check_person_free;
use tandem_research::registry::{
    self, HistoryEntry, NewCandidate, NewCounterexample, NewCycle, NewSourceCapability,
};
use tandem_research::{DAILY_CASES, DAILY_CPU_MS};
use tandem_server::MIGRATOR;
use tandem_server::ops::NOTICE;
use tandem_server::shadow::{METRIC_DEFINITION, POLICY_ID};
use uuid::Uuid;

/// A string that exists in exactly one place: inside a counterexample's reproduction fixture. If it shows up in
/// an operator answer, the page is leaking the case it was meant to summarize.
const CANARY: &str = "the-actor-typed-a-secret-into-this-file";
const HOUR: i64 = 3_600_000;

fn digest(c: char) -> String {
    format!("sha256:{}", c.to_string().repeat(64))
}

fn ago(hours: i64) -> i64 {
    chrono::Utc::now().timestamp_millis() - hours * HOUR
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The research program's own rows: one candidate, one open counterexample with a fixture, one source
/// capability, one queued cycle, and a pointer that got rolled back.
async fn seed_research(db: &PgPool) {
    registry::insert_candidate(
        db,
        &NewCandidate {
            id: Uuid::new_v4(),
            artifact_digest: digest('a'),
            config_digest: digest('c'),
            parent_id: None,
            generated_by: "rule_search".into(),
            declared_class: "C1".into(),
            config: json!({ "rule": "overlap_merge", "max_gap_ms": 900_000 }),
            capabilities: vec!["read_observations".into()],
            research_cycle_id: None,
            policy_id: "tandem-credit-v3".into(),
            engine_version: "3.1.0".into(),
        },
    )
    .await
    .unwrap();

    registry::file_counterexample(
        db,
        &NewCounterexample {
            id: Uuid::new_v4(),
            failure_digest: digest('f'),
            signature: "credit_overcount".into(),
            reproduction: json!({
                "seed": 7,
                "family": "offline_sync",
                "generator_version": "3.1.0",
                "note": CANARY,
            }),
            minimized: true,
            split: "development".into(),
            cycle_id: None,
            expires_at_ms: ago(-24 * 60),
        },
    )
    .await
    .unwrap();

    registry::record_source_capability(
        db,
        &NewSourceCapability {
            id: Uuid::new_v4(),
            source_kind: "wakatime_compat".into(),
            contract_version: "v2".into(),
            supported_fields: vec!["identity".into(), "project".into(), "type".into()],
            availability: "available".into(),
            assertion_origin: "provider_authenticated".into(),
            grant_id: None,
            reason_code: "provider_confirmed".into(),
            observed_at_ms: ago(1),
        },
    )
    .await
    .unwrap();

    registry::enqueue_cycle(
        db,
        &NewCycle {
            id: Uuid::new_v4(),
            parent_id: None,
            objective: "integrity".into(),
            band: "integrity".into(),
            seed: 11,
            selection: json!({ "families": ["offline_sync"], "dataset": digest('7') }),
            baseline_digest: digest('8'),
            policy_digest: digest('9'),
            engine_version: "3.1.0".into(),
            schema_version: 1,
            budget_cpu_ms: 60_000,
            budget_cases: 8,
        },
    )
    .await
    .unwrap();

    // One published epoch, open-ended: the operator page reports which definition is in force, and a range that
    // never crosses a boundary stays answerable.
    sqlx::query(
        "INSERT INTO policy_epochs (id, policy_id, valid_from_ms, valid_to_ms, metric_definition,
                policy_digest, aggregable, approved_at)
         VALUES ($1, 'strict-v1', 0, NULL, 'human_productive_time_estimate', $2, false, now())",
    )
    .bind(Uuid::new_v4())
    .bind(digest('2'))
    .execute(db)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO release_pointers (id, artifact_digest, estimator_version, policy_digest, approval_id,
                revision, previous_artifact_digest, promoted_at_ms)
         VALUES (1, $1, '3.0.1', $2, NULL, 0, $3, $4)",
    )
    .bind(digest('3'))
    .bind(digest('2'))
    .bind(digest('1'))
    .bind(ago(5))
    .execute(db)
    .await
    .unwrap();

    registry::append_history(
        db,
        &HistoryEntry {
            action: "rollback".into(),
            from_artifact_digest: Some(digest('1')),
            to_artifact_digest: digest('3'),
            estimator_version: "3.0.1".into(),
            policy_digest: digest('2'),
            approval_id: None,
            pointer_revision: 0,
            reason_code: "invariant_failure".into(),
            effective_epoch_ms: ago(5),
        },
    )
    .await
    .unwrap();
}

/// Two signed-in people, one of them the operator, plus a device, a project and a device key for an app.
async fn seeded(db: &PgPool) -> (Harness, Auth, Auth, Uuid, Events) {
    let h = Harness::operators(db.clone(), &["keeper-one"]);
    let keeper = h.sign_in("keeper-one").await;
    let (device, device_id) = h.pair(&keeper).await;
    let project = h.project(&device, "Orchard").await;
    let events = Events {
        device: device_id,
        sequence: 0,
    };
    (h, keeper, device, project, events)
}

async fn send_typing(h: &Harness, device: &Auth, events: &mut Events, project: Uuid, minutes: i64) {
    let reply = h
        .post(
            "/api/v1/events/batch",
            device,
            json!({"events": [events.typing(ago(1), minutes * M, project)]}),
        )
        .await;
    assert!(reply.status.is_success(), "{}", reply.body);
}

/// Everything a hold is supposed to leave alone, in one comparable document.
async fn snapshot(db: &PgPool) -> Value {
    let cycles = sqlx::query_as::<_, (String, i16, bool, bool)>(
        "SELECT state, attempts, cancelled, lease_until IS NOT NULL FROM research_cycles ORDER BY id",
    )
    .fetch_all(db)
    .await
    .unwrap();
    let scheduler = sqlx::query_as::<_, (bool, bool, i16, Option<i64>, Option<i16>)>(
        "SELECT operator_hold, auto_hold, consecutive_health_failures, observed_queue_delay_ms,
                observed_storage_used_pct
         FROM research_scheduler WHERE id = 1",
    )
    .fetch_one(db)
    .await
    .unwrap();
    let history: i64 = sqlx::query_scalar("SELECT count(*) FROM release_history")
        .fetch_one(db)
        .await
        .unwrap();
    let cycles: Vec<Value> = cycles
        .iter()
        .map(|(state, attempts, cancelled, leased)| json!([state, attempts, cancelled, leased]))
        .collect();
    json!({
        "cycles": cycles,
        "scheduler": json!([scheduler.0, scheduler.1, scheduler.2, scheduler.3, scheduler.4]),
        "history": history,
    })
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_deployment_that_names_no_operators_opens_nothing(db: PgPool) {
    let h = Harness::sweeping(db.clone());
    let member = h.sign_in("plain-one").await;
    let (device, _) = h.pair(&member).await;
    let token = authorize(
        &h,
        &member,
        "profile:read projects:read time:read measurements:create analytics:read evidence:read",
        None,
    )
    .await;

    for path in [
        "/api/v1/ops/health",
        "/api/v1/ops/coverage",
        "/api/v1/ops/research",
    ] {
        // No credential at all is the only 401 here. Every real one is refused on purpose, with 403.
        let anon = h.get(path, &Auth::default()).await;
        assert_eq!(
            (anon.status.as_u16(), anon.body["code"].clone()),
            (401, json!("unauthorized")),
            "{path}: {}",
            anon.body
        );
        for (who, caller) in [
            ("member", member.clone()),
            ("device", device.clone()),
            ("app", bearer(&token)),
        ] {
            let refused = h.get(path, &caller).await;
            assert_eq!(
                (refused.status.as_u16(), refused.body["code"].clone()),
                (403, json!("forbidden")),
                "{path} answered a {who} on a deployment with no operators: {}",
                refused.body
            );
            assert_eq!(refused.body["status"], 403, "{}", refused.body);
        }
    }

    // The switch is refused the same way, so a default deployment cannot be paused by whoever holds a session.
    let held = h
        .post("/api/v1/ops/research/hold", &member, json!({"hold": true}))
        .await;
    assert_eq!(
        (held.status.as_u16(), held.body["code"].clone()),
        (403, json!("forbidden")),
        "{}",
        held.body
    );
    let hold: bool =
        sqlx::query_scalar("SELECT operator_hold FROM research_scheduler WHERE id = 1")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(!hold, "a refused switch must not have moved");

    // The dashboard asks `me` before it offers the page, and the answer is no.
    let me = h.get("/api/v1/me", &member).await;
    assert_eq!(me.body["operator"], json!(false), "{}", me.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_named_operator_reads_the_machine_and_nobody_else_does(db: PgPool) {
    let (h, keeper, device, project, mut events) = seeded(&db).await;
    let plain = h.sign_in("plain-one").await;
    send_typing(&h, &device, &mut events, project, 40).await;
    seed_research(&db).await;
    h.drain().await;

    let token = authorize(&h, &keeper, "profile:read time:read", None).await;

    // A handle on the list is not a person: the name is checked against the session's own handle, so a member
    // who is not on it is refused, and so is any credential that is not a browser session.
    for path in [
        "/api/v1/ops/health",
        "/api/v1/ops/coverage",
        "/api/v1/ops/research",
    ] {
        let other = h.get(path, &plain).await;
        assert_eq!(
            (other.status.as_u16(), other.body["code"].clone()),
            (403, json!("forbidden")),
            "{path} answered a member who is not an operator: {}",
            other.body
        );
        for (who, caller) in [("device", device.clone()), ("app", bearer(&token))] {
            let refused = h.get(path, &caller).await;
            assert_eq!(
                (refused.status.as_u16(), refused.body["code"].clone()),
                (403, json!("forbidden")),
                "{path} answered a {who}, which is not a session: {}",
                refused.body
            );
        }
        let answer = h.get(path, &keeper).await;
        assert_eq!(answer.status, 200, "{path}: {}", answer.body);
        assert_eq!(answer.body["notice"], NOTICE, "{path}");
        assert!(answer.body["at"].as_str().is_some(), "{path}");
        // An operator page is read on a timer, so nothing between the two of us may keep its answer.
        assert_eq!(
            answer.headers[axum::http::header::CACHE_CONTROL],
            "no-store",
            "{path}"
        );
        check_person_free(path, &answer.body)
            .unwrap_or_else(|e| panic!("{path} answered with participant keys: {e}"));
    }

    let health = h.get("/api/v1/ops/health", &keeper).await.body;
    assert_eq!(
        keys(&health["ingest"]),
        "accounts_last_day,devices_seen_last_day,devices_total,events_last_day,events_last_hour,last_received_at,sign_ins_last_day",
        "the health page's ingest answer"
    );
    assert_eq!(
        keys(&health["reconcile"]),
        "last_pass_at,ledgers,oldest_due_at,open_chunks,queue_depth,queue_overdue,webhook_failed_last_day,webhook_pending",
        "the health page's reconcile answer"
    );
    assert_eq!(
        keys(&health["research"]),
        "completed_last_day,expired_leases,paused,queued,refused_last_day,running,sandbox_refusals_last_day",
        "the health page's research answer"
    );
    assert!(health["ingest"]["events_last_day"].as_i64().unwrap() >= 1);
    assert!(health["ingest"]["sign_ins_last_day"].as_i64().unwrap() >= 2);
    assert_eq!(health["ingest"]["accounts_last_day"].as_i64().unwrap(), 1);
    assert_eq!(health["reconcile"]["queue_depth"].as_i64().unwrap(), 0);
    assert!(health["reconcile"]["ledgers"].as_i64().unwrap() >= 1);
    assert_eq!(health["research"]["queued"].as_i64().unwrap(), 1);

    let coverage = h.get("/api/v1/ops/coverage", &keeper).await.body;
    let kinds: Vec<&str> = coverage["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["source_kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["wakatime_compat"], "{coverage}");
    assert_eq!(
        coverage["capabilities"][0]["available"].as_i64().unwrap(),
        1
    );
    assert_eq!(
        coverage["capabilities"][0]["contracts"].as_i64().unwrap(),
        1
    );
    assert!(coverage["capabilities"][0]["last_observed_at"].is_string());
    assert!(
        coverage["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["field"] == "project"),
        "{coverage}"
    );
    assert!(
        coverage["channels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["events_last_day"].as_i64().unwrap_or_default() >= 1),
        "the channel breakdown should count what arrived: {coverage}"
    );

    let research = h.get("/api/v1/ops/research", &keeper).await.body;
    assert_eq!(
        research["pointer"]["artifact_digest"].as_str(),
        Some(digest('3').as_str()),
        "{research}"
    );
    assert_eq!(
        research["pointer"]["previous_artifact_digest"].as_str(),
        Some(digest('1').as_str())
    );
    assert_eq!(research["history"][0]["action"], "rollback");
    assert_eq!(research["history"][0]["reason"], "invariant_failure");
    assert_eq!(research["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(research["candidates"][0]["declared_class"], "C1");
    assert_eq!(research["candidates"][0]["state"], "submitted");
    // A candidate nobody has run yet shows an empty gate rather than a pass.
    assert_eq!(research["candidates"][0]["gate"], Value::Null);
    assert_eq!(research["counterexamples"][0]["status"], "open");
    assert_eq!(research["counterexamples"][0]["split"], "development");
    assert_eq!(research["counterexamples"][0]["minimized"], json!(true));
    assert_eq!(
        research["counterexamples"][0]["failure_digest"],
        digest('f')
    );
    assert_eq!(research["quota"]["cpu_ms_ceiling"], json!(DAILY_CPU_MS));
    assert_eq!(research["quota"]["cases_ceiling"], json!(DAILY_CASES));
    assert_eq!(research["quota"]["cases_today"], json!(0));
    assert_eq!(research["switch"]["operator_hold"], json!(false));
    assert_eq!(research["switch"]["paused"], json!(false));
    assert_eq!(research["switch"]["automatic_hold"], Value::Null);

    // The estimator versions, which is the one place outside the owner's own experimental read where the shadow
    // policy is named, and it is named as an identity and a count rather than as anyone's figure.
    assert_eq!(research["estimators"].as_array().unwrap().len(), 1);
    assert_eq!(research["estimators"][0]["policy_id"], "strict-v1");
    assert_eq!(
        research["estimators"][0]["metric_definition"],
        "human_productive_time_estimate"
    );
    assert_eq!(research["estimators"][0]["aggregable"], json!(false));
    assert_eq!(research["estimators"][0]["valid_to"], Value::Null);
    let lane = &research["lane"];
    assert!(
        !lane.is_null(),
        "reconcile leaves a shadow lane: {research}"
    );
    assert_eq!(lane["policy_id"], POLICY_ID);
    assert_eq!(lane["metric_definition"], METRIC_DEFINITION);
    assert!(lane["revisions"].as_i64().unwrap() >= 1);
    assert_eq!(lane["covered_accounts"].as_i64().unwrap(), 1);
    assert!(lane["latest_at"].is_string());
    assert!(
        lane["statuses"].as_object().unwrap().keys().all(|k| [
            "supported",
            "limited",
            "conflicting",
            "unavailable"
        ]
        .contains(&k.as_str())),
        "the lane reports a closed vocabulary of statuses: {lane}"
    );
    assert!(
        !lane.to_string().contains("total_milliseconds")
            && !lane.to_string().contains("milliseconds"),
        "the shadow lane carries a figure, not a version: {lane}"
    );

    // The document says what these routes are, and says it the same way as the experimental route: a session and
    // nothing else. A program holding every scope cannot ask for this page.
    let doc = h
        .get("/api/v1/openapi.json", &Auth::default())
        .await
        .body
        .clone();
    let security = |path: &str, verb: &str| -> Vec<String> {
        doc["paths"][path][verb]["security"]
            .as_array()
            .map(|s| {
                s.iter()
                    .filter_map(|o| o.as_object().map(|m| m.keys().next().cloned()))
                    .flatten()
                    .collect()
            })
            .unwrap_or_default()
    };
    for path in [
        "/api/v1/ops/health",
        "/api/v1/ops/coverage",
        "/api/v1/ops/research",
    ] {
        assert_eq!(security(path, "get"), vec!["session".to_owned()], "{path}");
    }
    assert_eq!(
        security("/api/v1/ops/research/hold", "post"),
        vec!["session".to_owned()]
    );

    let me = h.get("/api/v1/me", &keeper).await;
    assert_eq!(me.body["operator"], json!(true), "{}", me.body);
    let as_app = h.get("/api/v1/me", &bearer(&token)).await;
    assert_eq!(
        as_app.body.get("operator"),
        None,
        "an app is never told it is or is not an operator: {}",
        as_app.body
    );
}

fn keys(object: &Value) -> String {
    let mut names: Vec<&str> = object
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    names.sort_unstable();
    names.join(",")
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_operator_answer_names_no_member_and_carries_no_fixture(db: PgPool) {
    let (h, keeper, device, project, mut events) = seeded(&db).await;
    let other = h.sign_in("plain-one").await;
    let keeper_id: String =
        sqlx::query_scalar("SELECT id::text FROM users WHERE handle = 'keeper-one'")
            .fetch_one(&db)
            .await
            .unwrap();
    let other_id: String =
        sqlx::query_scalar("SELECT id::text FROM users WHERE handle = 'plain-one'")
            .fetch_one(&db)
            .await
            .unwrap();
    send_typing(&h, &device, &mut events, project, 30).await;
    seed_research(&db).await;
    h.drain().await;

    let names = [
        "keeper-one",
        "plain-one",
        "Orchard",
        &keeper_id,
        &other_id,
        CANARY,
        "offline_sync",
    ];
    for path in [
        "/api/v1/ops/health",
        "/api/v1/ops/coverage",
        "/api/v1/ops/research",
    ] {
        let reply = h.get(path, &keeper).await;
        assert_eq!(reply.status, 200, "{path}: {}", reply.body);
        let text = reply.body.to_string();
        for name in names {
            assert!(!text.contains(name), "{path} answered with {name}: {text}");
        }
        check_person_free(path, &reply.body)
            .unwrap_or_else(|e| panic!("{path} carries participant keys: {e}"));
        // Aggregates only: no row of anyone's ledger travels to the operator, and no figure of anyone's hours.
        assert!(
            !text.contains("total_milliseconds") && !text.contains("hours"),
            "{path} answers with a member's time: {text}"
        );
    }
    // The member who is not an operator keeps their own reads, and learns nothing from `me`.
    let time = h
        .get(
            &format!("/api/v1/time?from={}&to={}", iso(ago(2)), iso(now())),
            &other,
        )
        .await;
    assert_eq!(time.status, 200, "{}", time.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_hold_switch_pauses_research_and_nothing_else(db: PgPool) {
    let (h, keeper, device, project, mut events) = seeded(&db).await;
    seed_research(&db).await;

    let before = snapshot(&db).await;
    let held = h
        .post("/api/v1/ops/research/hold", &keeper, json!({"hold": true}))
        .await;
    assert_eq!(held.status, 200, "{}", held.body);
    assert_eq!(held.body["operator_hold"], json!(true), "{}", held.body);
    assert_eq!(held.body["paused"], json!(true), "{}", held.body);
    assert_eq!(held.body["automatic_hold"], Value::Null);

    // The queued cycle is left as it was: held, not cancelled, with no lease taken from it. A pause is not a
    // release action either, so the append-only history of pointer moves stays empty of it.
    let after = snapshot(&db).await;
    let mut only_the_switch = after.clone();
    only_the_switch["scheduler"][0] = json!(false);
    assert_eq!(
        only_the_switch, before,
        "the switch moved more than the scheduler's own hold: {before} -> {after}"
    );
    assert_eq!(
        after["cycles"][0],
        json!(["queued", 0, false, false]),
        "the cycle should still be waiting: {after}"
    );

    // Ingestion, reconciliation and reads keep running while research is held: the switch has one job.
    send_typing(&h, &device, &mut events, project, 20).await;
    h.drain().await;
    let time = h
        .get(
            &format!("/api/v1/time?from={}&to={}", iso(ago(2)), iso(now())),
            &keeper,
        )
        .await;
    assert_eq!(time.status, 200, "{}", time.body);
    assert_eq!(time.body["total_milliseconds"], 20 * M, "{}", time.body);
    let health = h.get("/api/v1/ops/health", &keeper).await;
    assert_eq!(health.status, 200, "{}", health.body);
    assert_eq!(
        health.body["reconcile"]["queue_depth"].as_i64().unwrap(),
        0,
        "{}",
        health.body
    );
    assert!(health.body["ingest"]["events_last_hour"].as_i64().unwrap() >= 1);

    let resumed = h
        .post("/api/v1/ops/research/hold", &keeper, json!({"hold": false}))
        .await;
    assert_eq!(resumed.status, 200, "{}", resumed.body);
    assert_eq!(resumed.body["operator_hold"], json!(false));
    assert_eq!(resumed.body["paused"], json!(false));

    // A switch is a boolean and nothing else: no reason, no name, nothing to argue with. Each of these is
    // refused before the row is touched.
    for body in [
        json!({"hold": "yes"}),
        json!({}),
        json!({"hold": true, "reason": "because"}),
        json!({"paused": true}),
        json!(true),
    ] {
        let refused = h
            .post("/api/v1/ops/research/hold", &keeper, body.clone())
            .await;
        assert!(
            !refused.status.is_success(),
            "the switch accepted {body}: {}",
            refused.body
        );
        assert_eq!(snapshot(&db).await, before, "{body} moved the switch");
    }

    // The change needs the operator's own session and a same-origin request: a cookie carried from another
    // site, and a device key, are both refused.
    let cross_site = Auth {
        cookie: keeper.cookie.clone(),
        ..Default::default()
    };
    let forged = h
        .post(
            "/api/v1/ops/research/hold",
            &cross_site,
            json!({"hold": true}),
        )
        .await;
    assert_eq!(
        (forged.status.as_u16(), forged.body["code"].clone()),
        (403, json!("forbidden")),
        "{}",
        forged.body
    );
    let with_device = h
        .post("/api/v1/ops/research/hold", &device, json!({"hold": true}))
        .await;
    assert_eq!(with_device.status, 403, "{}", with_device.body);
    assert_eq!(
        snapshot(&db).await,
        before,
        "a refused request moved the switch"
    );

    // A restart keeps the pause: the hold lives in the scheduler row, not in this process's memory. A second
    // harness is a second process against the same database.
    h.post("/api/v1/ops/research/hold", &keeper, json!({"hold": true}))
        .await;
    let reloaded = Harness::operators(db.clone(), &["keeper-one"]);
    let again = reloaded
        .get("/api/v1/ops/research", &keeper)
        .await
        .body
        .clone();
    assert_eq!(again["switch"]["operator_hold"], json!(true));
    assert_eq!(again["switch"]["paused"], json!(true));
    assert_eq!(again["quota"]["bands"], json!({}));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_name_on_the_list_with_no_account_grants_nothing(db: PgPool) {
    // The list holds a handle nobody signed in as, which the server warns about at startup. There is no session
    // that can match it, so the ops page stays shut.
    let h = Harness::operators(db.clone(), &["ghost-one"]);
    let member = h.sign_in("real-one").await;
    let refused = h.get("/api/v1/ops/health", &member).await;
    assert_eq!(
        (refused.status.as_u16(), refused.body["code"].clone()),
        (403, json!("forbidden")),
        "{}",
        refused.body
    );
    let me = h.get("/api/v1/me", &member).await;
    assert_eq!(me.body["operator"], json!(false), "{}", me.body);
}

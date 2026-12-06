// SPDX-License-Identifier: AGPL-3.0-only

//! The registry's rules are database constraints, so these tests drive the typed write path against a real
//! Postgres and assert the refusal, not a mocked expectation of one. Each case names the invariant it protects;
//! drop the constraint from migrations 0012 or 0013 and the matching test fails.

use serde_json::{Value, json};
use sqlx::PgPool;
use tandem_research::MIGRATOR;
use tandem_research::registry::{
    self, Cancellation, CycleClose, CycleFailure, CycleOutcome, HistoryEntry, NewApproval,
    NewCandidate, NewCounterexample, NewCycle, NewFinding, NewHypothesis, NewSourceCapability,
    NewVerificationJob,
};
use uuid::Uuid;

/// The SQLSTATE a refusal arrived with, so a test can tell "the database rule fired" from "the fixture was
/// malformed in some unrelated way". None means the writer refused before the round trip.
fn code(err: &anyhow::Error) -> Option<String> {
    match err.downcast_ref::<sqlx::Error>() {
        Some(sqlx::Error::Database(db)) => db.code().map(|c| c.to_string()),
        _ => None,
    }
}

fn digest(c: char) -> String {
    format!("sha256:{}", c.to_string().repeat(64))
}

fn envelope(domain: &str) -> Value {
    json!({
        "domain": domain,
        "key_id": "1".repeat(64),
        "signature": "2".repeat(128),
        "body": { "artifact": "sha256:abcd" }
    })
}

async fn person(db: &PgPool) -> Uuid {
    let id = Uuid::new_v4();
    let hex = Uuid::new_v4().simple().to_string();
    sqlx::query("INSERT INTO users (id, handle) VALUES ($1, $2)")
        .bind(id)
        .bind(format!("reg{}x", &hex[..20]))
        .execute(db)
        .await
        .unwrap();
    id
}

fn approval(approver: Uuid) -> NewApproval {
    NewApproval {
        id: Uuid::new_v4(),
        artifact_digest: digest('a'),
        policy_digest: digest('b'),
        gate_report_digest: digest('c'),
        evaluation_run_id: None,
        dataset_manifest_id: None,
        effect_class: "C1".into(),
        changes_credit: true,
        changes_status: false,
        changes_policy: false,
        approver_kind: "human".into(),
        approver_id: Some(approver),
        authorized_at_ms: 1_700_000_000_000,
        expires_at_ms: 1_700_000_060_000,
        signature: envelope(NewApproval::DOMAIN),
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_approval_is_one_row_per_evidence_and_then_immutable(db: PgPool) {
    let who = person(&db).await;
    let first = approval(who);
    let (row, inserted) = registry::insert_approval(&db, &first).await.unwrap();
    assert!(inserted);

    // The same artifact, policy and gate report, filed again with a fresh primary key: one row, and the
    // caller learns it did not add anything.
    let repeat = NewApproval {
        id: Uuid::new_v4(),
        ..first.clone()
    };
    let (again, inserted) = registry::insert_approval(&db, &repeat).await.unwrap();
    assert!(!inserted);
    assert_eq!(again.id, row.id);
    assert!(row.needs_human());
    assert!(row.is_current(row.authorized_at_ms));
    // Expiry is exclusive, so a pointer move at the expiry instant is unauthorized.
    assert!(!row.is_current(row.expires_at_ms));

    // An approval that can be edited afterwards is not an approval.
    assert!(
        sqlx::query(
            "UPDATE release_approvals SET expires_at_ms = expires_at_ms + 1000 WHERE id = $1"
        )
        .bind(row.id)
        .execute(&db)
        .await
        .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM release_approvals WHERE id = $1")
            .bind(row.id)
            .execute(&db)
            .await
            .is_err()
    );
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM release_approvals")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        rows, 1,
        "re-approving the same evidence must not mint a second row"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_credit_changing_approval_requires_a_named_human(db: PgPool) {
    // The writer refuses before the round trip, so a caller gets a sentence rather than a constraint code.
    let automatic = NewApproval {
        approver_kind: "preauthorized_c0".into(),
        approver_id: None,
        ..approval(Uuid::nil())
    };
    let err = registry::insert_approval(&db, &automatic)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("named human"), "{err}");

    // And the table refuses it too, so the rule cannot be walked around by another writer.
    assert!(
        sqlx::query(
            "INSERT INTO release_approvals (id, artifact_digest, policy_digest, gate_report_digest,
                    effect_class, changes_credit, changes_status, changes_policy, approver_kind,
                    authorized_at_ms, expires_at_ms, signature)
             VALUES ($1,$2,$3,$4,'C1',true,false,false,'preauthorized_c0',1,2,$5)"
        )
        .bind(Uuid::new_v4())
        .bind(digest('d'))
        .bind(digest('e'))
        .bind(digest('f'))
        .bind(envelope(NewApproval::DOMAIN))
        .execute(&db)
        .await
        .is_err()
    );

    // A C0 diagnostic that changes nothing is exactly the case a pre-authorized approval is for.
    let diagnostic = NewApproval {
        effect_class: "C0".into(),
        changes_credit: false,
        approver_kind: "preauthorized_c0".into(),
        approver_id: None,
        artifact_digest: digest('1'),
        ..approval(Uuid::nil())
    };
    let (row, inserted) = registry::insert_approval(&db, &diagnostic)
        .await
        .expect("a non-consequential C0 may be pre-authorized");
    assert!(inserted);
    assert!(!row.needs_human());

    // C3 is never promotable, whatever the paperwork says.
    let beyond = NewApproval {
        effect_class: "C3".into(),
        artifact_digest: digest('2'),
        ..approval(person(&db).await)
    };
    assert!(registry::insert_approval(&db, &beyond).await.is_err());
    assert!(
        sqlx::query(
            "INSERT INTO release_approvals (id, artifact_digest, policy_digest, gate_report_digest,
                    effect_class, changes_credit, changes_status, changes_policy, approver_kind,
                    approver_id, authorized_at_ms, expires_at_ms, signature)
             VALUES ($1,$2,$3,$4,'C3',true,false,false,'human',$5,1,2,$6)"
        )
        .bind(Uuid::new_v4())
        .bind(digest('3'))
        .bind(digest('4'))
        .bind(digest('5'))
        .bind(beyond.approver_id.unwrap_or_else(Uuid::nil))
        .bind(envelope(NewApproval::DOMAIN))
        .execute(&db)
        .await
        .is_err()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_signature_from_another_domain_is_not_an_approval(db: PgPool) {
    let wrong_domain = NewApproval {
        signature: envelope("tandem-release-manifest-v2"),
        ..approval(person(&db).await)
    };
    let err = registry::insert_approval(&db, &wrong_domain)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("signed for"), "{err}");

    let wrong_shape = NewApproval {
        signature: envelope(NewApproval::DOMAIN),
        ..approval(person(&db).await)
    };
    // The key id and signature lengths are what the column checks, so a truncated envelope is refused here too.
    let mut truncated = wrong_shape.signature.clone();
    truncated["signature"] = json!("ab");
    assert!(
        registry::insert_approval(
            &db,
            &NewApproval {
                signature: truncated,
                ..wrong_shape.clone()
            }
        )
        .await
        .is_err()
    );
}

/// Artifact and config digests are separate letters: the column check wants lowercase hex, so a case
/// flip is not a usable way to make them differ.
fn candidate(artifact: char, config: char, generated_by: &str) -> NewCandidate {
    NewCandidate {
        id: Uuid::new_v4(),
        artifact_digest: digest(artifact),
        config_digest: digest(config),
        parent_id: None,
        generated_by: generated_by.into(),
        declared_class: "C1".into(),
        config: json!({ "rule": "overlap_merge", "max_gap_ms": 900_000 }),
        capabilities: vec!["read_observations".into(), "emit_finding".into()],
        research_cycle_id: None,
        policy_id: "tandem-credit-v3".into(),
        engine_version: "3.1.0".into(),
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_candidate_is_identified_only_by_its_artifact_digest(db: PgPool) {
    let (row, inserted) = registry::insert_candidate(&db, &candidate('a', '1', "parameter_sweep"))
        .await
        .unwrap();
    assert!(inserted);
    assert_eq!(row.state, "submitted");
    assert_eq!(row.declared_class, "C1");

    // Same bytes, different row id: one candidate, and the second submitter reads the first one's row.
    let (again, inserted) = registry::insert_candidate(
        &db,
        &NewCandidate {
            id: Uuid::new_v4(),
            ..candidate('a', '1', "hand_written")
        },
    )
    .await
    .unwrap();
    assert!(!inserted);
    assert_eq!(again.id, row.id);
    assert_eq!(again.generated_by, "parameter_sweep");
    assert_eq!(
        registry::candidate_by_artifact(&db, &digest('a'))
            .await
            .unwrap()
            .unwrap()
            .id,
        row.id
    );
    assert_eq!(
        registry::read_candidate(&db, row.id)
            .await
            .unwrap()
            .unwrap()
            .id,
        row.id
    );

    // A config past the outer wall never reaches a rule engine.
    let bloated = NewCandidate {
        config: json!({ "blob": "x".repeat(40_000) }),
        ..candidate('b', '2', "rule_search")
    };
    let err = registry::insert_candidate(&db, &bloated).await.unwrap_err();
    assert!(err.to_string().contains("32768"), "{err}");

    // And an unsupported capability name is refused rather than silently granted.
    assert!(
        sqlx::query(
            "INSERT INTO candidate_versions (id, artifact_digest, config_digest, generated_by,
                    declared_class, state, config, capabilities, policy_id, engine_version)
             VALUES ($1,$2,$3,'baseline','C0','submitted','{}'::jsonb,'{write_ledger}','p','1')"
        )
        .bind(Uuid::new_v4())
        .bind(digest('c'))
        .bind(digest('3'))
        .execute(&db)
        .await
        .is_err()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_mutation_control_stays_ineligible_for_release(db: PgPool) {
    let (control, _) = registry::insert_candidate(&db, &candidate('e', '6', "mutation_control"))
        .await
        .unwrap();
    assert!(
        sqlx::query("UPDATE candidate_versions SET state = 'shadow' WHERE id = $1")
            .bind(control.id)
            .execute(&db)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE candidate_versions SET state = 'promoted' WHERE id = $1")
            .bind(control.id)
            .execute(&db)
            .await
            .is_err()
    );

    // A real candidate may move: the control is the thing that must not.
    let (real, _) = registry::insert_candidate(&db, &candidate('f', '7', "rule_search"))
        .await
        .unwrap();
    sqlx::query("UPDATE candidate_versions SET state = 'shadow' WHERE id = $1")
        .bind(real.id)
        .execute(&db)
        .await
        .expect("a searched candidate is allowed into shadow");
}

fn cycle(seed: i64) -> NewCycle {
    NewCycle {
        id: Uuid::new_v4(),
        parent_id: None,
        objective: "coverage".into(),
        band: "coverage".into(),
        seed,
        selection: json!({ "families": ["quiet_reading", "offline_sync"], "dataset": digest('7') }),
        baseline_digest: digest('8'),
        policy_digest: digest('9'),
        engine_version: "3.1.0".into(),
        schema_version: 3,
        budget_cpu_ms: 5_000,
        budget_cases: 10,
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_cycle_is_one_row_per_frozen_question_and_its_budget_is_enforced(db: PgPool) {
    let (row, inserted) = registry::enqueue_cycle(&db, &cycle(11)).await.unwrap();
    assert!(inserted);
    assert_eq!(row.state, "queued");

    let (again, inserted) = registry::enqueue_cycle(
        &db,
        &NewCycle {
            id: Uuid::new_v4(),
            ..cycle(11)
        },
    )
    .await
    .unwrap();
    assert!(
        !inserted,
        "a scheduler that fires twice must not double a budget"
    );
    assert_eq!(again.id, row.id);

    sqlx::query("UPDATE research_cycles SET state = 'running', fence = 4 WHERE id = $1")
        .bind(row.id)
        .execute(&db)
        .await
        .unwrap();

    // A worker whose lease was taken over commits nothing, even though it arrived first with its spend.
    assert!(
        !registry::record_spend(&db, row.id, 3, 100, 1)
            .await
            .unwrap()
    );
    assert!(
        registry::record_spend(&db, row.id, 4, 100, 1)
            .await
            .unwrap()
    );
    // Spend past the ceiling is refused rather than clamped.
    assert!(
        !registry::record_spend(&db, row.id, 4, 50_000, 1)
            .await
            .unwrap()
    );
    assert!(
        !registry::record_spend(&db, row.id, 4, 100, 100)
            .await
            .unwrap()
    );
    let after = registry::read_cycle(&db, row.id).await.unwrap().unwrap();
    assert_eq!(after.spent_cpu_ms, 100);
    assert_eq!(after.spent_cases, 1);
    assert_eq!(after.cases_left(), 9);
    assert_eq!(after.cpu_left_ms(), 4_900);

    // A cancelled cycle keeps its partial evidence and its reason, from a closed list.
    assert!(
        sqlx::query("UPDATE research_cycles SET cancelled = true WHERE id = $1")
            .bind(row.id)
            .execute(&db)
            .await
            .is_err()
    );
    sqlx::query(
        "UPDATE research_cycles SET cancelled = true, cancellation_reason = 'budget' WHERE id = $1",
    )
    .bind(row.id)
    .execute(&db)
    .await
    .unwrap();
    assert!(!registry::record_spend(&db, row.id, 4, 1, 1).await.unwrap());

    // The budget ceilings are the addendum's operating limits, in the schema as well as in the writer.
    assert!(
        registry::enqueue_cycle(
            &db,
            &NewCycle {
                budget_cpu_ms: 600_001,
                ..cycle(12)
            }
        )
        .await
        .is_err()
    );
    assert!(
        registry::enqueue_cycle(
            &db,
            &NewCycle {
                budget_cases: 1_001,
                ..cycle(13)
            }
        )
        .await
        .is_err()
    );
}

/// Take a cycle's lease the way the scheduler does: running, at this fence, with a live lease.
async fn hold(db: &PgPool, id: Uuid, fence: i64) {
    sqlx::query(
        "UPDATE research_cycles SET state = 'running', fence = $2, attempts = $2,
                lease_until = clock_timestamp() + interval '30 seconds'
         WHERE id = $1",
    )
    .bind(id)
    .bind(fence)
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_the_current_holder_of_a_cycle_can_close_it(db: PgPool) {
    let (row, _) = registry::enqueue_cycle(&db, &cycle(21)).await.unwrap();
    hold(&db, row.id, 1).await;

    // A worker that was overtaken: the right row, the fence a previous attempt holds.
    assert!(
        !registry::commit_cycle(
            &db,
            row.id,
            0,
            CycleClose::Completed,
            &CycleOutcome::completed(1_000, 2, json!({ "cases": 2 }))
        )
        .await
        .unwrap()
    );

    // And one still at its own fence whose lease lapsed while it ran (I32): the row moved on without it.
    sqlx::query("UPDATE research_cycles SET lease_until = clock_timestamp() - interval '1 second' WHERE id = $1")
        .bind(row.id)
        .execute(&db)
        .await
        .unwrap();
    assert!(
        !registry::commit_cycle(
            &db,
            row.id,
            1,
            CycleClose::Completed,
            &CycleOutcome::completed(1_000, 2, json!({ "cases": 2 }))
        )
        .await
        .unwrap()
    );
    assert!(!registry::renew_cycle(&db, row.id, 1, 30).await.unwrap());
    let still_open = registry::read_cycle(&db, row.id).await.unwrap().unwrap();
    assert_eq!(still_open.state, "running");
    assert_eq!(still_open.spent_cpu_ms, 0);
    assert!(still_open.result.is_none());
    assert!(still_open.failure.is_none());

    // The heartbeat read agrees with what the writer will enforce, and knows nothing of a fence it
    // was not handed.
    let status = registry::cycle_status(&db, row.id, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.state, "running");
    assert!(!status.cancelled);
    assert_eq!((status.cpu_left_ms, status.cases_left), (5_000, 10));
    assert!(
        registry::cycle_status(&db, row.id, 7)
            .await
            .unwrap()
            .is_none()
    );
    // A lease renewal is bounded, so a worker cannot park a row for an hour on one poll.
    assert!(registry::renew_cycle(&db, row.id, 1, 0).await.is_err());
    assert!(registry::renew_cycle(&db, row.id, 1, 301).await.is_err());

    // Back inside its lease, the close lands once: spend, evidence and lease release in the same write.
    sqlx::query("UPDATE research_cycles SET lease_until = clock_timestamp() + interval '1 second' WHERE id = $1")
        .bind(row.id)
        .execute(&db)
        .await
        .unwrap();
    assert!(registry::renew_cycle(&db, row.id, 1, 120).await.unwrap());
    assert!(
        registry::commit_cycle(
            &db,
            row.id,
            1,
            CycleClose::Completed,
            &CycleOutcome::completed(
                4_000,
                8,
                json!({ "artifact_digest": digest('1'), "cases": 8 })
            )
        )
        .await
        .unwrap()
    );
    let closed = registry::read_cycle(&db, row.id).await.unwrap().unwrap();
    assert_eq!(closed.state, "completed");
    assert_eq!((closed.spent_cpu_ms, closed.spent_cases), (4_000, 8));
    assert_eq!(closed.cpu_left_ms(), 1_000);
    assert_eq!(closed.cases_left(), 2);
    assert!(closed.lease_until.is_none());
    assert_eq!(closed.result.unwrap().0["cases"], json!(8));

    // A retry of the write it never saw the reply to changes nothing, and neither does the next attempt.
    assert!(
        !registry::commit_cycle(
            &db,
            row.id,
            1,
            CycleClose::Failed,
            &CycleOutcome::failed(1_000, 1, CycleFailure::Timeout)
        )
        .await
        .unwrap()
    );
    sqlx::query("UPDATE research_cycles SET fence = 2 WHERE id = $1")
        .bind(row.id)
        .execute(&db)
        .await
        .unwrap();
    assert!(
        !registry::commit_cycle(
            &db,
            row.id,
            2,
            CycleClose::Completed,
            &CycleOutcome::completed(1, 1, json!({}))
        )
        .await
        .unwrap()
    );
    let unchanged = registry::read_cycle(&db, row.id).await.unwrap().unwrap();
    assert_eq!((unchanged.spent_cpu_ms, unchanged.spent_cases), (4_000, 8));
    assert_eq!(unchanged.result.unwrap().0["cases"], json!(8));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_commit_is_within_budget_or_it_is_not_a_commit(db: PgPool) {
    let (row, _) = registry::enqueue_cycle(&db, &cycle(22)).await.unwrap();
    hold(&db, row.id, 1).await;

    // A close that says neither what it found nor why it is missing never reaches the row.
    for shape in [
        CycleOutcome {
            cpu_ms: -1,
            cases: 0,
            result: None,
            failure: None,
        },
        CycleOutcome {
            cpu_ms: 0,
            cases: -5,
            result: None,
            failure: None,
        },
        CycleOutcome {
            cpu_ms: 1,
            cases: 1,
            result: None,
            failure: None,
        },
        CycleOutcome {
            cpu_ms: 1,
            cases: 1,
            result: Some(json!({ "cases": 1 })),
            failure: Some(CycleFailure::Timeout),
        },
        CycleOutcome {
            cpu_ms: 1,
            cases: 1,
            result: Some(json!("an answer that is not an object")),
            failure: None,
        },
        CycleOutcome {
            cpu_ms: 1,
            cases: 1,
            result: Some(json!({ "handle": "someone" })),
            failure: None,
        },
        CycleOutcome {
            cpu_ms: 1,
            cases: 1,
            result: Some(json!({ "nested": [{ "user_id": "someone" }] })),
            failure: None,
        },
    ] {
        assert!(
            registry::commit_cycle(&db, row.id, 1, CycleClose::Completed, &shape)
                .await
                .is_err(),
            "accepted {shape:?}"
        );
    }
    // A completion without an answer, and a failure without a reason, are the same lie in another shape.
    assert!(
        registry::commit_cycle(
            &db,
            row.id,
            1,
            CycleClose::Completed,
            &CycleOutcome {
                cpu_ms: 1,
                cases: 1,
                result: None,
                failure: None,
            }
        )
        .await
        .is_err()
    );
    assert!(
        registry::commit_cycle(
            &db,
            row.id,
            1,
            CycleClose::Failed,
            &CycleOutcome {
                cpu_ms: 1,
                cases: 1,
                result: None,
                failure: None,
            }
        )
        .await
        .is_err()
    );
    // A failure may still carry what it learned before it stopped; that is evidence, not a contradiction.
    assert!(
        registry::commit_cycle(
            &db,
            row.id,
            1,
            CycleClose::Failed,
            &CycleOutcome {
                cpu_ms: 100,
                cases: 1,
                result: Some(json!({ "counterexamples": 0 })),
                failure: Some(CycleFailure::RunnerFailed),
            }
        )
        .await
        .unwrap()
    );
    let failed = registry::read_cycle(&db, row.id).await.unwrap().unwrap();
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.failure.as_deref(), Some("runner_failed"));

    // A fresh cycle: each charge is refused whole rather than clamped to the ceiling.
    let (open, _) = registry::enqueue_cycle(&db, &cycle(23)).await.unwrap();
    hold(&db, open.id, 1).await;
    for (close, over) in [
        (
            CycleClose::Completed,
            CycleOutcome::completed(5_001, 5, json!({})),
        ),
        (
            CycleClose::Completed,
            CycleOutcome::completed(5_000, 11, json!({})),
        ),
        (
            CycleClose::Failed,
            CycleOutcome::failed(600_000, 0, CycleFailure::Timeout),
        ),
        (
            CycleClose::Failed,
            CycleOutcome::failed(1, 11, CycleFailure::RunnerFailed),
        ),
    ] {
        assert!(
            !registry::commit_cycle(&db, open.id, 1, close, &over)
                .await
                .unwrap(),
            "{close:?} charged {over:?} past a 5 000 ms / 10 case budget"
        );
    }
    // A cycle nobody asked to stop cannot close as stopped, and the row is untouched by the attempt.
    assert!(
        !registry::commit_cycle(
            &db,
            open.id,
            1,
            CycleClose::Cancelled,
            &CycleOutcome::completed(1, 1, json!({}))
        )
        .await
        .unwrap()
    );
    let untouched = registry::read_cycle(&db, open.id).await.unwrap().unwrap();
    assert_eq!(untouched.state, "running");
    assert_eq!(untouched.spent_cpu_ms, 0);
    assert!(untouched.result.is_none());

    // Heartbeat spend counts against the same ceiling, so the last close only has what is left.
    assert!(
        registry::record_spend(&db, open.id, 1, 4_000, 8)
            .await
            .unwrap()
    );
    assert_eq!(
        registry::cycle_status(&db, open.id, 1)
            .await
            .unwrap()
            .unwrap()
            .cpu_left_ms,
        1_000
    );
    assert!(
        !registry::commit_cycle(
            &db,
            open.id,
            1,
            CycleClose::Completed,
            &CycleOutcome::completed(1_001, 1, json!({}))
        )
        .await
        .unwrap()
    );
    assert!(
        !registry::commit_cycle(
            &db,
            open.id,
            1,
            CycleClose::Completed,
            &CycleOutcome::completed(1_000, 3, json!({}))
        )
        .await
        .unwrap()
    );
    assert!(
        registry::commit_cycle(
            &db,
            open.id,
            1,
            CycleClose::Completed,
            &CycleOutcome::completed(1_000, 2, json!({ "cases": 10 }))
        )
        .await
        .unwrap()
    );
    let spent = registry::read_cycle(&db, open.id).await.unwrap().unwrap();
    assert_eq!((spent.spent_cpu_ms, spent.spent_cases), (5_000, 10));
    assert_eq!(spent.cpu_left_ms(), 0);
    assert_eq!(spent.cases_left(), 0);
    assert_eq!(
        registry::spent_cpu_today_ms(&db).await.unwrap(),
        5_100,
        "the day counts what cycles were charged, including the one that failed"
    );
    assert_eq!(registry::spent_cases_today(&db).await.unwrap(), 11);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_operator_stop_is_the_only_way_out_of_a_cancelled_cycle(db: PgPool) {
    // A queued cycle has no holder, so the stop ends it on the spot.
    let (queued, _) = registry::enqueue_cycle(&db, &cycle(31)).await.unwrap();
    let stopped = registry::cancel_cycle(&db, queued.id, Cancellation::Operator)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stopped.state, "cancelled");
    assert!(stopped.cancelled);
    assert_eq!(
        stopped.cancellation_reason.as_deref(),
        Some("operator"),
        "cancelled and its reason are one write, as the column check requires"
    );
    assert!(stopped.lease_until.is_none());
    // Asking twice changes nothing the second time.
    assert!(
        registry::cancel_cycle(&db, queued.id, Cancellation::Deadline)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        registry::read_cycle(&db, queued.id)
            .await
            .unwrap()
            .unwrap()
            .cancellation_reason
            .as_deref(),
        Some("operator")
    );

    // A running cycle keeps its state and only gains the flag; the holder finishes and commits what it found.
    let (live, _) = registry::enqueue_cycle(&db, &cycle(32)).await.unwrap();
    hold(&db, live.id, 3).await;
    let flagged = registry::cancel_cycle(&db, live.id, Cancellation::Budget)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(flagged.state, "running");
    assert!(flagged.cancelled);
    assert!(flagged.lease_until.is_some());
    assert!(
        registry::cycle_status(&db, live.id, 3)
            .await
            .unwrap()
            .unwrap()
            .cancelled
    );

    // Under the flag the lease is frozen: no renewal, no further accrual, no new attempt.
    assert!(!registry::renew_cycle(&db, live.id, 3, 30).await.unwrap());
    assert!(
        !registry::record_spend(&db, live.id, 3, 100, 1)
            .await
            .unwrap()
    );

    // The stop is authoritative. The holder may not close a cancelled cycle as a completion or a failure.
    for close in [CycleClose::Completed, CycleClose::Failed] {
        let outcome = match close {
            CycleClose::Completed => CycleOutcome::completed(500, 1, json!({ "cases": 1 })),
            _ => CycleOutcome::failed(500, 1, CycleFailure::RunnerFailed),
        };
        assert!(
            !registry::commit_cycle(&db, live.id, 3, close, &outcome)
                .await
                .unwrap_or(false),
            "{close:?} overwrote an operator stop"
        );
    }
    // A stale fence cannot close it either, whatever the flag says.
    assert!(
        !registry::commit_cycle(
            &db,
            live.id,
            2,
            CycleClose::Cancelled,
            &CycleOutcome::completed(500, 1, json!({}))
        )
        .await
        .unwrap()
    );

    // What the holder may write is its spend and its partial evidence, once, at its own fence.
    assert!(
        registry::commit_cycle(
            &db,
            live.id,
            3,
            CycleClose::Cancelled,
            &CycleOutcome::completed(
                1_200,
                2,
                json!({ "cancelled_during_run": true, "wall_ms": 1_200 })
            )
        )
        .await
        .unwrap()
    );
    let closed = registry::read_cycle(&db, live.id).await.unwrap().unwrap();
    assert_eq!(closed.state, "cancelled");
    assert_eq!(closed.cancellation_reason.as_deref(), Some("budget"));
    assert_eq!((closed.spent_cpu_ms, closed.spent_cases), (1_200, 2));
    assert!(closed.lease_until.is_none());
    assert!(closed.failure.is_none());
    assert_eq!(
        closed.result.unwrap().0["cancelled_during_run"],
        json!(true),
        "a stopped cycle keeps what it measured"
    );
    // And it closes once: the row is no longer running, so a second write finds nothing to update.
    assert!(
        !registry::commit_cycle(
            &db,
            live.id,
            3,
            CycleClose::Cancelled,
            &CycleOutcome::completed(0, 0, json!({ "erased": true }))
        )
        .await
        .unwrap()
    );
    assert_eq!(
        registry::read_cycle(&db, live.id)
            .await
            .unwrap()
            .unwrap()
            .spent_cpu_ms,
        1_200
    );

    // Every reason the column knows round-trips through the writer, and only those.
    for (index, reason) in Cancellation::ALL.iter().enumerate() {
        let (one, _) = registry::enqueue_cycle(&db, &cycle(50 + index as i64))
            .await
            .unwrap();
        assert_eq!(
            registry::cancel_cycle(&db, one.id, *reason)
                .await
                .unwrap()
                .unwrap()
                .cancellation_reason
                .as_deref(),
            Some(reason.as_str())
        );
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_cycle_selection_may_not_name_a_person(db: PgPool) {
    // One level of nesting is the trivial bypass for a top-level-only check, so both shapes are tried.
    for evidence in [
        json!({ "user_id": Uuid::new_v4().to_string(), "families": ["quiet_reading"] }),
        json!({ "filters": [{ "member": "someone" }] }),
        json!({ "note": { "outer": { "prompt": "what they typed" } } }),
    ] {
        let err = registry::enqueue_cycle(
            &db,
            &NewCycle {
                id: Uuid::new_v4(),
                selection: evidence.clone(),
                seed: 21,
                ..cycle(21)
            },
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().contains("check") || err.to_string().contains("constraint"),
            "expected a constraint refusal for {evidence}, got {err}"
        );
    }
    assert_eq!(
        registry::enqueue_cycle(
            &db,
            &NewCycle {
                seed: 22,
                ..cycle(22)
            }
        )
        .await
        .unwrap()
        .0
        .seed,
        22
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_release_history_is_append_only(db: PgPool) {
    let (approval, _) = registry::insert_approval(&db, &approval(person(&db).await))
        .await
        .unwrap();
    let entry = HistoryEntry {
        action: "promote".into(),
        from_artifact_digest: Some(digest('0')),
        to_artifact_digest: digest('a'),
        estimator_version: "3.1.0".into(),
        policy_digest: digest('b'),
        approval_id: Some(approval.id),
        pointer_revision: 1,
        reason_code: "gate_passed".into(),
        effective_epoch_ms: 1_700_000_000_000,
    };
    assert!(registry::append_history(&db, &entry).await.unwrap());
    // The same pointer revision may not be recorded twice under one action.
    assert!(!registry::append_history(&db, &entry).await.unwrap());
    assert_eq!(registry::recent_history(&db, 10).await.unwrap().len(), 1);

    let history_id: i64 = sqlx::query_scalar("SELECT seq FROM release_history LIMIT 1")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(
        sqlx::query("UPDATE release_history SET reason_code = 'gate_passed' WHERE seq = $1")
            .bind(history_id)
            .execute(&db)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM release_history WHERE seq = $1")
            .bind(history_id)
            .execute(&db)
            .await
            .is_err()
    );

    // A promotion without an approval row, and a rollback without the pointer it replaces, are both refused.
    assert!(
        registry::append_history(
            &db,
            &HistoryEntry {
                approval_id: None,
                pointer_revision: 2,
                ..entry.clone()
            }
        )
        .await
        .is_err()
    );
    assert!(
        registry::append_history(
            &db,
            &HistoryEntry {
                action: "rollback".into(),
                from_artifact_digest: None,
                pointer_revision: 3,
                ..entry.clone()
            }
        )
        .await
        .is_err()
    );
    // The history is the audit trail, not the live pointer: nothing was promoted into release_pointers.
    assert!(registry::current_pointer(&db).await.unwrap().is_none());
    assert!(
        registry::pointer_at_revision(&db, 2)
            .await
            .unwrap()
            .is_none()
    );
    let restored = registry::pointer_at_revision(&db, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restored.artifact_digest, digest('a'));
    assert_eq!(restored.approval_id, Some(approval.id));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_counterexample_is_one_row_per_failure_seed_and_signature(db: PgPool) {
    let filing = NewCounterexample {
        id: Uuid::new_v4(),
        failure_digest: digest('f'),
        signature: "credit_overcount".into(),
        reproduction: json!({ "seed": 7, "family": "offline_sync", "generator_version": "3.1.0" }),
        minimized: true,
        split: "development".into(),
        cycle_id: None,
        expires_at_ms: 1_700_000_000_000,
    };
    assert!(
        registry::file_counterexample(&db, &filing)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        registry::file_counterexample(
            &db,
            &NewCounterexample {
                id: Uuid::new_v4(),
                ..filing.clone()
            }
        )
        .await
        .unwrap()
        .is_none(),
        "a retried cycle must not inflate the queue"
    );
    // Same failure, different seed: a second row, because it is a second reproducible case.
    assert!(
        registry::file_counterexample(
            &db,
            &NewCounterexample {
                id: Uuid::new_v4(),
                reproduction: json!({ "seed": 8, "family": "offline_sync", "generator_version": "3.1.0" }),
                ..filing.clone()
            }
        )
        .await
        .unwrap()
        .is_some()
    );

    let open = registry::open_counterexamples(&db, 10).await.unwrap();
    assert_eq!(open.len(), 2);
    assert_eq!(open[0].signature, "credit_overcount");

    // A reproduction without the three inputs cannot be re-run, so it cannot be filed.
    let unrunnable = registry::file_counterexample(
        &db,
        &NewCounterexample {
            id: Uuid::new_v4(),
            reproduction: json!({ "notes": "it broke on a Tuesday" }),
            ..filing.clone()
        },
    )
    .await
    .unwrap_err();
    assert!(
        unrunnable.to_string().contains("reproduction is missing"),
        "{unrunnable}"
    );

    // Nor can a free-text signature, and a split outside the vocabulary is refused by the table.
    let prose = registry::file_counterexample(
        &db,
        &NewCounterexample {
            id: Uuid::new_v4(),
            signature: "something about the ordering".into(),
            ..filing.clone()
        },
    )
    .await
    .unwrap_err();
    assert!(
        prose.to_string().contains("unknown failure signature"),
        "{prose}"
    );
    let split = registry::file_counterexample(
        &db,
        &NewCounterexample {
            id: Uuid::new_v4(),
            split: "production".into(),
            failure_digest: digest('a'),
            ..filing.clone()
        },
    )
    .await
    .unwrap_err();
    assert!(split.to_string().contains("unknown split"), "{split}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_hypothesis_is_a_measurement_or_it_is_nothing(db: PgPool) {
    let base = NewHypothesis {
        id: Uuid::new_v4(),
        claim: "overlap_merge.recovers_clock_skew".into(),
        cycle_id: None,
        status: "supported".into(),
        sample_count: 40,
        ci_low: Some(0.02),
        ci_high: Some(0.11),
        method: Some("paired_cluster_bootstrap".into()),
        evidence: json!({ "manifest": digest('5'), "families": ["quiet_reading"] }),
    };
    let row = registry::record_hypothesis(&db, &base).await.unwrap();
    assert_eq!(row.status, "supported");

    // A second attempt at the same claim updates the record instead of adding a competing one.
    let revised = registry::record_hypothesis(
        &db,
        &NewHypothesis {
            status: "refuted".into(),
            sample_count: 90,
            ci_low: None,
            ci_high: None,
            method: Some("rule_of_three".into()),
            ..base.clone()
        },
    )
    .await
    .unwrap();
    assert_eq!(revised.id, row.id);
    assert_eq!(revised.status, "refuted");
    assert_eq!(revised.sample_count, 90);
    assert_eq!(registry::list_hypotheses(&db, 10).await.unwrap().len(), 1);

    // "We think so" without a sample is not a supported claim, and the writer says so before the round trip.
    let unsupported = registry::record_hypothesis(
        &db,
        &NewHypothesis {
            id: Uuid::new_v4(),
            claim: "gap_ceiling.covers_remote_work".into(),
            status: "supported".into(),
            sample_count: 0,
            method: None,
            ..base.clone()
        },
    )
    .await
    .unwrap_err();
    assert!(
        unsupported.to_string().contains("settled claim"),
        "{unsupported}"
    );

    // An inverted interval is a bug in the writer, not a result.
    let inverted = registry::record_hypothesis(
        &db,
        &NewHypothesis {
            id: Uuid::new_v4(),
            claim: "gap_ceiling.covers_remote_work".into(),
            status: "testing".into(),
            ci_low: Some(0.9),
            ci_high: Some(0.1),
            ..base.clone()
        },
    )
    .await
    .unwrap_err();
    assert!(inverted.to_string().contains("inverted"), "{inverted}");
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM research_hypotheses WHERE claim = 'gap_ceiling.covers_remote_work'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(left, 0, "nothing was written by the refused attempts");

    // And no person may appear in the evidence, at any depth: the table refuses it, so no writer can skip it.
    let nested = registry::record_hypothesis(
        &db,
        &NewHypothesis {
            id: Uuid::new_v4(),
            claim: "gap_ceiling.covers_remote_work".into(),
            evidence: json!({ "summary": { "who": { "user_id": "x" } } }),
            ..base.clone()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(code(&nested).as_deref(), Some("23514"), "{nested}");
    let in_array = registry::record_hypothesis(
        &db,
        &NewHypothesis {
            id: Uuid::new_v4(),
            claim: "gap_ceiling.covers_remote_work".into(),
            evidence: json!({ "cases": [{ "prompt": "what they typed" }] }),
            ..base.clone()
        },
    )
    .await
    .unwrap_err();
    assert_eq!(code(&in_array).as_deref(), Some("23514"), "{in_array}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_source_capability_is_one_row_per_contract(db: PgPool) {
    let claim = NewSourceCapability {
        id: Uuid::new_v4(),
        source_kind: "wakatime_compat".into(),
        contract_version: "v2".into(),
        supported_fields: vec!["identity".into(), "project".into(), "type".into()],
        availability: "available".into(),
        assertion_origin: "provider_authenticated".into(),
        grant_id: None,
        reason_code: "provider_confirmed".into(),
        observed_at_ms: 1_700_000_000_000,
    };
    let row = registry::record_source_capability(&db, &claim)
        .await
        .unwrap();
    let again = registry::record_source_capability(
        &db,
        &NewSourceCapability {
            availability: "degraded".into(),
            reason_code: "observed_absent".into(),
            observed_at_ms: 1_700_000_100_000,
            ..claim.clone()
        },
    )
    .await
    .unwrap();
    // A provider that changes its fields ships a new contract version; the same version stays one row.
    assert_eq!(again.id, row.id);
    assert_eq!(again.availability, "degraded");
    assert_eq!(registry::source_capabilities(&db).await.unwrap().len(), 1);

    // A source the client alone vouches for cannot assert that a field is available.
    assert!(
        registry::record_source_capability(
            &db,
            &NewSourceCapability {
                id: Uuid::new_v4(),
                source_kind: "device_key".into(),
                contract_version: "v1".into(),
                supported_fields: vec!["platform".into()],
                availability: "available".into(),
                assertion_origin: "client_reported".into(),
                grant_id: None,
                reason_code: "".into(),
                observed_at_ms: 1_700_000_000_000,
            }
        )
        .await
        .is_err()
    );
    // And a field outside the closed vocabulary is refused rather than recorded as prose.
    assert!(
        registry::record_source_capability(
            &db,
            &NewSourceCapability {
                id: Uuid::new_v4(),
                source_kind: "adapter".into(),
                contract_version: "v1".into(),
                supported_fields: vec!["the whole file contents".into()],
                availability: "available".into(),
                assertion_origin: "transport_verified".into(),
                grant_id: None,
                reason_code: "".into(),
                observed_at_ms: 1_700_000_000_000,
            }
        )
        .await
        .is_err()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_finding_is_one_row_per_input_revision_and_rule(db: PgPool) {
    let who = person(&db).await;
    let finding = NewFinding {
        id: Uuid::new_v4(),
        fingerprint: digest('4'),
        user_id: who,
        project_id: None,
        policy_id: "tandem-credit-v3".into(),
        revision: 12,
        rule: "clock_skew".into(),
        severity: "material".into(),
        scope_low: 1_000,
        scope_high: 2_000,
        input_digest: digest('6'),
        expires_at_ms: 1_700_000_000_000,
    };
    let row = registry::record_finding(&db, &finding)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((row.scope_low, row.scope_high), (1_000, 2_000));
    assert_eq!(row.resolution, "open");

    // The same rule replayed against the same input revision is the same problem, not a second one.
    assert!(
        registry::record_finding(
            &db,
            &NewFinding {
                id: Uuid::new_v4(),
                fingerprint: digest('5'),
                ..finding.clone()
            }
        )
        .await
        .unwrap()
        .is_none()
    );
    // A different rule on the same input is a different finding.
    assert!(
        registry::record_finding(
            &db,
            &NewFinding {
                id: Uuid::new_v4(),
                fingerprint: digest('3'),
                rule: "overlap".into(),
                ..finding.clone()
            }
        )
        .await
        .unwrap()
        .is_some()
    );
    let open = registry::open_findings(&db, 10).await.unwrap();
    assert_eq!(open.len(), 2);
    assert_eq!(open[0].rule, "overlap", "newest first");

    // An unbounded range, and a resolved row without a timestamp, are both refused by the table.
    assert!(
        sqlx::query(
            "INSERT INTO integrity_findings (id, fingerprint, user_id, policy_id, revision, rule, severity,
                    scope, input_digest, expires_at_ms)
             VALUES ($1,$2,$3,'p',99,'overlap','material',int8range(1, NULL), $4, 5)"
        )
        .bind(Uuid::new_v4())
        .bind(digest('1'))
        .bind(who)
        .bind(digest('2'))
        .execute(&db)
        .await
        .is_err()
    );
    assert!(
        sqlx::query(
            "INSERT INTO integrity_findings (id, fingerprint, user_id, policy_id, revision, rule, severity,
                    scope, input_digest, expires_at_ms, resolution)
             VALUES ($1,$2,$3,'p',98,'overlap','material',int8range(1,2), $4, 5, 'correction')"
        )
        .bind(Uuid::new_v4())
        .bind(digest('1'))
        .bind(who)
        .bind(digest('9'))
        .execute(&db)
        .await
        .is_err()
    );
    // A finding about a member who does not exist cannot be filed.
    assert!(
        registry::record_finding(
            &db,
            &NewFinding {
                id: Uuid::new_v4(),
                user_id: Uuid::new_v4(),
                input_digest: digest('b'),
                fingerprint: digest('c'),
                ..finding.clone()
            }
        )
        .await
        .is_err()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_verification_job_is_one_row_per_idempotency_key(db: PgPool) {
    let job = NewVerificationJob {
        id: Uuid::new_v4(),
        idempotency_key: "verify:coverage:2026-12-06".into(),
        request_digest: digest('a'),
        question: "coverage_gap".into(),
        user_id: None,
        grant_id: None,
        scope: json!({ "project_id": Uuid::new_v4().to_string(), "from_ms": 1, "to_ms": 2 }),
        priority: 5,
    };
    let (row, inserted) = registry::submit_verification_job(&db, &job).await.unwrap();
    assert!(inserted);
    assert_eq!(row.state, "queued");
    assert_eq!(row.attempts, 0);
    let (again, inserted) = registry::submit_verification_job(
        &db,
        &NewVerificationJob {
            id: Uuid::new_v4(),
            ..job.clone()
        },
    )
    .await
    .unwrap();
    assert!(
        !inserted,
        "two submissions of the same question are one job"
    );
    assert_eq!(again.id, row.id);

    // A key with prose in it is not a key, and a question outside the list is not a question.
    let prose_key = registry::submit_verification_job(
        &db,
        &NewVerificationJob {
            id: Uuid::new_v4(),
            idempotency_key: "check the coverage for ada".into(),
            ..job.clone()
        },
    )
    .await
    .unwrap_err();
    assert!(
        prose_key.to_string().contains("idempotency key"),
        "{prose_key}"
    );
    let prose_question = registry::submit_verification_job(
        &db,
        &NewVerificationJob {
            id: Uuid::new_v4(),
            idempotency_key: "verify:identity:2026-12-06".into(),
            question: "who was it".into(),
            ..job.clone()
        },
    )
    .await
    .unwrap_err();
    assert!(
        prose_question
            .to_string()
            .contains("unknown verification question"),
        "{prose_question}"
    );
    // A running job without a lease, and a completed one without an outcome, are refused by the table.
    assert!(
        sqlx::query("UPDATE verification_jobs SET state = 'running' WHERE id = $1")
            .bind(row.id)
            .execute(&db)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE verification_jobs SET state = 'completed' WHERE id = $1")
            .bind(row.id)
            .execute(&db)
            .await
            .is_err()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_daily_spend_and_counts_are_aggregates(db: PgPool) {
    assert_eq!(registry::spent_cases_today(&db).await.unwrap(), 0);
    assert_eq!(registry::spent_cpu_today_ms(&db).await.unwrap(), 0);

    let (first, _) = registry::enqueue_cycle(&db, &cycle(31)).await.unwrap();
    sqlx::query("UPDATE research_cycles SET state = 'running', fence = 1 WHERE id = $1")
        .bind(first.id)
        .execute(&db)
        .await
        .unwrap();
    assert!(
        registry::record_spend(&db, first.id, 1, 250, 3)
            .await
            .unwrap()
    );

    // Spend from yesterday must not count against today's quota.
    let second = registry::enqueue_cycle(&db, &cycle(32)).await.unwrap().0;
    sqlx::query(
        "UPDATE research_cycles SET state = 'running', fence = 1,
                created_at = clock_timestamp() - interval '2 days' WHERE id = $1",
    )
    .bind(second.id)
    .execute(&db)
    .await
    .unwrap();
    assert!(
        registry::record_spend(&db, second.id, 1, 1_000, 4)
            .await
            .unwrap()
    );
    assert_eq!(registry::spent_cases_today(&db).await.unwrap(), 3);
    assert_eq!(registry::spent_cpu_today_ms(&db).await.unwrap(), 250);

    registry::insert_candidate(&db, &candidate('a', '1', "rule_search"))
        .await
        .unwrap();
    registry::insert_candidate(&db, &candidate('b', '2', "parameter_sweep"))
        .await
        .unwrap();
    let counts = registry::registry_counts(&db).await.unwrap();
    // Only counts, never the rows: this is what the ops page reads.
    assert_eq!(counts["candidates"]["submitted"].as_i64().unwrap(), 2);
    assert_eq!(counts["cycles"]["running"].as_i64().unwrap(), 2);
    assert!(
        counts["cycles"].get("queued").is_none(),
        "both cycles were claimed"
    );
    // Nothing here reaches research_shadow: the counts are registry aggregates only.
    assert!(counts["shadow"].is_null());
    assert_eq!(
        registry::read_cycle(&db, first.id)
            .await
            .unwrap()
            .unwrap()
            .spent_cases,
        3
    );
}

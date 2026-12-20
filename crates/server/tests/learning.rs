// SPDX-License-Identifier: AGPL-3.0-only
mod common;
use common::*;
use sqlx::PgPool;
use tandem_server::{MIGRATOR, learning::train};

const URL: &str = "/api/v1/me/learning";

#[sqlx::test(migrator = "MIGRATOR")]
async fn learning_is_separate_from_pairing_and_personal_data(db: PgPool) {
    let h = Harness::new(db.clone());
    let a = h.sign_in("alpha").await;
    let b = h.sign_in("beta").await;
    let (device, _) = h.pair(&a).await;
    assert_eq!(h.get(URL, &a).await.body["participating"], false);
    let yes = r#"{"participating":true}"#;
    assert_eq!(h.send("PUT", URL, &device, yes.into()).await.status, 403);
    assert_eq!(h.send("PUT", URL, &a, yes.into()).await.status, 204);
    assert_eq!(h.get(URL, &a).await.body["participating"], true);
    assert_eq!(h.get(URL, &b).await.body["participating"], false);
    train(&db, recent(0)).await.unwrap();
    assert_eq!(h.get(URL, &a).await.body["generation"], 0);
    assert_eq!(
        h.send("PUT", URL, &a, r#"{"participating":false}"#.into())
            .await
            .status,
        204
    );
    assert_eq!(h.get(URL, &a).await.body["participating"], false);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn shared_training_replays_once_and_forgets_on_deletion(db: PgPool) {
    sqlx::raw_sql("
    INSERT INTO users(id,handle) SELECT (lpad(to_hex(i),2,'0')||repeat('0',30))::uuid,'user'||i FROM generate_series(1,64) i;
    INSERT INTO devices(id,user_id,label,token_digest) SELECT id,id,handle,convert_to(handle,'UTF8') FROM users;
    INSERT INTO learning_members(user_id,joined_at) SELECT id,now()-interval '1 day' FROM users;
    INSERT INTO events(user_id,device_id,event_id,digest,occurred_at_ms,source_id,event_type,envelope)
    SELECT id,id,gen_random_uuid(),'x',floor(extract(epoch FROM now())/600)::bigint*600000-i*600000,
    'fixture',CASE WHEN i<14 THEN 'human.prompt.submit' ELSE 'agent.tool.start' END,
    jsonb_build_object('actor',CASE WHEN i<14 THEN 'human' ELSE 'agent' END)
    FROM users CROSS JOIN generate_series(4,23) i;
    ").execute(&db).await.unwrap();
    sqlx::query("INSERT INTO dirty_users(user_id) SELECT id FROM users LIMIT 1")
        .execute(&db)
        .await
        .unwrap();
    train(&db, recent(0)).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT generation FROM shared_learner")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    sqlx::query("DELETE FROM dirty_users")
        .execute(&db)
        .await
        .unwrap();
    for _ in 0..2 {
        train(&db, recent(0)).await.unwrap();
    }
    let (generation, n, t, brier, base): (i64, i32, i32, f64, f64) = sqlx::query_as(
        "SELECT generation,training_windows,test_windows,brier,baseline FROM shared_learner",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((generation, n, t), (1, 32 * 19, 16 * 19));
    assert!(brier < base);
    sqlx::raw_sql(
        "INSERT INTO users(id,handle) VALUES(gen_random_uuid(),'newcomer');
        INSERT INTO learning_members(user_id) SELECT id FROM users WHERE handle='newcomer';
        DELETE FROM users WHERE handle='newcomer';",
    )
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT generation FROM shared_learner")
            .fetch_one(&db)
            .await
            .unwrap(),
        1
    );
    let weights = || {
        sqlx::query_scalar::<_, serde_json::Value>("SELECT weights FROM shared_learner")
            .fetch_one(&db)
    };
    let original = weights().await.unwrap();
    assert!(original.as_array().unwrap().iter().all(|w| !w.is_null()));
    sqlx::query("DELETE FROM users WHERE handle='user4'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        weights().await.unwrap(),
        original,
        "test accounts never affect weights"
    );
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT brier IS NULL AND baseline IS NULL AND evaluated_at IS NULL FROM shared_learner"
        )
        .fetch_one(&db)
        .await
        .unwrap()
    );
    sqlx::query("DELETE FROM users WHERE handle='user2'")
        .execute(&db)
        .await
        .unwrap();
    let mut remaining = original.clone();
    remaining[0] = serde_json::Value::Null;
    assert_eq!(weights().await.unwrap(), remaining);
    train(&db, recent(0)).await.unwrap();
    let rebuilt = weights().await.unwrap();
    assert!(!rebuilt[0].is_null());
    for i in 1..4 {
        assert_eq!(rebuilt[i], original[i]);
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT generation FROM shared_learner")
            .fetch_one(&db)
            .await
            .unwrap(),
        2
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn calibration_refits_after_withdrawal_and_retention_until_support_is_lost(db: PgPool) {
    sqlx::raw_sql("
    INSERT INTO users(id,handle) SELECT (lpad(to_hex(i),2,'0')||repeat('0',30))::uuid,'user'||i FROM generate_series(1,64) i;
    INSERT INTO learning_members(user_id,joined_at) SELECT id,now()-interval '1 day' FROM users;
    INSERT INTO time_reviews SELECT id,floor(extract(epoch FROM now())/600)::bigint*600000-i*600000,
        'release-a',300000,120000,CASE WHEN get_byte(uuid_send(id),0)%4=0 THEN 5 ELSE 6 END
        FROM users CROSS JOIN generate_series(4,7) i;
    ").execute(&db).await.unwrap();
    tandem_server::time_learning::fit(&db).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM time_calibration_for('release-a')")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    sqlx::query("WITH discarded AS (DELETE FROM time_reviews RETURNING *)
        INSERT INTO time_reviews SELECT user_id,start_ms,release_digest,predicted_ms,adjustable_ms,6 FROM discarded")
        .execute(&db)
        .await
        .unwrap();
    tandem_server::time_learning::fit(&db).await.unwrap();
    let row:(i32,f64,f64,i32)=sqlx::query_as("SELECT adjustment,original_error_ms,calibrated_error_ms,test_windows FROM time_calibration_for('release-a')").fetch_one(&db).await.unwrap();
    assert_eq!(row, (2, 60000., 0., 64));
    // Withdrawal must not require the former fit lock or rewrite another member’s scores.
    let mut worker = db.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(893231075)")
        .execute(&mut *worker)
        .await
        .unwrap();
    sqlx::query("SELECT * FROM time_review_scores WHERE user_id=(SELECT id FROM users WHERE handle='user8') FOR UPDATE")
        .fetch_all(&mut *worker).await.unwrap();
    let mut leaving = db.begin().await.unwrap();
    sqlx::query("SET LOCAL lock_timeout='500ms'")
        .execute(&mut *leaving)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM learning_members WHERE user_id=(SELECT id FROM users WHERE handle='user4')",
    )
    .execute(&mut *leaving)
    .await
    .unwrap();
    leaving.commit().await.unwrap();
    worker.rollback().await.unwrap();
    let support = || {
        sqlx::query_scalar::<_, i32>("SELECT test_windows FROM time_calibration_for('release-a')")
            .fetch_one(&db)
    };
    assert_eq!(support().await.unwrap(), 60);
    sqlx::query("DELETE FROM time_reviews WHERE start_ms=(SELECT min(start_ms) FROM time_reviews)")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(support().await.unwrap(), 45);
    sqlx::query("DELETE FROM time_reviews WHERE get_byte(uuid_send(user_id),0)%4=0")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM time_calibration_for('release-a')")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn calibration_weights_members_equally_across_worker_batches(db: PgPool) {
    // All test members precede 4,992 newer reviews. Half submitted only three answers.
    sqlx::raw_sql("
        INSERT INTO users(id,handle) SELECT (lpad(to_hex(i),2,'0')||repeat('0',30))::uuid,'user'||i FROM generate_series(0,255) i;
        INSERT INTO learning_members(user_id) SELECT id FROM users;
        INSERT INTO time_reviews
        SELECT id,(i + CASE WHEN cohort%4=0 THEN 0 ELSE 26 END)*600000,
            'release-a',300000,120000,CASE WHEN cohort%8=0 THEN 7 ELSE 6 END
        FROM (SELECT id,get_byte(uuid_send(id),0) cohort FROM users) members
        CROSS JOIN generate_series(1,26) i WHERE cohort%8<>0 OR i<=3;
    ").execute(&db).await.unwrap();
    tandem_server::time_learning::fit(&db).await.unwrap();
    tandem_server::time_learning::fit(&db).await.unwrap();
    let row: (i32, f64, f64) = sqlx::query_as(
        "SELECT test_windows,original_error_ms,calibrated_error_ms FROM time_calibration_for('release-a')",
    ).fetch_one(&db).await.unwrap();
    assert_eq!(row, (32 * (3 + 24), 90000., 30000.));
}

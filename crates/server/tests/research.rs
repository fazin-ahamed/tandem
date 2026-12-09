// SPDX-License-Identifier: AGPL-3.0-only
//! Optional research help against a real PostgreSQL database: nothing before agreement, four fields and no more,
//! no account beside an answer, and no effect on anyone's hours.

mod common;

use common::*;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use tandem_server::{MIGRATOR, research};

const ANSWERS: &str = "/api/v1/research/contributions";
const CHOICE: &str = "/api/v1/me/research-preferences";

fn answer(id: &str) -> Value {
    json!({"scenario_id": id, "scenario_version": 1, "response": "both", "schema_version": 1})
}

async fn kept(db: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM research_contributions")
        .fetch_one(db)
        .await
        .unwrap()
}

async fn put(h: &Harness, member: &Auth, body: Value) -> Reply {
    h.send("PUT", CHOICE, member, body.to_string()).await
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn nothing_is_kept_before_agreement_or_after_stopping(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("ada").await;

    let before = h.get(CHOICE, &member).await.body;
    assert_eq!(before["participating"], false);
    assert_eq!(
        before["invite"], false,
        "no counted time yet, so no question"
    );
    assert_eq!(
        h.post(ANSWERS, &member, answer("reading-docs"))
            .await
            .status,
        403
    );

    // Agreeing needs the version that was shown.
    assert_eq!(
        put(&h, &member, json!({"participating": true}))
            .await
            .status,
        409
    );
    assert_eq!(
        put(
            &h,
            &member,
            json!({"participating": true, "consent_version": 0})
        )
        .await
        .status,
        409
    );
    assert_eq!(kept(&db).await, 0);

    assert_eq!(
        put(
            &h,
            &member,
            json!({"participating": true, "consent_version": 1})
        )
        .await
        .status,
        204
    );
    assert_eq!(
        h.post(ANSWERS, &member, answer("reading-docs"))
            .await
            .status,
        204
    );
    assert_eq!(kept(&db).await, 1);

    assert_eq!(
        put(&h, &member, json!({"participating": false}))
            .await
            .status,
        204
    );
    assert_eq!(
        h.post(ANSWERS, &member, answer("long-build")).await.status,
        403
    );
    let after = h.get(CHOICE, &member).await.body;
    assert_eq!(
        (after["participating"].clone(), after["dismissed"].clone()),
        (json!(false), json!(true))
    );
    assert_eq!(
        kept(&db).await,
        1,
        "what was sent carries no account to remove it by"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_the_four_fields_of_a_known_example_are_accepted(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("ada").await;
    put(
        &h,
        &member,
        json!({"participating": true, "consent_version": 1}),
    )
    .await;

    for extra in ["note", "project", "events", "repo_url", "statistics"] {
        let mut body = answer("reading-docs");
        body[extra] = json!("anything");
        let reply = h.post(ANSWERS, &member, body).await;
        assert!(reply.status.is_client_error(), "{extra}: {}", reply.body);
    }
    for (field, value) in [
        ("response", json!("probably")),
        ("scenario_id", json!("my own project")),
        ("scenario_version", json!(2)),
        ("schema_version", json!(2)),
    ] {
        let mut body = answer("reading-docs");
        body[field] = value;
        let reply = h.post(ANSWERS, &member, body).await;
        assert!(reply.status.is_client_error(), "{field}: {}", reply.body);
    }
    assert_eq!(kept(&db).await, 0);

    // A repeat is accepted and discarded, so one account can't tip an example.
    for _ in 0..3 {
        assert_eq!(
            h.post(ANSWERS, &member, answer("reading-docs"))
                .await
                .status,
            204
        );
    }
    assert_eq!(kept(&db).await, 1);

    // A device key is not a member agreeing.
    let (device, _) = h.pair(&member).await;
    let reply = h.post(ANSWERS, &device, answer("long-build")).await;
    assert!(reply.status.is_client_error(), "{}", reply.body);
    assert_eq!(kept(&db).await, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_answer_is_stored_with_no_account_and_changes_no_hours(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("ada").await;
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT column_name::text FROM information_schema.columns
         WHERE table_name = 'research_contributions' ORDER BY column_name",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        columns,
        [
            "received_on",
            "response",
            "scenario_id",
            "scenario_version",
            "schema_version"
        ]
    );

    let hours = h
        .get(
            "/api/v1/time?from=2026-01-01T00:00:00Z&to=2026-12-31T00:00:00Z",
            &member,
        )
        .await
        .body;
    put(
        &h,
        &member,
        json!({"participating": true, "consent_version": 1}),
    )
    .await;
    h.post(ANSWERS, &member, answer("scripted-input")).await;
    let again = h
        .get(
            "/api/v1/time?from=2026-01-01T00:00:00Z&to=2026-12-31T00:00:00Z",
            &member,
        )
        .await
        .body;
    assert_eq!(hours["total_milliseconds"], again["total_milliseconds"]);
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM dirty_users")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(queued, 0, "answering never asks for a recount");
    let row = sqlx::query("SELECT response, scenario_id FROM research_contributions")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("response"), "both");

    // Deleting the account removes the choice and the list of what was answered.
    let gone = h
        .delete("/api/v1/account", &member, json!({"confirm": "ada"}))
        .await;
    assert_eq!(gone.status, 204, "{}", gone.body);
    let choices: i64 = sqlx::query_scalar("SELECT count(*) FROM research_preferences")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(choices, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn saying_no_is_remembered(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("ada").await;
    assert_eq!(
        put(&h, &member, json!({"dismissed": true})).await.status,
        204
    );
    // A later write that says nothing about it leaves it dismissed.
    put(&h, &member, json!({"dismissed": false})).await;
    let state = h.get(CHOICE, &member).await.body;
    assert_eq!(
        (
            state["dismissed"].clone(),
            state["invite"].clone(),
            state["participating"].clone()
        ),
        (json!(true), json!(false), json!(false))
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn small_groups_are_never_reported(db: PgPool) {
    for (example, times) in [("reading-docs", 10), ("long-build", 9)] {
        for _ in 0..times {
            sqlx::query("INSERT INTO research_contributions VALUES ($1, 1, 'both', 1)")
                .bind(example)
                .execute(&db)
                .await
                .unwrap();
        }
    }
    let tallies = research::tallies(&db).await.unwrap();
    assert_eq!(tallies.len(), 1);
    assert_eq!(
        (tallies[0].scenario_id.as_str(), tallies[0].answers),
        ("reading-docs", 10)
    );
}

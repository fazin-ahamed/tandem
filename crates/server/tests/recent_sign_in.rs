// SPDX-License-Identifier: AGPL-3.0-only
//! Deleting the account and downloading the data need a sign-in from the last 10 minutes (PRD 16: owner + recent auth).
//! Hack Club sign-in asks for a fresh login when it's used to confirm the member again.

mod common;

use common::hackclub::{self, attempt, complete, id_token, location, session_of};
use common::*;
use serde_json::json;
use sqlx::PgPool;
use tandem_server::{MIGRATOR, accounts};

/// Makes every session of this member look `minutes` old.
async fn age_sessions(db: &PgPool, handle: &str, minutes: i64) {
    sqlx::query(
        "UPDATE sessions SET created_at = now() - $2 * interval '1 minute'
         WHERE user_id = (SELECT id FROM users WHERE handle = $1)",
    )
    .bind(handle)
    .bind(minutes)
    .execute(db)
    .await
    .unwrap();
}

/// Gives the member a connected Hack Club account, so they can sign in again by themselves.
async fn connect_hack_club(db: &PgPool, handle: &str) {
    sqlx::query(
        "INSERT INTO identities (issuer, subject, user_id)
         SELECT 'https://auth.test', 'ident!' || handle, id FROM users WHERE handle = $1",
    )
    .bind(handle)
    .execute(db)
    .await
    .unwrap();
}

async fn exists(db: &PgPool, handle: &str) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE handle = $1)")
        .bind(handle)
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleting_needs_a_sign_in_from_the_last_ten_minutes(db: PgPool) {
    let (h, _mock) = hackclub::harness(db.clone()).await;
    let member = h.sign_in("careful-one").await;
    connect_hack_club(&db, "careful-one").await;
    age_sessions(&db, "careful-one", 11).await;

    let refused = h
        .delete(
            "/api/v1/account",
            &member,
            json!({"confirm": "careful-one"}),
        )
        .await;
    assert_eq!(refused.status, 403, "{}", refused.body);
    assert_eq!(
        refused.body["code"], "recent_sign_in_required",
        "{}",
        refused.body
    );
    assert!(
        exists(&db, "careful-one").await,
        "a refused delete removes nothing"
    );

    // Signing in again makes a fresh session, and only that one can delete.
    let code = accounts::invite(&db, "careful-one").await.unwrap();
    let fresh = h.login(&code).await;
    let deleted = h
        .delete("/api/v1/account", &fresh, json!({"confirm": "careful-one"}))
        .await;
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    assert!(!exists(&db, "careful-one").await);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn old_and_fresh_sessions_are_judged_one_by_one(db: PgPool) {
    let (h, _mock) = hackclub::harness(db.clone()).await;
    let old = h.sign_in("two-browsers").await;
    connect_hack_club(&db, "two-browsers").await;
    let code = accounts::invite(&db, "two-browsers").await.unwrap();
    let new = h.login(&code).await;
    // Only the first browser's session is old. The second one is still recent, so it may export.
    sqlx::query("UPDATE sessions SET created_at = now() - interval '11 minutes' WHERE digest = $1")
        .bind(auth_digest(&old))
        .execute(&db)
        .await
        .unwrap();
    let stale = h.get("/api/v1/export", &old).await;
    assert_eq!(stale.status, 403, "{}", stale.body);
    assert_eq!(stale.body["code"], "recent_sign_in_required");
    assert_eq!(h.get("/api/v1/export", &new).await.status, 200);
}

/// The stored digest of a browser's session, which is what the tests age.
fn auth_digest(auth: &Auth) -> Vec<u8> {
    let cookie = auth.cookie.as_deref().unwrap();
    let value = cookie.strip_prefix("tandem_session=").unwrap();
    tandem_server::auth::digest(value)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn nine_minutes_is_recent_and_eleven_is_not_for_exporting(db: PgPool) {
    let (h, _mock) = hackclub::harness(db.clone()).await;
    let member = h.sign_in("download-day").await;
    connect_hack_club(&db, "download-day").await;
    age_sessions(&db, "download-day", 9).await;
    assert_eq!(h.get("/api/v1/export", &member).await.status, 200);
    age_sessions(&db, "download-day", 11).await;
    let refused = h.get("/api/v1/export", &member).await;
    assert_eq!(refused.status, 403, "{}", refused.body);
    assert_eq!(refused.body["code"], "recent_sign_in_required");
    let code = accounts::invite(&db, "download-day").await.unwrap();
    let fresh = h.login(&code).await;
    assert_eq!(h.get("/api/v1/export", &fresh).await.status, 200);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_wrong_handle_is_refused_even_from_a_fresh_session(db: PgPool) {
    let h = Harness::new(db.clone());
    let member = h.sign_in("guarded").await;
    let wrong = h
        .delete("/api/v1/account", &member, json!({"confirm": "guarded-x"}))
        .await;
    assert_eq!(wrong.status, 400, "{}", wrong.body);
    assert!(exists(&db, "guarded").await);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn hack_club_asks_for_a_login_only_when_confirming_the_member(db: PgPool) {
    let (h, mock) = hackclub::harness(db.clone()).await;
    let first = attempt(&h, "next=/", None).await;
    let signed_in = complete(
        &h,
        &mock,
        &first,
        id_token(&mock, &first.nonce, "ident!plain"),
        None,
    )
    .await;
    assert_eq!(signed_in.status, 303, "{}", signed_in.body);
    let session = session_of(&signed_in).expect("a session");

    // A plain sign-in and a link keep using Hack Club's existing session.
    let plain = attempt(&h, "next=/", None).await;
    assert!(plain.authorize.query_pairs().all(|(k, _)| k != "prompt"));
    let linking = attempt(&h, "link=true", Some(session.as_str())).await;
    assert!(linking.authorize.query_pairs().all(|(k, _)| k != "prompt"));

    // Confirming the member asks Hack Club to log them in again.
    let confirm = attempt(
        &h,
        "reauth=true&next=/settings%3Fdelete%3D1",
        Some(session.as_str()),
    )
    .await;
    assert!(
        confirm
            .authorize
            .query_pairs()
            .any(|(k, v)| k == "prompt" && v == "login"),
        "{}",
        confirm.authorize
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn hack_club_confirmation_gives_a_fresh_session_for_the_same_member(db: PgPool) {
    let (h, mock) = hackclub::harness(db.clone()).await;
    let first = attempt(&h, "next=/", None).await;
    let signed_in = complete(
        &h,
        &mock,
        &first,
        id_token(&mock, &first.nonce, "ident!returning"),
        None,
    )
    .await;
    let old = session_of(&signed_in).expect("a session");
    age_sessions(&db, &handle_of(&db, "ident!returning").await, 11).await;
    let stale = h
        .send(
            "DELETE",
            "/api/v1/account",
            &Auth {
                cookie: Some(old.clone()),
                origin: Some(ORIGIN),
                ..Default::default()
            },
            json!({"confirm": handle_of(&db, "ident!returning").await}).to_string(),
        )
        .await;
    assert_eq!(
        stale.body["code"], "recent_sign_in_required",
        "{}",
        stale.body
    );

    let confirm = attempt(
        &h,
        "reauth=true&next=/settings%3Fdelete%3D1",
        Some(old.as_str()),
    )
    .await;
    let reply = complete(
        &h,
        &mock,
        &confirm,
        id_token(&mock, &confirm.nonce, "ident!returning"),
        Some(old.as_str()),
    )
    .await;
    assert_eq!(reply.status, 303, "{}", reply.body);
    assert_eq!(location(&reply), "/settings?delete=1");
    let fresh = session_of(&reply).expect("a new session");
    assert_ne!(fresh, old);

    let handle = handle_of(&db, "ident!returning").await;
    let deleted = h
        .send(
            "DELETE",
            "/api/v1/account",
            &Auth {
                cookie: Some(fresh),
                origin: Some(ORIGIN),
                ..Default::default()
            },
            json!({"confirm": handle}).to_string(),
        )
        .await;
    assert_eq!(deleted.status, 204, "{}", deleted.body);
}

async fn handle_of(db: &PgPool, subject: &str) -> String {
    sqlx::query_scalar(
        "SELECT u.handle FROM users u JOIN identities i ON i.user_id = u.id WHERE i.subject = $1",
    )
    .bind(subject)
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn hack_club_confirmation_refuses_another_account(db: PgPool) {
    let (h, mock) = hackclub::harness(db.clone()).await;
    let first = attempt(&h, "next=/", None).await;
    let signed_in = complete(
        &h,
        &mock,
        &first,
        id_token(&mock, &first.nonce, "ident!mine"),
        None,
    )
    .await;
    let session = session_of(&signed_in).expect("a session");
    let confirm = attempt(
        &h,
        "reauth=true&next=/settings%3Fdelete%3D1",
        Some(session.as_str()),
    )
    .await;
    let reply = complete(
        &h,
        &mock,
        &confirm,
        id_token(&mock, &confirm.nonce, "ident!someone-else"),
        Some(session.as_str()),
    )
    .await;
    assert_eq!(
        location(&reply),
        "/settings?error=wrong_account",
        "{}",
        reply.body
    );
    assert!(
        session_of(&reply).is_none(),
        "no session for another account"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn hack_club_confirmation_needs_a_signed_in_browser(db: PgPool) {
    let (h, _mock) = hackclub::harness(db.clone()).await;
    let reply = h
        .send(
            "GET",
            "/api/v1/auth/hackclub/start?reauth=true",
            &Auth::default(),
            String::new(),
        )
        .await;
    assert_eq!(reply.status, 303, "{}", reply.body);
    assert_eq!(location(&reply), "/login?error=signed_out");
    let states: i64 = sqlx::query_scalar("SELECT count(*) FROM sign_in_states")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(states, 0, "nothing is started without a session");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_member_who_cannot_sign_in_again_alone_can_always_leave_with_their_data(db: PgPool) {
    // Hack Club is on, but this member signs in with invite codes only.
    let (h, _mock) = hackclub::harness(db.clone()).await;
    let member = h.sign_in("invite-only").await;
    age_sessions(&db, "invite-only", 60 * 24 * 10).await;
    assert_eq!(h.get("/api/v1/export", &member).await.status, 200);
    let deleted = h
        .delete(
            "/api/v1/account",
            &member,
            json!({"confirm": "invite-only"}),
        )
        .await;
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    assert!(!exists(&db, "invite-only").await);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_old_session_cannot_disconnect_hack_club_to_get_around_the_rule(db: PgPool) {
    let (h, _mock) = hackclub::harness(db.clone()).await;
    let member = h.sign_in("stolen-cookie").await;
    connect_hack_club(&db, "stolen-cookie").await;
    age_sessions(&db, "stolen-cookie", 11).await;
    let refused = h
        .delete("/api/v1/auth/hackclub", &member, json!(null))
        .await;
    assert_eq!(refused.status, 403, "{}", refused.body);
    assert_eq!(refused.body["code"], "recent_sign_in_required");
    let refused = h
        .delete(
            "/api/v1/account",
            &member,
            json!({"confirm": "stolen-cookie"}),
        )
        .await;
    assert_eq!(refused.status, 403, "{}", refused.body);
    assert!(exists(&db, "stolen-cookie").await);
}

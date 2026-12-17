// SPDX-License-Identifier: AGPL-3.0-only
//! A program that signed someone in with Hack Club can match them to their Tandem hours, but only when the member
//! allowed it, and only with Hack Club's own ID of the account.

mod common;

use common::*;
use sqlx::PgPool;
use tandem_server::MIGRATOR;

async fn link(h: &Harness, handle: &str) {
    sqlx::query(
        "INSERT INTO identities (issuer, subject, user_id, verification_status, ysws_eligible)
         SELECT 'https://auth.hackclub.test', 'ident!abc123', id, 'verified', true FROM users WHERE handle = $1",
    )
    .bind(handle)
    .execute(&h.state.db)
    .await
    .unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_an_app_given_identity_read_learns_the_hack_club_account(db: PgPool) {
    let h = Harness::new(db);
    let member = h.sign_in("matched").await;
    link(&h, "matched").await;

    let plain = authorize(&h, &member, "profile:read", None).await;
    let reply = h.get("/api/v1/me", &bearer(&plain)).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert!(reply.body["hackclub"].is_null(), "{}", reply.body);

    let allowed = authorize(&h, &member, "profile:read identity:read", None).await;
    let reply = h.get("/api/v1/me", &bearer(&allowed)).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.body["hackclub"]["subject"], "ident!abc123");
    assert_eq!(reply.body["hackclub"]["verification_status"], "verified");
    assert_eq!(reply.body["hackclub"]["ysws_eligible"], true);

    // The member's own page never shows the provider's ID, and a member with no link has none to show.
    let own = h.get("/api/v1/me", &member).await;
    assert!(
        own.body["hackclub"].get("subject").is_none(),
        "{}",
        own.body
    );
    let other = h.sign_in("unlinked").await;
    let token = authorize(&h, &other, "profile:read identity:read", None).await;
    let reply = h.get("/api/v1/me", &bearer(&token)).await;
    assert!(reply.body["hackclub"].is_null());
}

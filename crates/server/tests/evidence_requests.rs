// SPDX-License-Identifier: AGPL-3.0-only
//! Auditor evidence requests (PRD §14.3, addendum §5.3 and §8.1; tests I35, I37, M48, M49). A program gets one
//! number and a status unless the member approves more, the sample it is shown is drawn by a seed the server picked
//! after the pin existed, and nothing about the member's other work leaks to an app that was not granted it.

mod common;

use common::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tandem_server::{MIGRATOR, retention};
use uuid::Uuid;

const ALL: &str =
    "profile:read projects:read time:read measurements:create analytics:read evidence:read";

/// A member with two projects and credit on both, and a pin the app made itself.
/// Returns (member, app token, the pinned project, the other project, measurement id).
async fn setup(h: &Harness) -> (Auth, String, Uuid, Uuid, Uuid) {
    let member = h.sign_in("audited-builder").await;
    let (device, device_id) = h.pair(&member).await;
    let project = h.project(&device, "Audited").await;
    let other = h.project(&device, "Private").await;
    let mut events = Events {
        device: device_id,
        sequence: 0,
    };
    // One hour-aligned clock keeps the first heartbeat exactly on the last edit
    // and avoids splitting an interval across UTC days. A 1 ms lead earns a legacy span.
    let anchor = recent(0).div_euclid(60 * M) * 60 * M;
    let recent = |n: i64| anchor - n * M;
    let batch: Vec<Value> = (0..6)
        .flat_map(|i| {
            [
                events.typing(recent(600 - i * 60), 10 * M - 250, project),
                events.heartbeat(recent(300 - i * 30), project, "vscode", Some("rust")),
                events.typing(recent(500 - i * 60), 8 * M, other),
            ]
        })
        .collect();
    let sent = h
        .post("/api/v1/events/batch", &device, json!({"events": batch}))
        .await;
    assert!(sent.status.is_success(), "{}", sent.body);
    h.drain().await;

    let token = authorize(h, &member, ALL, None).await;
    let app = bearer(&token);
    let window = format!(
        "from={}&to={}",
        iso(recent(24 * 60)),
        iso(chrono::Utc::now().timestamp_millis())
    );
    let time = h
        .get(&format!("/api/v1/projects/{project}/time?{window}"), &app)
        .await;
    assert_eq!(time.status, 200, "{}", time.body);
    let pinned = h
        .send_with(
            "POST",
            "/api/v1/measurements",
            &app,
            json!({"project_id": project, "from": time.body["from"], "to": time.body["to"],
                   "expected_revision": time.body["revision"]})
            .to_string(),
            &[("idempotency-key", "pin-1")],
        )
        .await;
    assert_eq!(pinned.status, 201, "{}", pinned.body);
    let id = pinned.body["id"].as_str().unwrap().parse().unwrap();
    (member, token, project, other, id)
}

async fn ask(h: &Harness, token: &str, measurement: Uuid, body: Value) -> Reply {
    h.post(
        &format!("/api/v1/measurements/{measurement}/evidence-requests"),
        &bearer(token),
        body,
    )
    .await
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_request_publishes_the_seed_commitment_and_nothing_else(db: PgPool) {
    let h = Harness::new(db);
    let (_member, token, _project, _other, measurement) = setup(&h).await;

    let made = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "r1", "purpose": "verification", "extra": []}),
    )
    .await;
    assert_eq!(made.status, 201, "{}", made.body);
    // M48: the default answer is still one number and its status, plus the commitment to a seed not yet revealed.
    let commitment = made.body["seed_commitment"].as_str().unwrap();
    assert_eq!(commitment.len(), 64, "sha256 as hex: {commitment}");
    assert_eq!(made.body["status"], "ready", "{}", made.body);
    assert_eq!(made.body["summary"]["total_seconds"], 3598);
    assert!(
        made.body["note"]
            .as_str()
            .unwrap()
            .contains("can miss problems")
    );
    for withheld in [
        "seed", "sample", "coverage", "details", "evidence", "app_name",
    ] {
        assert!(
            made.body.get(withheld).is_none_or(Value::is_null),
            "{withheld} must not be in the request reply: {}",
            made.body
        );
    }

    // The same app, pin and key give back the same request, with the same commitment.
    let again = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "r1", "purpose": "verification", "extra": []}),
    )
    .await;
    assert_eq!(again.status, 201, "{}", again.body);
    assert_eq!(again.body["id"], made.body["id"]);
    assert_eq!(again.body["seed_commitment"], made.body["seed_commitment"]);

    // The same key for something else is refused rather than quietly changed.
    let moved = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "r1", "purpose": "dispute", "extra": []}),
    )
    .await;
    assert_eq!(moved.status, 409, "{}", moved.body);
    assert_eq!(moved.body["code"], "idempotency_mismatch");

    // Reading the result reveals a seed that hashes to the published commitment.
    let id = made.body["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    let result = h
        .get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
        .await;
    assert_eq!(result.status, 200, "{}", result.body);
    let seed = result.body["seed"].as_str().unwrap();
    assert_eq!(seed.len(), 64);
    assert_eq!(
        hex(&Sha256::digest(hex_bytes(seed))),
        commitment,
        "the revealed seed must match the commitment published at request time"
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_bytes(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn routine_intervals_are_random_and_stable_on_one_connection(db: PgPool) {
    let h = Harness::new(db);
    let (_member, token, project, _other, measurement) = setup(&h).await;
    let made = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "r2", "purpose": "audit"}),
    )
    .await;
    let id = made.body["id"].as_str().unwrap().parse::<Uuid>().unwrap();

    // The evidence transaction must not wait for a second connection while
    // it holds the grant lock. Exercise the real route with a one-slot pool.
    let db = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with((*h.state.db.connect_options()).clone())
        .await
        .unwrap();
    let single = Harness::new(db);
    let first = single
        .get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
        .await;
    assert_eq!(first.status, 200, "{}", first.body);
    let sample = first.body["sample"].as_array().unwrap();
    assert!(!sample.is_empty(), "{}", first.body);
    assert!(
        sample.len() <= 15,
        "12 random plus up to 3 risk: {}",
        sample.len()
    );
    // These are six ordinary typing intervals. No heartbeat qualified for
    // credit, so even the longest interval must have a genuine seeded draw.
    assert_eq!(first.body["coverage"]["risk"], 0, "{sample:?}");
    assert_eq!(sample.len(), 6);
    for row in sample {
        assert_eq!(row["selection"], "random");
        assert_eq!(row["reason"], "HUMAN_EDIT");
        assert!(!row["explanation"].as_str().unwrap().is_empty(), "{row}");
        assert!(
            row["project_id"].is_string() && row["start"].is_string() && row["seconds"].is_number()
        );
        assert_eq!(row["project_id"], project.to_string());
    }
    let coverage = &first.body["coverage"];
    assert_eq!(coverage["sampling_basis"], "rows_v1");
    assert_eq!(coverage["intervals_sampled"], sample.len());
    assert!(coverage["intervals_total"].as_u64().unwrap() as usize >= sample.len());
    assert_eq!(
        coverage["random"].as_u64().unwrap() + coverage["risk"].as_u64().unwrap(),
        sample.len() as u64
    );
    assert_eq!(
        coverage["seconds_total"],
        first.body["summary"]["total_seconds"]
    );
    assert!(
        coverage["seconds_sampled"].as_i64().unwrap()
            <= coverage["seconds_total"].as_i64().unwrap()
    );

    let sampled_ms: i64 = sample
        .iter()
        .map(|s| s["credited_ms"].as_i64().unwrap())
        .sum();
    assert_eq!(sampled_ms, 3_598_500); // Six times 599.750 s. Rounding each would lose four seconds.
    assert_eq!(coverage["credited_ms_sampled"], sampled_ms);
    assert_eq!(coverage["seconds_sampled"], sampled_ms / 1000);

    // Same seed, same sample: reading twice cannot show a friendlier stretch of time.
    let second = h
        .get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
        .await;
    assert_eq!(second.body["sample"], first.body["sample"]);
    assert_eq!(second.body["seed"], first.body["seed"]);

    // The evidence summary comes from the pinned revision, in the shape the pin's own evidence route returns.
    let pinned = h
        .get(
            &format!("/api/v1/measurements/{measurement}/evidence"),
            &bearer(&token),
        )
        .await;
    assert_eq!(
        first.body["evidence"], pinned.body,
        "{} vs {}",
        first.body["evidence"], pinned.body
    );
    assert_eq!(
        first.body["evidence"]["revision"],
        first.body["summary"]["revision"]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn extra_evidence_needs_the_owner_and_an_approval_runs_out(db: PgPool) {
    let h = Harness::new(db);
    let (member, token, _project, _other, measurement) = setup(&h).await;
    let made = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "r3", "purpose": "audit", "extra": ["intervals", "devices", "findings"]}),
    )
    .await;
    assert_eq!(made.status, 201, "{}", made.body);
    let id = made.body["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    assert_eq!(made.body["status"], "awaiting_owner", "{}", made.body);
    assert_eq!(
        made.body["extra"],
        json!(["devices", "findings", "intervals"])
    );

    // Before the owner says anything, the program sees the sample but none of the extra evidence.
    let early = h
        .get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
        .await;
    assert_eq!(early.status, 200, "{}", early.body);
    assert!(early.body["details"].is_null(), "{}", early.body);
    assert!(!early.body["sample"].as_array().unwrap().is_empty());

    // The owner sees the request and which app made it.
    let list = h.get("/api/v1/evidence-requests", &member).await;
    assert_eq!(list.status, 200, "{}", list.body);
    assert_eq!(list.body["requests"].as_array().unwrap().len(), 1);
    let shown = &list.body["requests"][0];
    assert_eq!(shown["id"], json!(id));
    assert_eq!(shown["app_name"], "Orchard");
    assert_eq!(shown["status"], "awaiting_owner");
    assert_eq!(shown["purpose"], "audit");
    assert!(
        shown.get("seed").is_none_or(Value::is_null),
        "the seed is the program's"
    );

    let grant = grant_of(&h.state.db, "Orchard").await;
    let pending = format!("/api/v1/evidence-requests?pending_for={grant}");
    let grants = h.get("/api/v1/grants", &member).await;
    let count = |body: &Value| {
        body.as_array()
            .unwrap()
            .iter()
            .find(|g| g["id"] == json!(grant))
            .unwrap()["pending_requests"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(count(&grants.body), 1);
    assert_eq!(
        h.get(&pending, &member).await.body["requests"],
        list.body["requests"]
    );
    let other = format!("/api/v1/evidence-requests?pending_for={}", Uuid::new_v4());
    assert_eq!(h.get(&other, &member).await.body["requests"], json!([]));
    assert_eq!(
        h.get(&format!("{other}&before={id}"), &member).await.status,
        404
    );

    // Approving opens the listed evidence and says for how long.
    let approved = h
        .post(
            &format!("/api/v1/evidence-requests/{id}/decision"),
            &member,
            json!({"decision": "approve", "days": 2}),
        )
        .await;
    assert_eq!(approved.status, 200, "{}", approved.body);
    assert_eq!(count(&h.get("/api/v1/grants", &member).await.body), 0);
    assert_eq!(h.get(&pending, &member).await.body["requests"], json!([]));
    assert_eq!(approved.body["status"], "ready");
    assert!(approved.body["approved_until"].is_string());

    let opened = h
        .get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
        .await;
    let details = &opened.body["details"];
    assert_eq!(
        details["intervals"].as_array().unwrap().len() as u64,
        opened.body["coverage"]["intervals_total"].as_u64().unwrap()
    );
    assert!(!details["devices"].as_array().unwrap().is_empty());
    // Device evidence is a closed shape: an id, the editor names, a count. Never a path or content.
    let device = &details["devices"][0];
    let mut fields = device.as_object().unwrap().keys().collect::<Vec<_>>();
    fields.sort_unstable();
    assert_eq!(fields, vec!["device_id", "events", "sources"]);
    assert!(details["findings"].is_array());

    // Past the approval, the same read withholds it again without the owner doing anything.
    sqlx::query(
        "UPDATE evidence_requests SET approved_until = now() - interval '1 minute' WHERE id = $1",
    )
    .bind(id)
    .execute(&h.state.db)
    .await
    .unwrap();
    let lapsed = h
        .get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
        .await;
    assert_eq!(lapsed.body["status"], "expired", "{}", lapsed.body);
    assert!(lapsed.body["details"].is_null(), "{}", lapsed.body);
    // The summary and the sample stay: they were never the private part.
    assert!(!lapsed.body["sample"].as_array().unwrap().is_empty());
    assert_eq!(lapsed.body["summary"]["total_seconds"], 3598);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_denial_closes_the_request_and_still_asks_what_was_read(db: PgPool) {
    let h = Harness::new(db);
    let (member, token, _project, _other, measurement) = setup(&h).await;
    let made = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "r4", "purpose": "dispute", "extra": ["intervals"]}),
    )
    .await;
    let id = made.body["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    let denied = h
        .post(
            &format!("/api/v1/evidence-requests/{id}/decision"),
            &member,
            json!({"decision": "deny"}),
        )
        .await;
    assert_eq!(denied.status, 200, "{}", denied.body);
    assert_eq!(denied.body["status"], "denied");
    assert!(denied.body["approved_until"].is_null());

    let after = h
        .get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
        .await;
    assert_eq!(after.status, 200, "{}", after.body);
    assert_eq!(after.body["status"], "denied");
    assert!(
        after.body["seed"].is_null(),
        "no sample without the seed: {}",
        after.body
    );
    assert!(after.body["sample"].is_null());
    assert!(after.body["details"].is_null());
    // One number and its status is all a refusal leaves.
    assert_eq!(after.body["summary"]["total_seconds"], 3598);

    // The member's log shows both the request and the read, with the app's name kept.
    let log = h.get("/api/v1/access-log", &member).await;
    let actions: Vec<&str> = log.body["reads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["action"].as_str().unwrap())
        .collect();
    assert_eq!(
        &actions[..2],
        &["evidence.read", "evidence.request"],
        "{actions:?}"
    );
    assert!(
        log.body["reads"][0]["app_name"] == "Orchard",
        "{}",
        log.body
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_revoked_grant_or_an_expired_pin_stops_the_read_immediately(db: PgPool) {
    let h = Harness::new(db);
    let (member, token, _project, _other, measurement) = setup(&h).await;
    let open = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "r5", "purpose": "audit", "extra": ["intervals"]}),
    )
    .await;
    let id = open.body["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    h.post(
        &format!("/api/v1/evidence-requests/{id}/decision"),
        &member,
        json!({"decision": "approve", "days": 7}),
    )
    .await;
    assert!(
        h.get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
            .await
            .body["details"]["intervals"]
            .is_array()
    );

    // I35: the grant is withdrawn. The approval it carried cannot outlive it.
    let grant = grant_of(&h.state.db, "Orchard").await;
    let revoked = h.remove(&format!("/api/v1/grants/{grant}"), &member).await;
    assert_eq!(revoked.status, 204, "{}", revoked.body);
    let blocked = h
        .get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
        .await;
    // The token dies with the grant, and even a token that outlived it would find nothing: the read joins the grant
    // on `revoked_at IS NULL` inside the locked transaction.
    assert!(
        matches!(blocked.status.as_u16(), 401 | 404),
        "revocation must block the read, got {}: {}",
        blocked.status,
        blocked.body
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM evidence_requests r JOIN grants g ON g.id = r.grant_id AND g.revoked_at IS NULL
             WHERE r.id = $1",
        )
        .bind(id)
        .fetch_one(&h.state.db)
        .await
        .unwrap(),
        0,
        "a revoked grant leaves no readable request"
    );
    assert!(
        !blocked.body.to_string().contains("sample") || blocked.body["sample"].is_null(),
        "nothing of the evidence is disclosed: {}",
        blocked.body
    );
    let asked = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "r6", "purpose": "audit"}),
    )
    .await;
    assert!(
        matches!(asked.status.as_u16(), 401 | 404),
        "{}: {}",
        asked.status,
        asked.body
    );
    // The owner's list drops it too.
    assert!(
        h.get("/api/v1/evidence-requests", &member).await.body["requests"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // An approval granted after the revocation cannot be made, and the request is gone for both sides.
    assert_eq!(
        h.post(
            &format!("/api/v1/evidence-requests/{id}/decision"),
            &member,
            json!({"decision": "approve"})
        )
        .await
        .status,
        404
    );
    // What was read before the revocation stays in the member's log, with the app's name.
    let log = h.get("/api/v1/access-log", &member).await;
    assert_eq!(log.status, 200, "{}", log.body);
    assert_eq!(
        log.body["reads"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["action"] == "evidence.read")
            .count(),
        1,
        "the read before the revocation is the only one: {}",
        log.body
    );
    assert!(
        log.body["reads"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["app_name"] == "Orchard")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_expired_pin_takes_its_requests_with_it(db: PgPool) {
    let h = Harness::new(db);
    let (_member, token, _project, _other, measurement) = setup(&h).await;
    let made = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "r7", "purpose": "audit", "extra": ["intervals"]}),
    )
    .await;
    assert_eq!(made.status, 201, "{}", made.body);
    let id = made.body["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    sqlx::query("UPDATE measurements SET expires_at = now() - interval '1 second' WHERE id = $1")
        .bind(measurement)
        .execute(&h.state.db)
        .await
        .unwrap();
    assert_eq!(
        h.get(&format!("/api/v1/evidence-requests/{id}"), &bearer(&token))
            .await
            .status,
        404,
        "an expired pin cannot be audited"
    );
    // Retention then removes the pin, and its requests go with it rather than dangling.
    retention::expire(&h.state, chrono::Utc::now().timestamp_millis())
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM evidence_requests WHERE measurement_id = $1"
        )
        .bind(measurement)
        .fetch_one(&h.state.db)
        .await
        .unwrap(),
        0,
        "the expired pin removed its requests"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_app_without_the_grant_sees_nothing_and_no_private_path(db: PgPool) {
    let h = Harness::new(db);
    let (member, token, project, other, measurement) = setup(&h).await;

    // I37: a second app is granted the other project only.
    let narrow = authorize(&h, &member, ALL, Some(vec![other])).await;
    for (label, reply) in [
        (
            "a request on a pin it was not granted",
            ask(
                &h,
                &narrow,
                measurement,
                json!({"request_key": "n1", "purpose": "audit"}),
            )
            .await,
        ),
        (
            "the other app's request",
            h.get(
                "/api/v1/evidence-requests/00000000-0000-0000-0000-000000000001",
                &bearer(&narrow),
            )
            .await,
        ),
    ] {
        assert_eq!(reply.status, 404, "{label}: {}", reply.body);
        // The reply is the shared error shape: no project name, no handle, no hint of what exists.
        let mut keys: Vec<&str> = reply
            .body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec!["code", "detail", "status", "title", "type"],
            "{label}: {}",
            reply.body
        );
        assert!(!reply.body.to_string().contains(&project.to_string()));
        assert!(!reply.body.to_string().contains("builder"));
        assert!(!reply.body.to_string().contains("Audited"));
    }

    // A pin the narrow app made for its own project is auditable, and only that one.
    let window = format!(
        "from={}&to={}",
        iso(recent(24 * 60)),
        iso(chrono::Utc::now().timestamp_millis())
    );
    let time = h
        .get(
            &format!("/api/v1/projects/{other}/time?{window}"),
            &bearer(&narrow),
        )
        .await;
    let own = h
        .send_with(
            "POST",
            "/api/v1/measurements",
            &bearer(&narrow),
            json!({"project_id": other, "from": time.body["from"], "to": time.body["to"]})
                .to_string(),
            &[("idempotency-key", "pin-2")],
        )
        .await;
    assert_eq!(own.status, 201, "{}", own.body);
    let mine: Uuid = own.body["id"].as_str().unwrap().parse().unwrap();
    let made = ask(
        &h,
        &narrow,
        mine,
        json!({"request_key": "n2", "purpose": "audit"}),
    )
    .await;
    assert_eq!(made.status, 201, "{}", made.body);
    assert_eq!(made.body["project_id"], other.to_string());
    let result = h
        .get(
            &format!(
                "/api/v1/evidence-requests/{}",
                made.body["id"].as_str().unwrap()
            ),
            &bearer(&narrow),
        )
        .await;
    assert_eq!(result.status, 200, "{}", result.body);
    for row in result.body["sample"].as_array().unwrap() {
        assert_eq!(
            row["project_id"],
            other.to_string(),
            "no other project's intervals"
        );
    }
    for row in result.body["evidence"]["credit"].as_array().unwrap() {
        assert_eq!(
            row["project_id"].as_str(),
            None::<&str>,
            "the summary is already project-scoped"
        );
    }
    // The first app cannot read the second app's request either.
    assert_eq!(
        h.get(
            &format!(
                "/api/v1/evidence-requests/{}",
                made.body["id"].as_str().unwrap()
            ),
            &bearer(&token)
        )
        .await
        .status,
        404
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_a_program_with_the_evidence_scope_can_ask(db: PgPool) {
    let h = Harness::new(db);
    let (member, token, project, _other, measurement) = setup(&h).await;

    // A session is the member themself, not an auditor: the route belongs to a program's grant.
    assert_eq!(
        h.post(
            &format!("/api/v1/measurements/{measurement}/evidence-requests"),
            &member,
            json!({"request_key": "s1", "purpose": "audit"})
        )
        .await
        .status,
        403
    );

    // An app without the evidence scope learns nothing, and gets the same shape it would for a pin that isn't there.
    let blind = authorize(
        &h,
        &member,
        "profile:read projects:read time:read measurements:create",
        None,
    )
    .await;
    let reply = ask(
        &h,
        &blind,
        measurement,
        json!({"request_key": "b1", "purpose": "audit"}),
    )
    .await;
    assert_eq!(reply.status, 403, "{}", reply.body);
    assert_eq!(reply.body["code"], "forbidden");
    assert_eq!(
        h.get(
            &format!("/api/v1/evidence-requests/{measurement}"),
            &bearer(&blind)
        )
        .await
        .status,
        403
    );
    // A project of another member is not visible to this app at all, so it cannot be pinned or audited.
    let stranger = h.sign_in("stranger").await;
    let (sdevice, _) = h.pair(&stranger).await;
    let sproject = h.project(&sdevice, "Someone else").await;
    assert_eq!(
        h.get(
            &format!(
                "/api/v1/projects/{sproject}/time?from={}&to={}",
                iso(recent(60)),
                iso(chrono::Utc::now().timestamp_millis())
            ),
            &bearer(&blind)
        )
        .await
        .status,
        404
    );
    assert_eq!(
        h.send_with(
            "POST",
            "/api/v1/measurements",
            &bearer(&blind),
            json!({"project_id": sproject, "from": iso(recent(600)), "to": iso(recent(60))})
                .to_string(),
            &[("idempotency-key", "pin-3")],
        )
        .await
        .status,
        404
    );
    // A pin made by the member, not by this app, is not the app's to audit.
    let own = h
        .send_with(
            "POST",
            "/api/v1/measurements",
            &member,
            json!({"project_id": project, "from": iso(recent(600)), "to": iso(recent(60))})
                .to_string(),
            &[("idempotency-key", "pin-4")],
        )
        .await;
    assert_eq!(own.status, 201, "{}", own.body);
    let own_id: Uuid = own.body["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        ask(
            &h,
            &token,
            own_id,
            json!({"request_key": "x1", "purpose": "audit"})
        )
        .await
        .status,
        404,
        "a pin the app didn't make is not its to audit"
    );
    // Bad purpose and unknown extra are refused before anything is stored.
    assert_eq!(
        ask(
            &h,
            &token,
            measurement,
            json!({"request_key": "b2", "purpose": "curiosity"})
        )
        .await
        .status,
        400
    );
    assert_eq!(
        ask(
            &h,
            &token,
            measurement,
            json!({"request_key": "b3", "purpose": "audit", "extra": ["prompts"]})
        )
        .await
        .status,
        400
    );
    assert_eq!(
        ask(
            &h,
            &token,
            measurement,
            json!({"request_key": "", "purpose": "audit"})
        )
        .await
        .status,
        400
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleting_an_app_removes_its_requests_and_keeps_the_log_name(db: PgPool) {
    let h = Harness::new(db);
    let (member, token, _project, _other, measurement) = setup(&h).await;
    let made = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "c1", "purpose": "audit", "extra": ["intervals"]}),
    )
    .await;
    assert_eq!(made.status, 201, "{}", made.body);
    async fn count(db: &PgPool) -> i64 {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM evidence_requests")
            .fetch_one(db)
            .await
            .unwrap()
    }
    assert_eq!(count(&h.state.db).await, 1);

    // Deleting the app takes its requests, and its access log entries stay with the name.
    let app_id: Uuid = sqlx::query_scalar("SELECT app_id FROM grants WHERE id = $1")
        .bind(grant_of(&h.state.db, "Orchard").await)
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    assert_eq!(
        h.remove(&format!("/api/v1/apps/{app_id}"), &member)
            .await
            .status,
        204
    );
    assert_eq!(count(&h.state.db).await, 0);
    // The pin went with the grant too, so an app cannot leave a hole in the member's data by being deleted.
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM measurements WHERE id = $1")
            .bind(measurement)
            .fetch_one(&h.state.db)
            .await
            .unwrap(),
        0
    );
    assert!(
        h.get("/api/v1/access-log", &member).await.body["reads"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["action"] == "evidence.request" && r["app_name"] == "Orchard"),
        "the log keeps the name of an app that no longer exists"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_member_deletion_removes_their_requests(db: PgPool) {
    let h = Harness::new(db);
    let (member, token, _project, _other, measurement) = setup(&h).await;
    let made = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "c2", "purpose": "audit"}),
    )
    .await;
    assert_eq!(made.status, 201, "{}", made.body);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM evidence_requests")
            .fetch_one(&h.state.db)
            .await
            .unwrap(),
        1
    );
    let gone = h
        .send(
            "DELETE",
            "/api/v1/account",
            &member,
            json!({"confirm": "audited-builder"}).to_string(),
        )
        .await;
    assert_eq!(gone.status, 204, "{}", gone.body);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM evidence_requests")
            .fetch_one(&h.state.db)
            .await
            .unwrap(),
        0
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn too_many_open_requests_on_one_pin_are_refused(db: PgPool) {
    let h = Harness::new(db);
    let (_member, token, _project, _other, measurement) = setup(&h).await;
    for i in 0..20 {
        let reply = ask(
            &h,
            &token,
            measurement,
            json!({"request_key": format!("many-{i}"), "purpose": "audit", "extra": ["intervals"]}),
        )
        .await;
        assert_eq!(reply.status, 201, "{}", reply.body);
    }
    let blocked = ask(
        &h,
        &token,
        measurement,
        json!({"request_key": "many-20", "purpose": "audit", "extra": ["intervals"]}),
    )
    .await;
    assert_eq!(blocked.status, 409, "{}", blocked.body);
    assert_eq!(blocked.body["code"], "request_limit");
    // Answering one makes room, because only unanswered requests count.
    let paged = h.get("/api/v1/evidence-requests?limit=1", &_member).await;
    assert_eq!(paged.status, 200, "{}", paged.body);
    assert_eq!(paged.body["requests"].as_array().unwrap().len(), 1);
    assert!(paged.body["next"].is_string(), "{}", paged.body);
    let first = paged.body["requests"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        h.post(
            &format!("/api/v1/evidence-requests/{first}/decision"),
            &_member,
            json!({"decision": "deny"})
        )
        .await
        .status,
        200
    );
    assert_eq!(
        ask(
            &h,
            &token,
            measurement,
            json!({"request_key": "many-20", "purpose": "audit", "extra": ["intervals"]})
        )
        .await
        .status,
        201
    );

    // Paging walks the list without repeating or skipping anything.
    let mut seen = Vec::new();
    let mut cursor: Value = Value::Null;
    for _ in 0..25 {
        let query = match cursor.as_str() {
            Some(before) => format!("/api/v1/evidence-requests?limit=3&before={before}"),
            None => "/api/v1/evidence-requests?limit=3".to_owned(),
        };
        let page = h.get(&query, &_member).await;
        assert_eq!(page.status, 200, "{}", page.body);
        for row in page.body["requests"].as_array().unwrap() {
            seen.push(row["id"].as_str().unwrap().to_owned());
        }
        cursor = page.body["next"].clone();
        if cursor.is_null() {
            break;
        }
    }
    let unique: std::collections::BTreeSet<&String> = seen.iter().collect();
    assert_eq!(
        unique.len(),
        seen.len(),
        "paging repeated a request: {seen:?}"
    );
    assert_eq!(seen.len(), 21, "{seen:?}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn scoped_dispute_only_releases_the_approved_two_minutes(db: PgPool) {
    let h = Harness::new(db.clone());
    let (owner, token, project, _, pin) = setup(&h).await;
    let start: i64 =
        sqlx::query_scalar("SELECT min(occurred_at_ms)+61234 FROM events WHERE project_id=$1")
            .bind(project)
            .fetch_one(&db)
            .await
            .unwrap();
    let end = start + 120000;
    let request = json!({"request_key":"dispute-1","purpose":"dispute","extra":["intervals"],
        "interval_from_ms":start,"interval_to_ms":end});
    for (field, value) in [
        ("interval_from_ms", json!(end)),
        ("interval_to_ms", json!(null)),
        ("interval_to_ms", json!(end + 2 * 86400000)),
        ("extra", json!(["devices", "intervals"])),
        ("purpose", json!("verification")),
    ] {
        let mut invalid = request.clone();
        invalid[field] = value;
        assert_eq!(ask(&h, &token, pin, invalid).await.status, 400);
    }
    let made = ask(&h, &token, pin, request.clone()).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let id = made.body["id"].as_str().unwrap();
    let url = format!("/api/v1/evidence-requests/{id}");
    assert_eq!(ask(&h, &token, pin, request.clone()).await.body["id"], id);
    let mut probe = request;
    probe["interval_from_ms"] = json!(start + 1);
    assert_eq!(ask(&h, &token, pin, probe.clone()).await.status, 409);
    probe["request_key"] = json!("another-key");
    assert_eq!(ask(&h, &token, pin, probe).await.status, 409);
    let waiting = h.get(&url, &bearer(&token)).await;
    for key in ["seed", "sample", "coverage", "evidence", "details"] {
        assert!(waiting.body.get(key).is_none(), "{key}");
    }
    let list = h.get("/api/v1/evidence-requests", &owner).await;
    let shown = &list.body["requests"][0];
    assert_eq!(shown["interval_from_ms"], start);
    assert_eq!(shown["interval_to_ms"], end);
    let approved = h
        .post(
            &format!("{url}/decision"),
            &owner,
            json!({"decision":"approve"}),
        )
        .await;
    assert_eq!(approved.status, 200, "{}", approved.body);
    let opened = h.get(&url, &bearer(&token)).await;
    assert_eq!(opened.status, 200, "{}", opened.body);
    for key in ["seed", "sample", "coverage", "evidence"] {
        assert!(opened.body.get(key).is_none(), "{key}");
    }
    let intervals = opened.body["details"]["intervals"].as_array().unwrap();
    assert_eq!(intervals.len(), 1);
    let row = &intervals[0];
    let ms = |key: &str| {
        chrono::DateTime::parse_from_rfc3339(row[key].as_str().unwrap())
            .unwrap()
            .timestamp_millis()
    };
    assert_eq!((ms("start"), ms("end")), (start, end));
    assert_eq!(row["credited_ms"], 120000);
    sqlx::query("UPDATE evidence_requests SET approved_until=now()-interval '1 second' WHERE measurement_id=$1")
        .bind(pin).execute(&db).await.unwrap();
    let expired = h.get(&url, &bearer(&token)).await;
    assert_eq!(expired.body["status"], "expired");
    assert!(expired.body.get("details").is_none());
}

fn pilot(db: PgPool) -> Harness {
    let mut config = tandem_server::Config::new(ORIGIN, tandem_engine::Policy::strict()).unwrap();
    config.scoped_review_pilot = true;
    let state = tandem_server::AppState::new(db, config);
    Harness {
        app: tandem_server::app(state.clone()),
        state,
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_fixed_requirement_cannot_disclose_a_timeline_or_be_repeated(db: PgPool) {
    let h = pilot(db.clone());
    let (owner, token, _, _, pin) = setup(&h).await;
    let request = json!({"request_key":"one","purpose":"verification","extra":["answer"],"required_direct_ms":1000});
    for (field, value) in [
        ("required_direct_ms", json!(0)),
        ("required_direct_ms", json!(null)),
        ("required_direct_ms", json!(93600000)),
        ("extra", json!(["answer", "intervals"])),
        ("purpose", json!("audit")),
        ("interval_to_ms", json!(5000)),
    ] {
        let mut invalid = request.clone();
        invalid[field] = value;
        assert_eq!(ask(&h, &token, pin, invalid).await.status, 400, "{field}");
    }
    let made = ask(&h, &token, pin, request.clone()).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let id = made.body["id"].as_str().unwrap();
    let url = format!("/api/v1/evidence-requests/{id}");
    let check = |value: &Value| {
        for key in ["seed", "coverage", "sample", "details", "evidence"] {
            assert!(value.get(key).is_none(), "{key} was disclosed");
        }
        assert!(value["summary"]["total_seconds"].is_null());
        assert_eq!(value["required_direct_ms"], 1000);
    };
    check(&made.body);
    let pending = h.get(&url, &bearer(&token)).await;
    check(&pending.body);
    assert!(pending.body["answer"].is_null());
    let list = h.get("/api/v1/evidence-requests", &owner).await;
    assert_eq!(list.body["requests"][0]["required_direct_ms"], 1000);
    assert_eq!(ask(&h, &token, pin, request.clone()).await.body["id"], id);
    let mut probe = request;
    probe["required_direct_ms"] = json!(999);
    assert_eq!(ask(&h, &token, pin, probe.clone()).await.status, 409);
    probe["request_key"] = json!("another");
    assert_eq!(ask(&h, &token, pin, probe.clone()).await.status, 409);
    let approved = h
        .post(
            &format!("{url}/decision"),
            &owner,
            json!({"decision":"approve"}),
        )
        .await;
    assert_eq!(approved.status, 200, "{}", approved.body);
    // The fixture has no local focus evidence. Its new lower bound is
    // empty even though it contains directly credited time.
    let scoped = h.get(&url, &bearer(&token)).await;
    assert_eq!(scoped.body["answer"], "unresolved");
    // A controlled legacy pin exercises the historical gates independently.
    sqlx::query("UPDATE measurements SET supported_direct_ms=NULL WHERE id=$1")
        .bind(pin)
        .execute(&db)
        .await
        .unwrap();
    for (status, provisional, expected) in [
        ("supported", false, "established"),
        ("limited", false, "unresolved"),
        ("supported", true, "unresolved"),
        ("inconsistent", false, "unresolved"),
    ] {
        sqlx::query("UPDATE measurements SET response=response || jsonb_build_object('status',$2::text,'provisional',$3::boolean) WHERE id=$1")
            .bind(pin).bind(status).bind(provisional).execute(&db).await.unwrap();
        let reply = h.get(&url, &bearer(&token)).await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        check(&reply.body);
        assert_eq!(reply.body["answer"], expected, "{}", reply.body);
    }
    sqlx::query("UPDATE evidence_requests SET approved_until=now()-interval '1 second' WHERE measurement_id=$1")
        .bind(pin).execute(&db).await.unwrap();
    let expired = h.get(&url, &bearer(&token)).await;
    check(&expired.body);
    assert!(expired.body["answer"].is_null());
    assert_eq!(ask(&h, &token, pin, probe).await.status, 409);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn new_direct_proof_is_local_to_the_claim_and_originating_device(db: PgPool) {
    let h = pilot(db.clone());
    let member = h.sign_in("range-builder").await;
    let (credentials, device) = h.pair(&member).await;
    let mut events = Events {
        device,
        sequence: 0,
    };
    let mut now = recent(20);
    for (name, offset, expected) in [
        ("local", -5000, 10000),
        ("old", -36 * 3600000, 0),
        ("lost", -5000, 4000),
    ] {
        now += 120_000;
        let project = h.project(&credentials, name).await;
        let mut batch = vec![
            events.event(
                now + offset,
                "focus.sample",
                "human",
                Some(project),
                json!({"surface":"editor","focused":true}),
            ),
            events.typing(now, 10_000, project),
        ];
        if name == "lost" {
            batch.push(events.event(
                now + 4000,
                "focus.sample",
                "human",
                Some(project),
                json!({"surface":"editor","focused":false}),
            ));
        }
        let sent = h
            .post(
                "/api/v1/events/batch",
                &credentials,
                json!({"events":batch}),
            )
            .await;
        assert_eq!(sent.status, 202, "{}", sent.body);
        h.drain().await;
        let pin = h
            .post(
                "/api/v1/measurements",
                &member,
                json!({"project_id":project,"from":iso(now-10000),"to":iso(now+20000)}),
            )
            .await;
        assert_eq!(pin.status, 201, "{}", pin.body);
        let id: Uuid = pin.body["id"].as_str().unwrap().parse().unwrap();
        let amount: i64 =
            sqlx::query_scalar("SELECT supported_direct_ms FROM measurements WHERE id=$1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(amount, expected, "{name} {}", pin.body);
        assert!(pin.body.get("supported_direct_ms").is_none());
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn pilot_sampling_is_frozen_on_the_request_across_restarts(db: PgPool) {
    let h = pilot(db.clone());
    let (_, token, _, _, measurement) = setup(&h).await;
    let made = ask(
        &h,
        &token,
        measurement,
        json!({"request_key":"time-audit","purpose":"audit"}),
    )
    .await;
    assert_eq!(made.status, 201);
    let url = format!(
        "/api/v1/evidence-requests/{}",
        made.body["id"].as_str().unwrap()
    );
    let first = h.get(&url, &bearer(&token)).await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert_eq!(first.body["coverage"]["sampling_basis"], "credited_ms_v1");
    assert_eq!(first.body["coverage"]["credited_ms_sampled"], 3_598_500);
    let reread = Harness::new(db).get(&url, &bearer(&token)).await;
    assert_eq!(reread.status, 200);
    for field in ["sample", "coverage", "seed_commitment"] {
        assert_eq!(first.body[field], reread.body[field]);
    }
}

/// Same edit, same approved requirement, independently authorized views.
/// Keeping focus state for a bounded prefix must never change the pin's total.
#[sqlx::test(migrator = "MIGRATOR")]
async fn continuity_needs_its_own_grant_and_is_frozen_at_the_pin(db: PgPool) {
    let h = pilot(db.clone());
    let owner = h.sign_in("window-builder").await;
    let (auth, device) = h.pair(&owner).await;
    let project = h.project(&auth, "one").await;
    let mut events = Events {
        device,
        sequence: 0,
    };
    let t = recent(45) / 1000 * 1000;
    let focus = events.event(
        t - 20_001,
        "focus.sample",
        "human",
        Some(project),
        json!({"surface":"editor","focused":true}),
    );
    let edit = events.typing(t, 10_000, project);
    let sent = h
        .post(
            "/api/v1/events/batch",
            &auth,
            json!({"events":[focus,edit]}),
        )
        .await;
    assert_eq!(sent.status, 202, "{}", sent.body);
    h.drain().await;
    let strict = authorize(&h, &owner, ALL, Some(vec![project])).await;
    let authorized = authorize(
        &h,
        &owner,
        &format!("{ALL} evidence:continuity"),
        Some(vec![project]),
    )
    .await;
    let mut urls = Vec::new();
    let mut revision = None;
    for (token, start, total, proof) in [
        (&strict, t - 20_000, 10000, 0),
        (&authorized, t - 20_000, 10000, 10000),
        (&strict, t + 5_000, 5000, 0),
        (&authorized, t + 5_000, 5000, 5000),
    ] {
        let pin = h
            .post(
                "/api/v1/measurements",
                &bearer(token),
                json!({"project_id":project,"from":iso(start),"to":iso(t+20000)}),
            )
            .await;
        assert_eq!(pin.status, 201, "{}", pin.body);
        assert_eq!(pin.body["total_milliseconds"], total);
        assert_eq!(
            *revision.get_or_insert_with(|| pin.body["revision"].clone()),
            pin.body["revision"]
        );
        let id: Uuid = pin.body["id"].as_str().unwrap().parse().unwrap();
        let supported: i64 =
            sqlx::query_scalar("SELECT supported_direct_ms FROM measurements WHERE id=$1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(supported, proof);
        let made = ask(&h, token, id, json!({"request_key":"verify","purpose":"verification","extra":["answer"],"required_direct_ms":total})).await;
        if start > t {
            // The clipped pin has its own support bound but cannot be used
            // for a second probe of this grant's overlapping requirement.
            assert_eq!(made.status, 409, "{}", made.body);
            continue;
        }
        assert_eq!(made.status, 201, "{}", made.body);
        let url = format!(
            "/api/v1/evidence-requests/{}",
            made.body["id"].as_str().unwrap()
        );
        let pending = h.get(&url, &bearer(token)).await;
        assert!(pending.body["answer"].is_null());
        let approved = h
            .post(
                &format!("{url}/decision"),
                &owner,
                json!({"decision":"approve"}),
            )
            .await;
        assert_eq!(approved.status, 200);
        urls.push((
            url,
            token,
            if proof == 0 {
                "unresolved"
            } else {
                "established"
            },
        ));
    }
    let barrier = events.event(
        t + 6_000,
        "focus.sample",
        "human",
        Some(project),
        json!({"surface":"editor","focused":false}),
    );
    assert_eq!(
        h.post("/api/v1/events/batch", &auth, json!({"events":[barrier]}))
            .await
            .status,
        202
    );
    h.drain().await;
    for (url, token, answer) in &urls {
        let result = h.get(url, &bearer(token)).await;
        assert_eq!(result.status, 200, "{}", result.body);
        assert_eq!(result.body["answer"], *answer);
        for field in [
            "sample",
            "details",
            "supported_direct_ms",
            "coverage",
            "seed",
        ] {
            assert!(result.body.get(field).is_none());
        }
    }
    sqlx::query("UPDATE grants SET revoked_at=now() WHERE 'evidence:continuity'=ANY(scopes)")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(h.get(&urls[1].0, &bearer(&authorized)).await.status, 401);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn recorder_focus_is_a_state_and_cannot_support_another_context(db: PgPool) {
    let h = pilot(db.clone());
    let owner = h.sign_in("editor").await;
    let (auth, device) = h.pair(&owner).await;
    let (other_auth, other_device) = h.pair(&owner).await;
    let project = h.project(&auth, "selected").await;
    let other = h.project(&auth, "unshared").await;
    let token = authorize(
        &h,
        &owner,
        &format!("{ALL} evidence:continuity"),
        Some(vec![project]),
    )
    .await;
    let mut events = Events {
        device,
        sequence: 0,
    };
    // Shape emitted by observe::editor: unknown/unknown VS Code state, then
    // 1 second of human navigation. Only the latter can provide duration.
    let mut now = recent(70) / 1000 * 1000;
    for (reason, expected) in [
        ("matched", 1000),
        ("other device", 0),
        ("other project", 0),
        ("switch", 0),
        ("boot", 0),
        ("no boot", 0),
        ("version", 0),
        ("unknown version", 0),
        ("source", 0),
        ("unobserved", 0),
        ("nonhuman", 0),
        ("revoke focus", 0),
    ] {
        now += 120_000;
        let mut focus = events.event(
            now - 2_001,
            "focus.sample",
            "unknown",
            Some(project),
            json!({"surface":"editor","focused":true}),
        );
        if reason == "no boot" {
            focus["boot_id"] = json!(Uuid::nil());
        }
        if reason == "unknown version" {
            focus["source_version"] = json!("unknown");
        }
        focus["actor_basis"] = json!("unknown");
        focus["project_basis"] = json!("local_root");
        let mut batch = vec![];
        if reason == "other device" {
            focus["device_id"] = json!(other_device);
            let reply = h
                .post(
                    "/api/v1/events/batch",
                    &other_auth,
                    json!({"events":[focus]}),
                )
                .await;
            assert_eq!(reply.body["results"][0]["status"], "accepted");
        } else {
            if reason == "other project" {
                focus["project_id"] = json!(other);
            }
            batch.push(focus);
        }
        if matches!(reason, "switch" | "revoke focus") {
            batch.push(events.event(
                now - 1_100,
                "focus.sample",
                "human",
                Some(if reason == "switch" { other } else { project }),
                json!({"surface":"editor","focused":reason=="switch"}),
            ));
        }
        let mut interaction = events.typing(now, 1000, project);
        interaction["project_basis"] = json!("local_root");
        interaction["payload"]["activity"] = json!("navigate");
        match reason {
            "source" => interaction["source_id"] = json!("other"),
            "no boot" => interaction["boot_id"] = json!(Uuid::nil()),
            "unknown version" => interaction["source_version"] = json!("unknown"),
            "boot" => interaction["boot_id"] = json!(Uuid::new_v4()),
            "version" => interaction["source_version"] = json!("2.0.0"),
            "unobserved" => interaction["actor_basis"] = json!("inferred_correlation"),
            "nonhuman" => {
                interaction["actor"] = json!("unknown");
                interaction["actor_basis"] = json!("unknown");
            }
            _ => {}
        }
        batch.push(interaction);
        let reply = h
            .post("/api/v1/events/batch", &auth, json!({"events":batch}))
            .await;
        if reason == "nonhuman" {
            assert_eq!(reply.body["results"][1]["status"], "rejected");
            continue;
        }
        assert!(
            reply.body["results"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["status"] == "accepted"),
            "{reason} {}",
            reply.body
        );
        h.drain().await;
        let pin = h
            .post(
                "/api/v1/measurements",
                &bearer(&token),
                json!({
                   "project_id":project,"from":iso(now-2_000),"to":iso(now+2_000)
                }),
            )
            .await;
        assert_eq!(pin.status, 201, "{reason} {}", pin.body);
        let id: Uuid = pin.body["id"].as_str().unwrap().parse().unwrap();
        let actual: i64 =
            sqlx::query_scalar("SELECT supported_direct_ms FROM measurements WHERE id=$1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(actual, expected, "{reason} {}", pin.body);
    }
}

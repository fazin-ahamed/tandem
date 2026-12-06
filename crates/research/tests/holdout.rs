// SPDX-License-Identifier: AGPL-3.0-only

//! Holdout discipline, exercised end to end with synthetic datasets: the split plan, the frozen manifest, the
//! one-shot release budget, the contamination audit, and the shape of what a candidate is handed.
//!
//! The datasets here are built from synthetic trace digests. That is evidence for the partition rules, the
//! budget and the audit. It is no evidence at all about whether a real holdout would be representative, which
//! needs real traces and a real label agreement process.

use anyhow::Result;
use chrono::Utc;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::BTreeSet;
use tandem_manifest::SigningKey;
use tandem_research::MIGRATOR;
use tandem_research::holdout::{
    CaseInput, Dimension, Draft, MANIFEST_DOMAIN, Member, Provenance, Purpose, SourceKind, Split,
    assert_candidate_blind, assert_clean, audit_contamination, available, consume, expire_stale,
    invalidate, manifest, members, register, retire, usage_ledger, verify_membership,
};
use tandem_research::scenario::Observations;
use uuid::Uuid;

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7u8; 32])
}

fn digest(c: char) -> String {
    format!("sha256:{}", c.to_string().repeat(64))
}

/// A synthetic digest in a labelled namespace: the leading pair separates trace fingerprints from group keys,
/// so a fixture cannot collide with itself by accident.
fn namespaced(kind: u8, slot: usize) -> String {
    format!("sha256:{kind:02x}{slot:062x}")
}

fn trace(index: usize) -> String {
    namespaced(0, index)
}

fn person(slot: usize) -> String {
    namespaced(1, slot)
}

fn project(slot: usize) -> String {
    namespaced(2, slot)
}

/// A synthetic dataset: `groups` participants with `per` traces each, so a split plan has work to do.
fn dataset(
    name: &str,
    purpose: Purpose,
    dimension: Dimension,
    groups: usize,
    per: usize,
    budget: i32,
) -> Draft {
    let members = (0..groups)
        .flat_map(|group| {
            let marker = char::from(b'a' + group as u8);
            (0..per).map(move |index| (group, marker, index))
        })
        .map(|(group, marker, index)| Member {
            trace_digest: trace(group * per + index),
            participant_key: Some(person(group)),
            project_key: Some(project(group * 3)),
            source_family: Some(SourceKind::Synthetic),
            generator_family: Some(format!("family-{marker}")),
            derived_from: None,
            occurred_at_ms: 1_795_903_200_000 + (group * per + index) as i64 * 60_000,
        })
        .collect();
    Draft {
        id: Uuid::new_v4(),
        name: name.into(),
        version: 1,
        purpose,
        dimension,
        members,
        access_budget: budget,
        expires_at_ms: Utc::now().timestamp_millis() + 86_400_000,
        provenance: Provenance {
            generator_version: "3.1.0".into(),
            seed_low: 1,
            seed_high: 500,
            source: "synthetic".into(),
            created_at_ms: 1_795_903_200_000,
        },
    }
}

/// A manifest with room to spare, written the way a validator tool would write it, so a test can attempt the
/// rows the split rules are supposed to refuse. The member count is declared above what is inserted.
async fn seed(db: &PgPool, id: Uuid, name: &str, dimension: Dimension) {
    let signature: Value = serde_json::to_value(
        Draft {
            id,
            name: name.into(),
            version: 1,
            purpose: Purpose::Validation,
            dimension,
            members: vec![Member {
                trace_digest: trace(0),
                participant_key: Some(person(0)),
                project_key: None,
                source_family: None,
                generator_family: None,
                derived_from: None,
                occurred_at_ms: 1,
            }],
            access_budget: 8,
            expires_at_ms: Utc::now().timestamp_millis() + 86_400_000,
            provenance: Provenance {
                generator_version: "3.1.0".into(),
                seed_low: 1,
                seed_high: 1,
                source: "synthetic".into(),
                created_at_ms: 1,
            },
        }
        .sign(&key())
        .unwrap(),
    )
    .unwrap();
    let held = id.simple().to_string();
    sqlx::query(
        "INSERT INTO validator.dataset_manifests (id, name, version, purpose, split_dimension,
                membership_digest, member_count, splits, provenance, access_budget, expires_at_ms, signature)
         VALUES ($1,$2,1,'validation',$6,$3,6,'{}'::jsonb,
            '{\"generator_version\": \"3.1.0\", \"seed_range\": [1, 1], \"source\": \"synthetic\",
              \"created_at_ms\": 1}'::jsonb, 8, $4, $5)",
    )
    .bind(id)
    .bind(name)
    .bind(format!("sha256:{held}{held}"))
    .bind(Utc::now().timestamp_millis() + 86_400_000)
    .bind(&signature)
    .bind(dimension.as_str())
    .execute(db)
    .await
    .unwrap();
}

async fn insert_member(
    db: &PgPool,
    manifest_id: Uuid,
    ordinal: i32,
    trace_digest: &str,
    split: Split,
    participant: Option<String>,
    derived_from: Option<String>,
) -> Result<u64> {
    let changed = sqlx::query(
        "INSERT INTO validator.dataset_members (manifest_id, ordinal, trace_digest, split, participant_key,
                derived_from, occurred_at_ms)
         VALUES ($1,$2,$3,$4,$5,$6,1000)",
    )
    .bind(manifest_id)
    .bind(ordinal)
    .bind(trace_digest)
    .bind(split.as_str())
    .bind(participant)
    .bind(derived_from)
    .execute(db)
    .await?;
    Ok(changed.rows_affected())
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_split_never_puts_one_participant_in_two_partitions(db: PgPool) {
    let draft = dataset(
        "participant-holdout",
        Purpose::Validation,
        Dimension::Participant,
        8,
        2,
        4,
    );
    let plan = draft.plan().unwrap();

    // Every split the plan can fill is filled, and a group never straddles two of them.
    let used: BTreeSet<&str> = plan.iter().map(|s| s.as_str()).collect();
    assert_eq!(used.len(), 4, "splits used: {used:?}");
    for (member, mine) in draft.members.iter().zip(&plan) {
        for (other, theirs) in draft.members.iter().zip(&plan) {
            if other.participant_key == member.participant_key {
                assert_eq!(mine, theirs, "one participant landed in two splits");
            }
        }
    }
    // The newest and the second-newest group are the release and regression partitions, whole: so a temporal
    // holdout is the most recent slice rather than a random one.
    assert_eq!(plan[14..], [Split::Release; 2]);
    assert_eq!(plan[12..14], [Split::Regression; 2]);

    assert!(register(&db, &draft, &key()).await.unwrap());
    let rows = members(&db, draft.id).await.unwrap();
    assert_eq!(rows.len(), 16);
    let pairs: BTreeSet<(&str, &str)> = rows
        .iter()
        .map(|row| {
            (
                row.participant_key.as_deref().unwrap_or_default(),
                row.split.as_str(),
            )
        })
        .collect();
    assert_eq!(
        pairs.len(),
        8,
        "one participant, one split, in the rows too"
    );
    assert_eq!(verify_membership(&db, draft.id).await.unwrap(), 16);
    let stored = manifest(&db, draft.id).await.unwrap().unwrap();
    assert_eq!(stored.splits["development"], 8);
    assert_eq!(stored.splits["validation"], 4);
    assert_eq!(stored.splits["regression"], 2);
    assert_eq!(stored.splits["release"], 2);
    assert_eq!(stored.splits["held_out"], Value::Null);

    // A dataset with two groups has no room for a development half: the last group is the holdout and the
    // one before it is the regression set, and a single group is held out whole.
    let thin = dataset(
        "thin-holdout",
        Purpose::Validation,
        Dimension::Participant,
        2,
        3,
        4,
    );
    let thin_plan = thin.plan().unwrap();
    assert_eq!(thin_plan[..3], [Split::Regression; 3]);
    assert_eq!(thin_plan[3..], [Split::Release; 3]);
    assert!(register(&db, &thin, &key()).await.unwrap());
    assert_eq!(verify_membership(&db, thin.id).await.unwrap(), 6);
    assert_eq!(
        dataset(
            "one-group",
            Purpose::Validation,
            Dimension::Participant,
            1,
            2,
            2
        )
        .plan()
        .unwrap(),
        vec![Split::HeldOut; 2]
    );

    // The other split dimensions obey the same rule: a group is assigned whole.
    for dimension in [Dimension::Project, Dimension::GeneratorFamily] {
        let other = dataset(
            match dimension {
                Dimension::Project => "by-project",
                _ => "by-generator",
            },
            Purpose::Validation,
            dimension,
            6,
            2,
            3,
        );
        let planned = other.plan().unwrap();
        for (member, mine) in other.members.iter().zip(&planned) {
            for (peer, theirs) in other.members.iter().zip(&planned) {
                if member.group(dimension) == peer.group(dimension) {
                    assert_eq!(mine, theirs, "{dimension:?} split a group");
                }
            }
        }
        assert_eq!(planned.iter().filter(|s| **s == Split::Release).count(), 2);
        assert!(register(&db, &other, &key()).await.unwrap());
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_transformed_copy_follows_the_trace_it_came_from(db: PgPool) {
    // An augmented dataset is legitimate: the copy sits beside its origin, same keys, same split.
    let mut draft = dataset(
        "augmented",
        Purpose::Development,
        Dimension::Participant,
        4,
        1,
        5,
    );
    let origin = draft.members[0].clone();
    draft.members.push(Member {
        trace_digest: format!("sha256:{}", "e".repeat(64)),
        derived_from: Some(origin.trace_digest.clone()),
        ..origin.clone()
    });
    let plan = draft.plan().unwrap();
    assert_eq!(plan[4], plan[0], "a copy must land where its origin landed");
    assert!(register(&db, &draft, &key()).await.unwrap());
    let rows = members(&db, draft.id).await.unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(
        rows[4].derived_from.as_deref(),
        Some(origin.trace_digest.as_str())
    );
    assert_eq!(rows[4].split, rows[0].split);

    // A copy that changes its participant key is refused by the writer, before it reaches the database.
    let mut liar = dataset(
        "augmented-liar",
        Purpose::Development,
        Dimension::Participant,
        4,
        1,
        5,
    );
    liar.members.push(Member {
        trace_digest: format!("sha256:{}", "f".repeat(64)),
        participant_key: Some(person(9)),
        derived_from: Some(liar.members[0].trace_digest.clone()),
        ..liar.members[0].clone()
    });
    let err = register(&db, &liar, &key()).await.unwrap_err();
    assert!(
        err.to_string().contains("origin's participant_key"),
        "{err}"
    );

    // A copy naming an origin that is not in the dataset is a claim without a referent.
    let mut orphan = dataset(
        "augmented-orphan",
        Purpose::Development,
        Dimension::Participant,
        4,
        1,
        5,
    );
    orphan.members.push(Member {
        trace_digest: format!("sha256:{}", "1".repeat(64)),
        derived_from: Some(format!("sha256:{}", "2".repeat(64))),
        ..orphan.members[0].clone()
    });
    assert!(register(&db, &orphan, &key()).await.is_err());

    // At the table itself, in either insertion order, the pair stays in one split. The origin is written first.
    let origin_first = Uuid::new_v4();
    seed(&db, origin_first, "copy-room", Dimension::Participant).await;
    insert_member(
        &db,
        origin_first,
        0,
        &trace(0),
        Split::Release,
        Some(person(0)),
        None,
    )
    .await
    .unwrap();
    let apart = insert_member(
        &db,
        origin_first,
        1,
        &trace(1),
        Split::Validation,
        Some(person(0)),
        Some(trace(0)),
    )
    .await;
    assert!(apart.is_err(), "a copy may not sit apart from its origin");
    let together = insert_member(
        &db,
        origin_first,
        1,
        &trace(1),
        Split::Release,
        Some(person(0)),
        Some(trace(0)),
    )
    .await;
    assert_eq!(
        together.unwrap(),
        1,
        "the same split is allowed, and that is what augmentation means"
    );

    // The same pair the other way round, with no participant key to lean on: the copy arrives first and the
    // origin may not then be written into a different partition.
    let copy_first = Uuid::new_v4();
    seed(&db, copy_first, "copy-first", Dimension::SingleUse).await;
    insert_member(
        &db,
        copy_first,
        0,
        &trace(1),
        Split::HeldOut,
        None,
        Some(trace(2)),
    )
    .await
    .unwrap();
    let late = insert_member(&db, copy_first, 1, &trace(2), Split::Release, None, None).await;
    assert!(
        late.is_err(),
        "an origin may not be written later into a split its copy is not in"
    );
    assert_eq!(
        insert_member(&db, copy_first, 1, &trace(2), Split::HeldOut, None, None)
            .await
            .unwrap(),
        1
    );

    // Identical content cannot enter one dataset twice, not even in the same partition.
    let twice = insert_member(
        &db,
        copy_first,
        2,
        &trace(2),
        Split::HeldOut,
        None,
        Some(trace(1)),
    )
    .await;
    assert!(
        twice.is_err(),
        "the same trace cannot be filed twice in one version"
    );

    // And a row outside the declared member count is refused, so a manifest cannot claim more than it holds.
    let short = Uuid::new_v4();
    seed(&db, short, "ordinal-room", Dimension::SingleUse).await;
    assert!(
        insert_member(&db, short, 6, &trace(3), Split::HeldOut, None, None)
            .await
            .is_err()
    );
    assert!(
        insert_member(&db, short, 5, &trace(3), Split::HeldOut, None, None)
            .await
            .is_ok()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_release_budget_allows_exactly_one_final_attempt(db: PgPool) {
    let draft = dataset(
        "release-set",
        Purpose::Release,
        Dimension::Participant,
        6,
        2,
        1,
    );
    assert!(
        dataset(
            "too-many",
            Purpose::Release,
            Dimension::Participant,
            6,
            2,
            4
        )
        .checked()
        .is_err(),
        "a release dataset may not be budgeted for more than one consumption"
    );
    assert!(
        dataset(
            "single-use-release",
            Purpose::Release,
            Dimension::SingleUse,
            6,
            2,
            1
        )
        .checked()
        .is_err(),
        "a release dataset must name the dimension it holds out on"
    );
    assert!(register(&db, &draft, &key()).await.unwrap());

    let spent = consume(&db, draft.id, Purpose::Release, None)
        .await
        .unwrap();
    assert!(spent.release_attempt);
    assert_eq!(spent.status, "exhausted", "one use of a one-use budget");
    assert_eq!(spent.budget - spent.used, 0);

    let err = consume(&db, draft.id, Purpose::Release, None)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("cannot be used for release"),
        "{err}"
    );
    let attempts: i32 = sqlx::query_scalar(
        "SELECT release_attempts FROM validator.dataset_manifests WHERE id = $1",
    )
    .bind(draft.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(attempts, 1);

    // The attempt is logged, and the log itself refuses a second one, independently of the counter.
    let ledger = usage_ledger(&db, draft.id).await.unwrap();
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0].0, "release");
    assert!(ledger[0].1);
    assert!(available(&db, Purpose::Release).await.unwrap().is_empty());
    let blocked = sqlx::query(
        "INSERT INTO validator.dataset_usages (manifest_id, use_kind, budget_left, used_at_ms)
         VALUES ($1,'release',0,1)",
    )
    .bind(draft.id)
    .execute(&db)
    .await;
    assert!(
        blocked.is_err(),
        "one release attempt is a property of the log"
    );

    // A development dataset is consumable several times, then exhausted, then retired.
    let dev = dataset(
        "dev-set",
        Purpose::Development,
        Dimension::GeneratorFamily,
        5,
        2,
        3,
    );
    register(&db, &dev, &key()).await.unwrap();
    for expected in 1..=2 {
        let use_ = consume(&db, dev.id, Purpose::Development, None)
            .await
            .unwrap();
        assert_eq!(use_.used, expected);
        assert_eq!(use_.status, "active", "the budget is not spent yet");
        assert!(!use_.release_attempt);
    }
    let last = consume(&db, dev.id, Purpose::Development, None)
        .await
        .unwrap();
    assert_eq!((last.used, last.status), (3, "exhausted".to_string()));
    assert!(
        consume(&db, dev.id, Purpose::Validation, None)
            .await
            .is_err()
    );
    assert!(
        available(&db, Purpose::Development)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(usage_ledger(&db, dev.id).await.unwrap().len(), 3);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM validator.dataset_usages")
            .fetch_one(&db)
            .await
            .unwrap(),
        4
    );
    assert!(retire(&db, dev.id).await.unwrap());
    assert_eq!(
        manifest(&db, dev.id).await.unwrap().unwrap().status,
        "retired"
    );
    assert!(
        !retire(&db, dev.id).await.unwrap(),
        "a retired dataset stays retired"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn two_workers_asking_for_the_final_attempt_get_one_pass(db: PgPool) {
    let draft = dataset("contested", Purpose::Release, Dimension::Project, 6, 1, 1);
    register(&db, &draft, &key()).await.unwrap();

    // Real concurrency on one row: the UPDATE predicate is re-checked under the row lock, so exactly one of
    // these commits and the other is refused. A cache counter would have let both through.
    let (a, b) = tokio::join!(
        consume(&db, draft.id, Purpose::Release, None),
        consume(&db, draft.id, Purpose::Release, None)
    );
    assert_eq!(
        a.is_ok() as u8 + b.is_ok() as u8,
        1,
        "a final attempt may not be taken twice"
    );

    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM validator.dataset_usages WHERE use_kind = 'release'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(logged, 1, "the ledger records the attempt that happened");
    let used: i32 =
        sqlx::query_scalar("SELECT access_used FROM validator.dataset_manifests WHERE id = $1")
            .bind(draft.id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(used, 1, "and the budget moved once");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_frozen_manifest_cannot_be_edited_and_reregisters_idempotently(db: PgPool) {
    let draft = dataset(
        "frozen-set",
        Purpose::Validation,
        Dimension::Participant,
        5,
        2,
        3,
    );
    let declared = draft.membership_digest().unwrap();
    assert!(register(&db, &draft, &key()).await.unwrap());

    // The same members, listed in the other order, are the same dataset: the digest does not move with order.
    let mut shuffled = draft.clone();
    shuffled.members.reverse();
    assert_eq!(shuffled.membership_digest().unwrap(), declared);
    assert_eq!(shuffled.splits().unwrap(), draft.splits().unwrap());

    // Registering it again under the same name and version creates nothing and charges no budget.
    let again = Draft {
        id: Uuid::new_v4(),
        ..draft.clone()
    };
    assert!(!register(&db, &again, &key()).await.unwrap());
    assert_eq!(members(&db, draft.id).await.unwrap().len(), 10);
    let stored = manifest(&db, draft.id).await.unwrap().unwrap();
    assert_eq!(stored.access_used, 0);
    assert_eq!(stored.membership_digest, declared);

    // A version number may not be reused for a different membership.
    let mut changed = dataset(
        "frozen-set",
        Purpose::Validation,
        Dimension::Participant,
        5,
        2,
        3,
    );
    changed.members.pop();
    let err = register(&db, &changed, &key()).await.unwrap_err();
    assert!(err.to_string().contains("different membership"), "{err}");

    // The same membership filed under a new name is the same dataset, and the table refuses the duplicate.
    let renamed = Draft {
        id: Uuid::new_v4(),
        name: "frozen-again".into(),
        ..draft.clone()
    };
    let err = register(&db, &renamed, &key()).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("already holds this exact membership"),
        "{err}"
    );

    // Membership, budget ceiling, expiry and signature are frozen. Only the counters and the status move.
    let foreign_signature = json!({
        "domain": "tandem-release-manifest-v1",
        "key_id": "a".repeat(64),
        "signature": "b".repeat(128),
        "body": {},
    });
    for statement in [
        "UPDATE validator.dataset_manifests SET member_count = 99 WHERE id = $1",
        "UPDATE validator.dataset_manifests SET splits = '{\"release\": 10}' WHERE id = $1",
        "UPDATE validator.dataset_manifests SET signature = $2 WHERE id = $1",
        "UPDATE validator.dataset_manifests SET access_budget = 40 WHERE id = $1",
        "UPDATE validator.dataset_manifests SET expires_at_ms = 1 WHERE id = $1",
        "UPDATE validator.dataset_manifests SET membership_digest = $2 WHERE id = $1",
        "UPDATE validator.dataset_manifests SET registered_at = registered_at - interval '1 day' WHERE id = $1",
        "UPDATE validator.dataset_manifests SET purpose = 'release' WHERE id = $1",
    ] {
        assert!(
            sqlx::query(statement)
                .bind(draft.id)
                .bind(&foreign_signature)
                .execute(&db)
                .await
                .is_err(),
            "allowed when it should not be: {statement}"
        );
    }
    assert!(
        sqlx::query("UPDATE validator.dataset_manifests SET access_used = 1 WHERE id = $1")
            .bind(draft.id)
            .execute(&db)
            .await
            .is_ok(),
        "the budget counter is the thing that is supposed to move"
    );
    assert!(
        sqlx::query("UPDATE validator.dataset_manifests SET release_attempts = 4 WHERE id = $1")
            .bind(draft.id)
            .execute(&db)
            .await
            .is_err(),
        "the attempt ceiling is a constraint, not a convention"
    );
    assert!(
        sqlx::query("DELETE FROM validator.dataset_manifests WHERE id = $1")
            .bind(draft.id)
            .execute(&db)
            .await
            .is_err()
    );
    assert!(
        sqlx::query(
            "UPDATE validator.dataset_members SET split = 'release' WHERE manifest_id = $1"
        )
        .bind(draft.id)
        .execute(&db)
        .await
        .is_err(),
        "a membership row cannot be rewritten to dodge a split rule"
    );
    assert!(
        sqlx::query("DELETE FROM validator.dataset_members WHERE manifest_id = $1")
            .bind(draft.id)
            .execute(&db)
            .await
            .is_err()
    );

    // A signature from another domain is not a dataset manifest, so the table refuses it outright, and a
    // manifest with no signature at all has no path in.
    let forged = Uuid::new_v4();
    let other = tandem_manifest::Domain("tandem-release-manifest-v1");
    let signed = tandem_manifest::Signed::sign_in_domain(
        &other,
        &json!({ "membership_digest": declared, "member_count": 10 }),
        &key(),
    )
    .unwrap();
    let err = sqlx::query(
        "INSERT INTO validator.dataset_manifests (id, name, version, purpose, split_dimension,
                membership_digest, member_count, splits, provenance, access_budget, expires_at_ms, signature)
         VALUES ($1,$2,1,'validation','participant',$3,10,'{}'::jsonb,
            '{\"generator_version\": \"3.1.0\", \"seed_range\": [1, 1], \"source\": \"synthetic\",
              \"created_at_ms\": 1}'::jsonb, 3, $4, $5)",
    )
    .bind(forged)
    .bind("foreign-domain")
    .bind(format!("sha256:{}", "9".repeat(64)))
    .bind(Utc::now().timestamp_millis() + 86_400_000)
    .bind(serde_json::to_value(&signed).unwrap())
    .execute(&db)
    .await
    .unwrap_err();
    assert!(
        matches!(&err, sqlx::Error::Database(db) if db.code().as_deref() == Some("23514")),
        "a release-domain signature must not pass as a manifest signature: {err}"
    );
    assert!(
        sqlx::query(
            "INSERT INTO validator.dataset_manifests (id, name, version, purpose, split_dimension,
                    membership_digest, member_count, splits, provenance, access_budget, expires_at_ms)
             VALUES ($1,'unsigned',1,'validation','participant',$2,10,'{}'::jsonb,
                '{\"generator_version\": \"3.1.0\", \"seed_range\": [1, 1], \"source\": \"synthetic\",
                  \"created_at_ms\": 1}'::jsonb, 3, $3)",
        )
        .bind(Uuid::new_v4())
        .bind(format!("sha256:{}", "8".repeat(64)))
        .bind(Utc::now().timestamp_millis() + 86_400_000)
        .execute(&db)
        .await
        .is_err(),
        "an unsigned manifest cannot be registered"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_temporal_holdout_is_the_newest_slice(db: PgPool) {
    let draft = dataset("time-set", Purpose::Validation, Dimension::Time, 12, 1, 2);
    assert!(register(&db, &draft, &key()).await.unwrap());
    let rows = members(&db, draft.id).await.unwrap();
    let release = rows.iter().find(|r| r.split == "release").unwrap();
    assert!(
        rows.iter()
            .filter(|r| r.split != "release")
            .all(|r| r.occurred_at_ms <= release.occurred_at_ms),
        "a temporal holdout must be the most recent slice"
    );
    assert_eq!(
        release.trace_digest,
        draft.members[draft.members.len() - 1].trace_digest
    );

    // A single-use dataset is one block: nothing to split, so nothing to leak between.
    let single = dataset(
        "single-use",
        Purpose::Development,
        Dimension::SingleUse,
        3,
        1,
        1,
    );
    assert_eq!(single.plan().unwrap(), vec![Split::HeldOut; 3]);
    assert!(register(&db, &single, &key()).await.unwrap());
    assert_eq!(verify_membership(&db, single.id).await.unwrap(), 3);

    // Deleting a row behind the manifest's back is caught by the gate's own recomputation, not by a counter,
    // and membership rows cannot go missing quietly in the first place.
    let gone =
        sqlx::query("DELETE FROM validator.dataset_members WHERE manifest_id = $1 AND ordinal = 0")
            .bind(draft.id)
            .execute(&db)
            .await;
    assert!(gone.is_err());
    assert_eq!(verify_membership(&db, draft.id).await.unwrap(), 12);

    // A manifest whose rows no longer hash to its own digest is caught by the same check. Two identical
    // membership_digest columns cannot exist, so the tampering is done on the member_count claim instead,
    // which the frozen trigger refuses.
    let claim =
        sqlx::query("UPDATE validator.dataset_manifests SET member_count = 11 WHERE id = $1")
            .bind(draft.id)
            .execute(&db)
            .await;
    assert!(claim.is_err(), "member_count is frozen with the rest");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_contamination_audit_finds_a_leak_across_dataset_versions(db: PgPool) {
    let first = dataset(
        "holdout-v1",
        Purpose::Development,
        Dimension::Participant,
        10,
        1,
        5,
    );
    register(&db, &first, &key()).await.unwrap();
    assert!(audit_contamination(&db, 50).await.unwrap().is_empty());
    assert_clean(&db).await.unwrap();

    // A second version built from fresh keys, except for one member that is the first version's development
    // trace and development participant. Nothing inside a single manifest is wrong here, which is exactly
    // why an audit across versions has to exist.
    let mut second = dataset(
        "holdout-v2",
        Purpose::Validation,
        Dimension::Participant,
        3,
        1,
        4,
    );
    for (index, member) in second.members.iter_mut().enumerate() {
        member.trace_digest = trace(20 + index);
        member.participant_key = Some(person(100 + index));
        member.project_key = Some(project(100 + index));
        member.generator_family = Some(format!("family-{}", char::from(b'u' + index as u8)));
    }
    let leaked = first
        .plan()
        .unwrap()
        .iter()
        .position(|s| *s == Split::Development)
        .unwrap();
    assert!(
        second.plan().unwrap()[0] != first.plan().unwrap()[leaked],
        "the borrowed member must land in a different partition, or there is nothing to find"
    );
    second.members[0].trace_digest = first.members[leaked].trace_digest.clone();
    second.members[0].participant_key = first.members[leaked].participant_key.clone();
    register(&db, &second, &key()).await.unwrap();

    let found = audit_contamination(&db, 50).await.unwrap();
    let kinds: BTreeSet<&str> = found.iter().map(|c| c.kind.as_str()).collect();
    assert!(kinds.contains("shared_participant"), "{found:?}");
    assert!(kinds.contains("duplicate_trace"), "{found:?}");
    assert!(
        found.iter().all(|c| {
            (c.left_manifest == first.id && c.right_manifest == second.id)
                || (c.left_manifest == second.id && c.right_manifest == first.id)
        }),
        "the audit only reports real pairs: {found:?}"
    );
    // One colliding participant, reported once per (kind, manifests, splits) rather than as a fan-out.
    let participants = found
        .iter()
        .filter(|c| c.kind == "shared_participant")
        .count();
    assert_eq!(participants, 1, "{found:?}");

    let err = assert_clean(&db).await.unwrap_err();
    assert!(err.to_string().contains("contamination finding"), "{err}");
    // The refusal names kinds, not keys, so an operator can be told about it without a log line that carries
    // a pseudonymous identity.
    assert!(!err.to_string().contains("sha256:"), "{err}");

    // A leak inside one manifest is a different shape, and the audit sees it too when a row arrives by
    // another path than the writer.
    let inside = Uuid::new_v4();
    seed(&db, inside, "leaked-inside", Dimension::Participant).await;
    insert_member(
        &db,
        inside,
        0,
        &trace(30),
        Split::Development,
        Some(person(7)),
        None,
    )
    .await
    .unwrap();
    // The partial unique index covers origin rows, so a second origin participant cannot be split, and a copy
    // cannot be either: only a row written around the trigger would be, which is what the audit guards.
    assert!(
        insert_member(
            &db,
            inside,
            1,
            &trace(31),
            Split::Release,
            Some(person(7)),
            None,
        )
        .await
        .is_err()
    );
    let before = audit_contamination(&db, 50).await.unwrap().len();
    assert!(before > 2);
    assert!(assert_clean(&db).await.is_err());
    // The audit is bounded, so a scheduled run cannot be turned into a table scan of every dataset.
    assert_eq!(audit_contamination(&db, 1).await.unwrap().len(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_derived_trace_in_another_version_is_a_leak(db: PgPool) {
    // A transformed copy whose origin lives in another dataset version: the per-manifest triggers cannot see
    // the pair, so the cross-version audit is the only thing that does.
    let origin = Uuid::new_v4();
    let copy = Uuid::new_v4();
    seed(&db, origin, "audit-origin", Dimension::SingleUse).await;
    seed(&db, copy, "audit-copy", Dimension::SingleUse).await;
    insert_member(&db, origin, 0, &trace(0), Split::Development, None, None)
        .await
        .unwrap();
    insert_member(
        &db,
        copy,
        0,
        &trace(1),
        Split::HeldOut,
        None,
        Some(trace(0)),
    )
    .await
    .unwrap();

    let found = audit_contamination(&db, 50).await.unwrap();
    let kinds: BTreeSet<&str> = found.iter().map(|c| c.kind.as_str()).collect();
    assert!(kinds.contains("derived_copy_separated"), "{found:?}");
    assert_eq!(
        found
            .iter()
            .filter(|c| c.kind == "derived_copy_separated")
            .map(|c| (c.left_manifest, c.left_split.clone(), c.right_split.clone()))
            .collect::<BTreeSet<(Uuid, String, String)>>(),
        BTreeSet::from([(copy, "held_out".into(), "development".into())])
    );
    assert!(assert_clean(&db).await.is_err());

    // The same link with both rows in the same partition is augmentation, not contamination.
    let beside = Uuid::new_v4();
    seed(&db, beside, "audit-beside", Dimension::SingleUse).await;
    insert_member(&db, beside, 0, &trace(2), Split::Development, None, None)
        .await
        .unwrap();
    insert_member(
        &db,
        beside,
        1,
        &trace(3),
        Split::Development,
        None,
        Some(trace(2)),
    )
    .await
    .unwrap();
    let clean = audit_contamination(&db, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|c| c.left_manifest == beside || c.right_manifest == beside)
        .collect::<Vec<_>>();
    assert!(
        clean.is_empty(),
        "a copy beside its origin is not a leak: {clean:?}"
    );

    // Duplicate content across versions in the same partition is not a leak: it is the same case measured
    // twice, so the audit stays quiet about it and reports only cross-partition problems.
    let twice = Uuid::new_v4();
    seed(&db, twice, "audit-same-split", Dimension::SingleUse).await;
    insert_member(&db, twice, 0, &trace(0), Split::Development, None, None)
        .await
        .unwrap();
    let same = audit_contamination(&db, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|c| c.kind == "duplicate_trace")
        .collect::<Vec<_>>();
    assert!(same.is_empty(), "one partition, two versions: {same:?}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_expired_or_invalidated_dataset_cannot_be_consumed(db: PgPool) {
    let draft = dataset(
        "short-lived",
        Purpose::Validation,
        Dimension::Participant,
        6,
        1,
        4,
    );
    register(&db, &draft, &key()).await.unwrap();
    assert_eq!(available(&db, Purpose::Validation).await.unwrap().len(), 1);

    // The expiry instant is the manifest's own claim, so the way to test it is a dataset whose window has
    // already passed, which is what a scheduled sweep finds.
    let gone = Uuid::new_v4();
    let mut past = dataset(
        "already-over",
        Purpose::Validation,
        Dimension::Participant,
        6,
        1,
        4,
    );
    past.id = gone;
    past.members[0].occurred_at_ms = 5;
    past.expires_at_ms = 1_000;
    assert!(register(&db, &past, &key()).await.unwrap());
    assert!(
        consume(&db, gone, Purpose::Validation, None).await.is_err(),
        "an expired dataset is not available for use"
    );
    assert_eq!(expire_stale(&db).await.unwrap(), 1);
    assert_eq!(
        manifest(&db, gone).await.unwrap().unwrap().status,
        "expired"
    );
    assert_eq!(available(&db, Purpose::Validation).await.unwrap().len(), 1);
    assert!(retire(&db, gone).await.unwrap());

    // Invalidation blocks use, needs a reason from the closed list, and never applies to a retired dataset.
    assert!(
        consume(&db, draft.id, Purpose::Validation, None)
            .await
            .is_ok()
    );
    assert!(invalidate(&db, draft.id, "operator_review").await.is_err());
    assert!(invalidate(&db, draft.id, "contamination").await.unwrap());
    let row = manifest(&db, draft.id).await.unwrap().unwrap();
    assert_eq!(row.status, "invalidated");
    assert_eq!(row.invalidation_reason.as_deref(), Some("contamination"));
    assert!(
        consume(&db, draft.id, Purpose::Validation, None)
            .await
            .is_err()
    );
    assert!(
        available(&db, Purpose::Validation)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(retire(&db, draft.id).await.unwrap());
    assert!(!invalidate(&db, draft.id, "operator").await.unwrap());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_candidate_is_handed_observations_and_nothing_else(_db: PgPool) {
    let draft = dataset(
        "blind-set",
        Purpose::Validation,
        Dimension::Participant,
        6,
        1,
        2,
    );
    let rows = draft.plan().unwrap();
    let case = CaseInput {
        ordinal: 3,
        trace_digest: draft.members[3].trace_digest.clone(),
        observations: Observations {
            cutoff_ms: 1_795_903_260_000,
            events: vec![],
        },
    };
    assert_eq!(rows.len(), 6);
    let payload = case.wire().unwrap();
    let keys: BTreeSet<&str> = payload
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["observations", "ordinal", "trace_digest"]),
        "the case a proposer receives carries exactly these three fields"
    );

    // Anything that looks like an answer is refused, at any depth, in any container.
    for hidden in [
        json!({ "observations": {}, "reference": { "credit_ms": 100 } }),
        json!({ "case": { "nested": { "scenario_id": "sc-1" } } }),
        json!({ "cases": [{ "seed": 4 }, { "family": "human_span" }] }),
        json!({ "expected": [1, 2, 3] }),
        json!({ "cases": [[]], "generator_version": "3.1.0" }),
        json!({ "agent_ms": 1 }),
    ] {
        assert!(
            assert_candidate_blind(&hidden).is_err(),
            "not refused: {hidden}"
        );
    }
    assert!(assert_candidate_blind(&json!({ "observations": { "cutoff_ms": 1 } })).is_ok());

    // And a payload that does carry a reference cannot be deserialized as a case input at all, so the type
    // itself is the boundary rather than a convention.
    assert!(
        serde_json::from_value::<CaseInput>(json!({
            "ordinal": 1, "trace_digest": digest('a'),
            "observations": { "cutoff_ms": 1, "events": [] },
            "reference": { "credit_ms": 9 }
        }))
        .is_err()
    );

    // The manifest signature lives in its own domain, so it can never be read as a release manifest.
    let signed = draft.sign(&key()).unwrap();
    assert_eq!(signed.domain, MANIFEST_DOMAIN.0);
    assert_eq!(
        signed.body["membership_digest"].as_str().unwrap(),
        &draft.membership_digest().unwrap()
    );
    assert_eq!(signed.body["member_count"], Value::from(6));
    assert!(serde_json::to_value(&signed).is_ok());
}

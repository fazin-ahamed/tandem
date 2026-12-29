// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::atomically;
#[cfg(target_os = "linux")]
use crate::{composing::Lately, report, store::DAY_MS};
use serde_json::json;
#[cfg(target_os = "linux")]
use tandem_engine::{Policy, Span, compute};

struct Journal {
    store: Store,
    folder: tempfile::TempDir,
    now: i64,
}

impl Journal {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("state"), folder.path()).unwrap();
        for name in ["a", "b"] {
            let path = folder.path().join(name);
            std::fs::create_dir(&path).unwrap();
            // As `tandem add` does: temporary folders are behind a link on macOS and a short name on Windows.
            store.add_project(&path.canonicalize().unwrap()).unwrap();
        }
        Self {
            store,
            folder,
            now: crate::now_ms(),
        }
    }

    fn pair(&self) -> (Value, Value) {
        let turn = Uuid::new_v4();
        let event = |name: &str, delta| {
            json!({"event":name,"session_id":"task","cwd":self.folder.path().join("a"),
            "tandem_turn":turn,"tandem_receipt":Uuid::new_v4(),"tandem_at_ms":self.now-delta})
        };
        (event("start", 700), event("stop", 0))
    }

    fn send(&self, body: &Value) -> u8 {
        atomically(&self.store, || {
            deliver(&self.store, "pi", body, None, self.now, true)
        })
        .unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.store.db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[cfg(target_os = "linux")]
    fn shadows(&self) -> i64 {
        self.count("SELECT count(*) FROM machine_turns WHERE disposition='shadow'")
    }
}

#[test]
fn replay_never_promotes_noop_legacy_or_cross_source_callbacks() {
    let j = Journal::new();
    let (mut start, stop) = j.pair();
    start["session_id"] = json!("");
    assert_eq!((j.send(&start), j.send(&start)), (3, 3));
    assert_eq!(
        atomically(&j.store, || deliver(
            &j.store, "omp", &start, None, j.now, true
        ))
        .unwrap(),
        6
    );
    // The previous schema had only the keyed receipt, no outcome or queue linkage.
    assert!(super::super::accept(&j.store, "pi", &stop, j.now).unwrap());
    assert_eq!(j.send(&stop), 3);
    assert_eq!(
        j.store.meta("hook_disposition").unwrap().unwrap(),
        "legacy unknown"
    );
    assert_eq!(j.count("SELECT count(*) FROM events"), 0);
}

#[test]
fn generationless_or_stale_terminal_cannot_retire_a_later_run() {
    let j = Journal::new();
    let (first, mut end) = j.pair();
    assert_eq!(j.send(&first), 0);
    assert_eq!(j.send(&end), 0);
    let (next, stop) = j.pair();
    assert_eq!(j.send(&next), 0);
    end["tandem_receipt"] = json!(Uuid::new_v4());
    assert_eq!(j.send(&end), 3);
    end.as_object_mut().unwrap().remove("tandem_turn");
    end["tandem_receipt"] = json!(Uuid::new_v4());
    assert_eq!(j.send(&end), 3);
    assert_eq!(j.send(&stop), 0);
    assert_eq!(
        j.count("SELECT count(*) FROM events WHERE event_type='agent.run.end'"),
        2
    );
}

#[test]
fn paused_discard_keeps_no_shadow_of_held_work() {
    let j = Journal::new();
    let (start, stop) = j.pair();
    crate::pause::pause(&j.store, j.now - 1000, None).unwrap();
    assert_eq!((j.send(&start), j.send(&stop)), (0, 0));
    crate::pause::resume(&j.store, j.now + 1, Some(crate::pause::Choice::Drop)).unwrap();
    assert_eq!((j.send(&start), j.send(&stop)), (3, 3));
    assert_eq!(j.count("SELECT count(*) FROM paused_work"), 0);
    assert_eq!(j.count("SELECT count(*) FROM machine_turns"), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn aborted_reconciliation_retries_once_and_official_credit_is_unchanged() {
    let j = Journal::new();
    let (start, stop) = j.pair();
    let prompt = json!({"event":"prompt","session_id":"task","cwd":j.folder.path().join("a"),
        "tandem_receipt":Uuid::new_v4(),"word_count":40});
    let input = Reading {
        idle_ms: 0,
        proves_input: true,
        lately: Some(Lately {
            typing: 10,
            present: 20,
            held: false,
            engaged: 0,
        }),
    };
    assert_eq!(
        atomically(&j.store, || deliver(
            &j.store,
            "pi",
            &prompt,
            Some(input),
            j.now - 1000,
            true
        ))
        .unwrap(),
        0
    );
    let credit = || {
        let events = report::load(
            &j.store,
            "SELECT seq,project,body FROM events ORDER BY seq",
            [],
        )
        .unwrap();
        compute(&events, &Policy::published_strict(), j.now + 10000)
            .totals(None, Span::new(j.now - 30000, j.now + 10000))
            .credit_ms
    };
    let before = credit();
    assert!(before > 0);
    assert_eq!(j.send(&stop), 4);
    let rejected = atomically(&j.store, || -> Result<()> {
        assert_eq!(deliver(&j.store, "pi", &start, None, j.now, true)?, 0);
        assert_eq!(j.shadows(), 1);
        anyhow::bail!("rollback before COMMIT")
    });
    assert!(rejected.is_err());
    assert_eq!(j.shadows(), 0);
    assert_eq!(j.count("SELECT count(*) FROM events"), 1);
    assert_eq!((j.send(&stop), j.send(&start), j.send(&stop)), (4, 0, 5));
    assert_eq!(j.count("SELECT stop_ms-start_ms FROM machine_turns"), 700);
    assert_eq!(
        j.count("SELECT count(*) FROM adapter_status WHERE disposition='shadow'"),
        1
    );
    assert_eq!(
        j.count("SELECT count(*) FROM events WHERE event_type='agent.run.end'"),
        0
    );
    assert_eq!(credit(), before);
    j.store.prune(j.now + 31 * DAY_MS).unwrap();
    assert_eq!(j.count("SELECT count(*) FROM machine_turns"), 0);
    assert_eq!(j.count("SELECT count(*) FROM adapter_outcomes"), 0);
    assert_eq!(j.store.meta("adapter_count").unwrap().unwrap(), "0");
}

#[cfg(target_os = "linux")]
#[test]
fn conflicting_endpoints_before_or_after_a_pair_quarantine_both() {
    for reconciled in [false, true] {
        let j = Journal::new();
        let (start, stop) = j.pair();
        assert_eq!(j.send(&stop), 4);
        if reconciled {
            assert_eq!(j.send(&start), 0);
        }
        let mut other = stop.clone();
        other["tandem_receipt"] = json!(Uuid::new_v4());
        other["tandem_at_ms"] = json!(j.now - 100);
        assert_eq!(j.send(&other), 6);
        assert_eq!(j.send(&stop), 6);
        assert_eq!(j.shadows(), 0);
        assert_eq!(
            j.count("SELECT count(*) FROM machine_turns WHERE stop_ms IS NOT NULL"),
            0
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn revoke_expire_mismatch_and_clock_discontinuity_are_not_recoveries() {
    for cause in [
        "pause",
        "switch",
        "revoke",
        "device",
        "boot",
        "clock",
        "order",
        "expire",
        "project",
        "task",
        "generation",
        "tamper",
    ] {
        let mut j = Journal::new();
        let (mut start, stop) = j.pair();
        assert_eq!(j.send(&stop), 4);
        match cause {
            "pause" => {
                crate::pause::pause(&j.store, j.now, None).unwrap();
                crate::pause::resume(&j.store, j.now + 1, None).unwrap();
            }
            "switch" => j.store.set_meta("review_epoch", Some("new")).unwrap(),
            "revoke" => {
                let root = j.folder.path().join("a").canonicalize().unwrap();
                j.store.ignore(&root).unwrap();
            }
            "device" => {
                j.store.set_meta("device", Some("other")).unwrap();
                j.store.set_meta("device", None).unwrap();
            }
            "boot" => {
                j.store
                    .db
                    .execute("UPDATE machine_turns SET scope='old-boot'", [])
                    .unwrap();
            }
            "clock" => {
                j.store
                    .db
                    .execute("UPDATE machine_turns SET anchor_ms=anchor_ms+8000", [])
                    .unwrap();
            }
            "order" => {
                j.now += 1;
                start["tandem_at_ms"] = json!(j.now);
            }
            "expire" => j.now += FRESH_MS + 1,
            "project" => start["cwd"] = json!(j.folder.path().join("b")),
            "task" => start["session_id"] = json!("other"),
            "generation" => start["tandem_turn"] = json!(Uuid::new_v4()),
            "tamper" => {
                let mut changed = stop.clone();
                changed["event"] = json!("start");
                assert_eq!(j.send(&changed), 1);
            }
            _ => unreachable!(),
        }
        j.send(&start);
        assert_ne!(j.send(&stop), 5, "{cause}");
        assert_eq!(j.shadows(), 0, "{cause}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn per_scope_and_global_caps_do_not_evict_a_pending_turn() {
    let mut j = Journal::new();
    let (start, stop) = j.pair();
    assert_eq!(j.send(&stop), 4);
    for _ in 1..SCOPE_PENDING {
        assert_eq!(j.send(&j.pair().1), 4);
    }
    let overflow = j.pair().1;
    assert_eq!(j.send(&overflow), 3);
    // Simulate the remaining unrelated scopes without generating 480 processes.
    j.store
        .db
        .execute(
            "WITH RECURSIVE slots(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM slots WHERE n<?1)
        INSERT INTO machine_turns(turn,source,project,scope,received_ms,stop_ms,disposition)
          SELECT 'test-'||n,'pi','other','scope-'||n,?2,?2,'pending' FROM slots",
            params![GLOBAL_PENDING - SCOPE_PENDING, j.now],
        )
        .unwrap();
    let (_, mut other) = j.pair();
    other["cwd"] = json!(j.folder.path().join("b"));
    assert_eq!(j.send(&other), 3);
    assert_eq!(
        j.count("SELECT count(*) FROM machine_turns"),
        GLOBAL_PENDING
    );
    assert_eq!((j.send(&start), j.send(&stop)), (0, 5));
    assert_eq!(j.send(&overflow), 3);
    j.now += FRESH_MS + 1;
    assert_eq!(j.send(&j.pair().1), 4);
    assert_eq!(
        j.count("SELECT count(*) FROM machine_turns WHERE disposition='pending'"),
        1
    );
}

#[test]
fn full_receipt_ledger_allows_replay_but_cannot_confirm_another_write() {
    let j = Journal::new();
    let (start, stop) = j.pair();
    assert_eq!(j.send(&start), 0);
    j.store
        .set_meta("adapter_count", Some(&MAX_RECEIPTS.to_string()))
        .unwrap();
    assert_eq!(j.send(&start), 2);
    assert!(
        atomically(&j.store, || deliver(
            &j.store, "pi", &stop, None, j.now, true
        ))
        .is_err()
    );
    assert_eq!(j.count("SELECT count(*) FROM receipts"), 1);
    assert_eq!(j.count("SELECT count(*) FROM events"), 1);
    j.store.set_meta("adapter_count", Some("1")).unwrap();
    assert_eq!(j.send(&stop), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn deferred_endpoint_never_retires_another_task_or_reopens_an_older_generation() {
    let j = Journal::new();
    let (start, stop) = j.pair();
    let (mut other, mut end) = j.pair();
    for body in [&mut other, &mut end] {
        body["session_id"] = json!("independent");
    }
    assert_eq!(
        (j.send(&stop), j.send(&other), j.send(&start), j.send(&end)),
        (4, 0, 0, 0)
    );
    assert_eq!(j.shadows(), 1);
    assert_eq!(
        j.count("SELECT count(*) FROM events WHERE event_type='agent.run.end'"),
        1
    );
    let (mut stale, terminal) = j.pair();
    stale["tandem_at_ms"] = json!(j.now - 1000);
    assert_eq!(j.send(&terminal), 4);
    assert_eq!(j.send(&stale), 3);
    assert_eq!(j.shadows(), 1);
}

#[test]
fn malformed_callback_does_not_become_fresh_on_retry() {
    let mut j = Journal::new();
    let (mut start, mut stop) = j.pair();
    start["tandem_at_ms"] = json!(j.now + 500);
    assert_eq!(j.send(&start), 3);
    j.now += 1000;
    assert_eq!(j.send(&start), 3);
    stop.as_object_mut().unwrap().remove("tandem_at_ms");
    assert_eq!(j.send(&stop), 3);
    assert_eq!(j.count("SELECT count(*) FROM events"), 0);
    assert_eq!(j.count("SELECT count(*) FROM machine_turns"), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn another_project_can_be_discovered_but_mapping_this_one_revokes_pending() {
    for own in [true, false] {
        let j = Journal::new();
        let (start, stop) = j.pair();
        assert_eq!(j.send(&stop), 4);
        j.store.add_project(&j.folder.path().join("c")).unwrap();
        j.store
            .db
            .execute(
                "UPDATE projects SET server_id=?1 WHERE name=?2",
                params![Uuid::new_v4().to_string(), if own { "a" } else { "b" }],
            )
            .unwrap();
        assert_eq!(j.send(&start), if own { 3 } else { 0 });
        assert_eq!(j.send(&stop), if own { 3 } else { 5 });
    }
}

#[test]
fn summaries_do_not_export_counts_or_create_a_human_interruption() {
    let j = Journal::new();
    for (outcome, expected) in [
        ("interrupted", "unknown"),
        ("failed", "failed"),
        ("unknown", "unknown"),
        ("completed", "completed"),
    ] {
        let (start, mut end) = j.pair();
        end["tandem_summary"] =
            json!({"version":1,"outcome":outcome,"input_tokens":117,"tools":[]});
        assert_eq!((j.send(&start), j.send(&end)), (0, 0));
        let raw: String = j
            .store
            .db
            .query_row(
                "SELECT body FROM events ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let event: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(event["payload"], json!({"status":expected}));
    }
}

#[test]
fn only_an_uninterrupted_machine_grant_can_keep_aggregate_diagnostics() {
    for scenario in ["legacy", "late", "pause", "renew", "lock", "allowed"] {
        let j = Journal::new();
        let store = &j.store;
        crate::recovery::consent(store, true).unwrap();
        if scenario != "legacy" {
            let since = if scenario == "late" {
                j.now
            } else {
                j.now - 1000
            };
            store
                .set_meta("machine_diagnostics", Some(&since.to_string()))
                .unwrap();
        }
        let (start, mut end) = j.pair();
        end["tandem_summary"] = json!({"version":1,"outcome":"failed","input_tokens":117,
            "output_tokens":-100,"tools":[{"category":"canary","result":"failed","count":1},
                {"category":"read","result":"failed","count":2}]});
        assert_eq!(j.send(&start), 0);
        match scenario {
            "renew" => {
                crate::recovery::consent(store, false).unwrap();
                crate::recovery::consent(store, true).unwrap();
                store
                    .set_meta("machine_diagnostics", Some(&j.now.to_string()))
                    .unwrap();
            }
            "pause" | "lock" => {
                let key = if scenario == "pause" {
                    "paused"
                } else {
                    "locked_since"
                };
                store.set_meta(key, Some("1")).unwrap();
                store.set_meta(key, None).unwrap();
            }
            _ => (),
        }
        assert_eq!((j.send(&end), j.send(&end)), (0, 2));
        let allowed = scenario == "allowed";
        assert_eq!(
            j.count("SELECT coalesce(sum(n),0) FROM recovery_hooks WHERE outcome LIKE 'pi %'"),
            if allowed { 120 } else { 0 },
            "{scenario}"
        );
        assert_eq!(j.count("SELECT count(*) FROM events"), 2);
        crate::recovery::consent(store, false).unwrap();
        assert_eq!(j.count("SELECT count(*) FROM recovery_hooks"), 0);
        assert!(store.meta("machine_diagnostics").unwrap().is_none());
    }
}

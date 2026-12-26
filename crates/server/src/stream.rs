// SPDX-License-Identifier: AGPL-3.0-only
//! Server-sent events: only "your figures changed", never the figures or events themselves. PostgreSQL carries
//! the signal, so a separate worker process can publish it.

use crate::AppState;
use crate::auth::Caller;
use crate::error::Result;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio_stream::wrappers::WatchStream;
use tokio_stream::{Stream, StreamExt};
use uuid::Uuid;

// PostgreSQL serializes transactions containing NOTIFY through commit.
// Persist a coalescible wake alongside each ledger, then take that global
// lock once per group instead of serializing independent recount workers.
pub(crate) async fn queue_wake(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user: Uuid,
    seq: i64,
    generation: i64,
) -> sqlx::Result<()> {
    // Lock an existing wake until we commit without rewriting it. Otherwise
    // a pump could consume that wake and a client reread the old revision
    // between our conflict check and the new ledger becoming visible.
    sqlx::query(
        "WITH cleared AS (DELETE FROM dirty_users WHERE user_id=$1 AND seq=$2 AND generation=$3)
         INSERT INTO revision_wakes (user_id) VALUES ($1) ON CONFLICT (user_id) DO UPDATE SET user_id=excluded.user_id WHERE FALSE",
    )
    .bind(user)
    .bind(seq)
    .bind(generation)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

const WAKE_BATCH: u64 = 256;

// The DELETE and the notifications either both commit or both roll back.
// A concurrent writer sees the existing wake or queues one after our commit.
async fn flush_wakes(db: impl sqlx::PgExecutor<'_>) -> sqlx::Result<u64> {
    let result = sqlx::query(
        "WITH next AS MATERIALIZED (
             SELECT user_id FROM revision_wakes ORDER BY ticket LIMIT $1 FOR UPDATE SKIP LOCKED
         ), sent AS (
             DELETE FROM revision_wakes w USING next n WHERE w.user_id=n.user_id RETURNING w.user_id
         )
         SELECT pg_notify('tandem_revision', user_id::text) FROM sent",
    )
    .bind(WAKE_BATCH as i64)
    .execute(db)
    .await?;
    Ok(result.rows_affected())
}

pub(crate) async fn send_wakes(db: PgPool) {
    loop {
        match flush_wakes(&db).await {
            Ok(WAKE_BATCH) => continue,
            Ok(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            Err(error) => {
                tracing::error!(%error, "could not publish dashboard refreshes");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

struct MemberStream {
    tx: watch::Sender<()>,
    subscribers: usize,
}

/// A notification is a request to reread current state, not a sequence of ledger changes.
/// Keep one coalescible signal per connected member rather than waking every other member.
#[derive(Clone)]
pub struct Revisions(Arc<Mutex<HashMap<Uuid, MemberStream>>>);

struct Registration {
    hub: Revisions,
    user: Uuid,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut members = self.hub.0.lock().expect("revision hub lock");
        if let Some(member) = members.get_mut(&self.user) {
            member.subscribers -= 1;
            if member.subscribers == 0 {
                members.remove(&self.user);
            }
        }
    }
}

impl Revisions {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Revisions(Arc::new(Mutex::new(HashMap::new())))
    }

    fn subscribe(&self, user: Uuid) -> (watch::Receiver<()>, Registration) {
        let mut members = self.0.lock().expect("revision hub lock");
        let member = members.entry(user).or_insert_with(|| MemberStream {
            tx: watch::channel(()).0,
            subscribers: 0,
        });
        let rx = member.tx.subscribe();
        member.subscribers += 1;
        (
            rx,
            Registration {
                hub: self.clone(),
                user,
            },
        )
    }

    fn notify(&self, user: Uuid) {
        let tx = self
            .0
            .lock()
            .expect("revision hub lock")
            .get(&user)
            .map(|member| member.tx.clone());
        if let Some(tx) = tx {
            tx.send_replace(());
        }
    }

    /// Notifications can be lost during a database connection interruption. Once LISTEN
    /// is live again, all currently connected members must reread their own data.
    fn resync(&self) {
        let senders: Vec<_> = self
            .0
            .lock()
            .expect("revision hub lock")
            .values()
            .map(|member| member.tx.clone())
            .collect();
        for tx in senders {
            tx.send_replace(());
        }
    }

    /// Forwards PostgreSQL notifications to open streams, reconnecting if the link drops.
    pub async fn listen(self, db: PgPool) {
        loop {
            let listener = async {
                let mut listener = PgListener::connect_with(&db).await?;
                listener.eager_reconnect(true);
                listener.listen("tandem_revision").await?;
                self.resync();
                loop {
                    match listener.try_recv().await? {
                        Some(message) => {
                            if let Ok(user) = message.payload().parse::<Uuid>() {
                                self.notify(user);
                            }
                        }
                        // Eager reconnection has already restored LISTEN; the possible
                        // gap must not leave a connected page stale indefinitely.
                        None => self.resync(),
                    }
                }
                #[allow(unreachable_code)]
                Ok::<(), sqlx::Error>(())
            };
            if let Err(error) = listener.await {
                tracing::warn!(%error, "revision listener stopped");
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
}

#[utoipa::path(get, path = "/api/v1/stream", tag = "hours", responses((status = 200, content_type = "text/event-stream")), security(("session" = [])))]
pub async fn stream(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<Sse<impl Stream<Item = std::result::Result<Event, Infallible>>>> {
    let user = caller.member()?;
    let (rx, registration) = state.revisions.subscribe(user);
    // The initial invalidation covers updates committed before this (re)subscription.
    // Capturing the registration keeps it alive until the response stream is dropped.
    let events = WatchStream::new(rx).map(move |_| {
        let _keep_registered = &registration;
        Ok(Event::default().event("revision.changed").data("{}"))
    });
    Ok(Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(20))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[sqlx::test(migrations = false)]
    async fn postgres_delivers_only_to_the_target_after_listen(db: PgPool) {
        let revisions = Revisions::new();
        let alice = Uuid::from_u128(1);
        let (mut a, _ag) = revisions.subscribe(alice);
        let (mut b, _bg) = revisions.subscribe(Uuid::from_u128(2));
        let listener = tokio::spawn(revisions.listen(db.clone()));
        tokio::time::timeout(Duration::from_secs(5), async {
            // The first resync happens after LISTEN has been committed.
            a.changed().await.unwrap();
            b.changed().await.unwrap();
            sqlx::query("SELECT pg_notify('tandem_revision', $1)")
                .bind(alice.to_string())
                .execute(&db)
                .await
                .unwrap();
            a.changed().await.unwrap();
            assert!(!b.has_changed().unwrap());
        })
        .await
        .unwrap();
        listener.abort();
        let _ = listener.await;
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn wakes_survive_a_rollback_and_only_publish_after_commit(db: PgPool) {
        let alice = Uuid::from_u128(1);
        sqlx::query("INSERT INTO users (id, handle) VALUES ($1, 'alice')")
            .bind(alice)
            .execute(&db)
            .await
            .unwrap();
        let mut listener = PgListener::connect_with(&db).await.unwrap();
        listener.listen("tandem_revision").await.unwrap();

        let mut writer = db.begin().await.unwrap();
        queue_wake(&mut writer, alice, 1, 1).await.unwrap();
        assert_eq!(flush_wakes(&db).await.unwrap(), 0);
        writer.rollback().await.unwrap();
        assert_eq!(flush_wakes(&db).await.unwrap(), 0);

        let mut writer = db.begin().await.unwrap();
        queue_wake(&mut writer, alice, 1, 1).await.unwrap();
        queue_wake(&mut writer, alice, 1, 1).await.unwrap();
        writer.commit().await.unwrap();
        let mut writer = db.begin().await.unwrap();
        queue_wake(&mut writer, alice, 1, 1).await.unwrap();
        assert_eq!(
            flush_wakes(&db).await.unwrap(),
            0,
            "wait for coalesced update"
        );
        writer.commit().await.unwrap();
        let mut first = db.begin().await.unwrap();
        assert_eq!(flush_wakes(&mut *first).await.unwrap(), 1);
        assert_eq!(flush_wakes(&db).await.unwrap(), 0, "skip an in-flight wake");
        first.rollback().await.unwrap();
        assert_eq!(flush_wakes(&db).await.unwrap(), 1);
        let message = tokio::time::timeout(Duration::from_secs(3), listener.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(message.payload(), alice.to_string());
        assert_eq!(flush_wakes(&db).await.unwrap(), 0);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn wakes_are_bounded_and_erased_with_an_account(db: PgPool) {
        sqlx::query(
            "WITH added AS (
            INSERT INTO users (id,handle) SELECT gen_random_uuid(), 'user' || n
            FROM generate_series(1, $1) n RETURNING id
        ) INSERT INTO revision_wakes(user_id) SELECT id FROM added",
        )
        .bind(WAKE_BATCH as i32 + 2)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("DELETE FROM users WHERE handle='user1'")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(flush_wakes(&db).await.unwrap(), WAKE_BATCH);
        assert_eq!(flush_wakes(&db).await.unwrap(), 1);
    }

    #[test]
    fn unrelated_members_receive_no_invalidation() {
        let revisions = Revisions::new();
        let alice = Uuid::from_u128(1);
        let bob = Uuid::from_u128(2);
        let (alice_stream, _alice_guard) = revisions.subscribe(alice);
        let (bob_stream, _bob_guard) = revisions.subscribe(bob);
        revisions.notify(alice);
        assert!(alice_stream.has_changed().unwrap());
        assert!(
            !bob_stream.has_changed().unwrap(),
            "Bob's stream should never consume Alice's invalidation"
        );
    }

    #[tokio::test]
    async fn initial_refresh_and_bursts_coalesce_for_multiple_tabs() {
        let revisions = Revisions::new();
        let alice = Uuid::from_u128(1);
        let (rx1, _guard1) = revisions.subscribe(alice);
        let (rx2, _guard2) = revisions.subscribe(alice);
        let mut a = WatchStream::new(rx1);
        let mut b = WatchStream::new(rx2);
        assert_eq!(a.next().await, Some(()));
        assert_eq!(b.next().await, Some(()));
        for _ in 0..1000 {
            revisions.notify(alice);
        }
        assert_eq!(a.next().await, Some(()));
        assert_eq!(b.next().await, Some(()));
        assert!(
            tokio::time::timeout(Duration::from_millis(10), a.next())
                .await
                .is_err()
        );
    }

    #[test]
    fn registration_cleanup_and_unknown_notifications() {
        let revisions = Revisions::new();
        let alice = Uuid::from_u128(1);
        let (_, first) = revisions.subscribe(alice);
        let (_, second) = revisions.subscribe(alice);
        revisions.notify(Uuid::from_u128(2));
        assert_eq!(revisions.0.lock().unwrap().len(), 1);
        drop(first);
        assert_eq!(revisions.0.lock().unwrap().len(), 1);
        drop(second);
        assert!(revisions.0.lock().unwrap().is_empty());
        revisions.notify(alice);
        assert!(revisions.0.lock().unwrap().is_empty());
        let (fresh, _fresh_guard) = revisions.subscribe(alice);
        assert!(!fresh.has_changed().unwrap());
    }

    #[test]
    fn reconnect_refreshes_each_active_member() {
        let revisions = Revisions::new();
        let (a, _ag) = revisions.subscribe(Uuid::from_u128(1));
        let (b, _bg) = revisions.subscribe(Uuid::from_u128(2));
        revisions.resync();
        assert!(a.has_changed().unwrap());
        assert!(b.has_changed().unwrap());
    }

    #[test]
    fn ten_thousand_members_target_only_one() {
        let revisions = Revisions::new();
        let watchers: Vec<_> = (0..10_000)
            .map(|i| revisions.subscribe(Uuid::from_u128(i)))
            .collect();
        revisions.notify(Uuid::from_u128(17));
        let changed = watchers
            .iter()
            .filter(|(rx, _)| rx.has_changed().unwrap())
            .count();
        assert_eq!(changed, 1);
    }

    // Explicit opt-in; this measures sequential delivery/drain CPU, not HTTP, SQL,
    // async scheduling, client refresh, or memory at 10k actual connected users.
    #[test]
    #[ignore = "synthetic fanout microbenchmark"]
    fn compare_legacy_and_member_scoped_fanout() {
        use std::time::Instant;
        use tokio::sync::broadcast;
        const WATCHERS: usize = 10_000;
        const UPDATES: usize = 100;
        let mut old = Vec::new();
        let mut new = Vec::new();
        for _ in 0..7 {
            let legacy = broadcast::channel::<Uuid>(1024).0;
            let mut receivers: Vec<_> = (0..WATCHERS).map(|_| legacy.subscribe()).collect();
            let scoped = Revisions::new();
            let mut watchers: Vec<_> = (0..WATCHERS)
                .map(|i| scoped.subscribe(Uuid::from_u128(i as u128)))
                .collect();

            let start = Instant::now();
            let mut legacy_matches = 0;
            for i in 0..UPDATES {
                let target = i * 97 % WATCHERS;
                legacy.send(Uuid::from_u128(target as u128)).unwrap();
                for (member, rx) in receivers.iter_mut().enumerate() {
                    if rx.try_recv().unwrap() == Uuid::from_u128(member as u128) {
                        legacy_matches += 1;
                    }
                }
            }
            old.push(start.elapsed().as_nanos());
            assert_eq!(legacy_matches, UPDATES);

            let start = Instant::now();
            for i in 0..UPDATES {
                let target = i * 97 % WATCHERS;
                scoped.notify(Uuid::from_u128(target as u128));
                let rx = &mut watchers[target].0;
                assert!(rx.has_changed().unwrap());
                *rx.borrow_and_update();
            }
            new.push(start.elapsed().as_nanos());
            assert!(watchers.iter().all(|(rx, _)| !rx.has_changed().unwrap()));
        }
        old.sort_unstable();
        new.sort_unstable();
        println!(
            "watchers={WATCHERS} updates={UPDATES} old_median_ns={} new_median_ns={} old_raw_receives={} new_raw_receives={}",
            old[3],
            new[3],
            WATCHERS * UPDATES,
            UPDATES
        );
        println!("old_samples_ns={old:?}; new_samples_ns={new:?}");
    }
}

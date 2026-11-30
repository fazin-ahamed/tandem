// SPDX-License-Identifier: AGPL-3.0-only
//! The screen lock. Nothing counts while it lasts, so a lock is recorded as `presence.change` and the engine takes
//! that time out. A lock whose unlock was missed can't run on: the next activity of a person ends it at that
//! moment, and the recorder asks the desktop again every few seconds.

use crate::store::{Draft, Store};
use anyhow::Result;
use serde_json::json;
use tandem_events::Actor;

/// The lock's start, while it is open.
const OPEN: &str = "locked_since";
/// Set once a lock has been seen on this journal, so the desktop's lock reporting is known to work here.
const SEEN: &str = "lock_seen";
/// The last state reported by `source.health`, so each change is recorded once.
const HEALTH: &str = "lock_health";
/// When the desktop's answer started failing, while it still is.
const FAILING: &str = "lock_failing_since";
/// How long the desktop may fail to answer before that is recorded. Shorter failures, such as a bus that isn't up yet
/// at login, show in `tandem doctor` but don't become a record in the journal.
const GRACE_MS: i64 = 10 * 60_000;
const WORKING: &str = "working";
const UNCONFIRMED: &str = "lock-unconfirmed";
const UNAVAILABLE: &str = "lock-unavailable";

/// Whether this session's screen is locked, as the desktop reports it.
pub struct Session(os::Session);

impl Session {
    pub fn open() -> Result<Self, String> {
        os::Session::open().map(Session)
    }

    pub fn locked(&mut self) -> Result<bool, String> {
        self.0.locked()
    }
}

/// Records what the desktop said at `at`. A read that fails changes nothing about an open lock: it stays open until
/// the desktop says otherwise or a person's activity ends it.
pub fn observe(store: &Store, reading: Result<bool, String>, at: i64) -> Result<()> {
    match reading {
        Ok(locked) => {
            // Written only when it changes: this runs every few seconds, and each write is synced to disk.
            if store.meta(FAILING)?.is_some() {
                store.set_meta(FAILING, None)?;
            }
            set(store, locked, at)?;
            let seen = store.meta(SEEN)?.is_some();
            health(store, if seen { WORKING } else { UNCONFIRMED }, at, None)
        }
        Err(_) => {
            let since = match store.meta(FAILING)?.and_then(|v| v.parse().ok()) {
                Some(since) => since,
                None => {
                    store.set_meta(FAILING, Some(&at.to_string()))?;
                    at
                }
            };
            if at - since < GRACE_MS {
                return Ok(());
            }
            health(store, UNAVAILABLE, at, Some(at - since))
        }
    }
}

/// Moves the journal to the lock state the desktop reports: a lock starts once, and an open lock ends once.
pub fn set(store: &Store, locked: bool, at: i64) -> Result<()> {
    match (locked, open_since(store)?) {
        (true, None) => {
            crate::presence(store, "lock", at)?;
            store.set_meta(OPEN, Some(&at.to_string()))?;
            store.set_meta(SEEN, Some("1"))?;
        }
        (false, Some(since)) => {
            crate::presence(store, "unlock", at.max(since))?;
            store.set_meta(OPEN, None)?;
        }
        _ => {}
    }
    Ok(())
}

/// A person's activity at `at` proves the screen is open. An open lock that started before it ends there, so a
/// missed unlock can't take away everything after it.
pub fn heal(store: &Store, at: i64) -> Result<()> {
    match open_since(store)? {
        Some(since) if at > since => {
            crate::presence(store, "unlock", at)?;
            store.set_meta(OPEN, None)?;
            Ok(())
        }
        _ => Ok(()),
    }
}

fn open_since(store: &Store) -> Result<Option<i64>> {
    Ok(store.meta(OPEN)?.and_then(|v| v.parse().ok()))
}

/// Says what the desktop reports, once per change. A session that never shows a lock is not called covered, and
/// `gap_ms` says how long locks went unseen.
fn health(store: &Store, state: &str, at: i64, gap: Option<i64>) -> Result<()> {
    if store.meta(HEALTH)?.as_deref() == Some(state) {
        return Ok(());
    }
    let mut draft = Draft::new("recorder", "source.health", Actor::Unknown, at);
    draft.payload = if state == WORKING {
        json!({ "capabilities": ["screen_lock"] })
    } else {
        json!({ "capabilities": [], "code": state, "gap_ms": gap.unwrap_or(0).max(0) })
    };
    store.append(draft)?;
    store.set_meta(HEALTH, Some(state))?;
    Ok(())
}

/// What `tandem doctor` says about the screen lock on this computer.
pub fn describe(store: &Store) -> String {
    let seen = store.meta(SEEN).ok().flatten().is_some();
    match Session::open() {
        Ok(_) if seen => "detected through systemd-logind, and a lock has been seen here".into(),
        Ok(_) => "detected through systemd-logind, but no lock has been seen here yet, so it's \
                  unconfirmed. Locked time is not counted once one is"
            .into(),
        Err(why) => format!(
            "not detected: {why}. Time while the screen is locked may count for up to two minutes \
             next to your activity"
        ),
    }
}

#[cfg(target_os = "linux")]
mod os {
    //! The session's `LockedHint` from systemd-logind. Read without caching, so each answer is current.

    use std::fmt::Display;
    use zbus::blocking::{Connection, Proxy};
    use zbus::proxy::CacheProperties;
    use zbus::zvariant::OwnedObjectPath;

    const SERVICE: &str = "org.freedesktop.login1";
    const MANAGER: &str = "/org/freedesktop/login1";
    const SESSION: &str = "org.freedesktop.login1.Session";

    fn text(error: impl Display) -> String {
        error.to_string()
    }

    pub struct Session {
        connection: Connection,
        path: OwnedObjectPath,
    }

    impl Session {
        pub fn open() -> Result<Self, String> {
            let connection = Connection::system()
                .map_err(|e| format!("the system bus is unavailable ({})", text(e)))?;
            let manager = Proxy::new(
                &connection,
                SERVICE,
                MANAGER,
                "org.freedesktop.login1.Manager",
            )
            .map_err(text)?;
            let path: OwnedObjectPath = manager
                .call("GetSessionByPID", &std::process::id())
                .map_err(|e| {
                    format!(
                        "systemd-logind has no session for this process ({})",
                        text(e)
                    )
                })?;
            let session = Session { connection, path };
            if session.get("Remote")? {
                return Err(
                    "this is a remote session, so the desktop's lock isn't seen here".into(),
                );
            }
            session.locked()?;
            Ok(session)
        }

        fn proxy(&self) -> Result<Proxy<'_>, String> {
            zbus::blocking::proxy::Builder::<Proxy>::new(&self.connection)
                .destination(SERVICE)
                .and_then(|b| b.path(self.path.as_str()))
                .and_then(|b| b.interface(SESSION))
                .map(|b| b.cache_properties(CacheProperties::No))
                .and_then(|b| b.build())
                .map_err(text)
        }

        fn get<T: TryFrom<zbus::zvariant::OwnedValue>>(&self, name: &str) -> Result<T, String>
        where
            T::Error: Into<zbus::Error>,
        {
            self.proxy()?.get_property(name).map_err(text)
        }

        pub fn locked(&self) -> Result<bool, String> {
            self.get("LockedHint")
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod os {
    //! Not built here yet: macOS and Windows need native calls that can't be run from this build machine.

    pub struct Session;

    impl Session {
        pub fn open() -> Result<Self, String> {
            Err("screen lock detection is not built for this system yet".into())
        }

        pub fn locked(&self) -> Result<bool, String> {
            Err("screen lock detection is not built for this system yet".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::DAY_MS;
    use tandem_engine::{Policy, compute};
    use tandem_events::Event;
    use uuid::Uuid;

    const START: i64 = 1_795_903_200_000;
    const MINUTE: i64 = 60_000;

    struct Journal {
        folder: std::path::PathBuf,
        store: Store,
    }

    impl Journal {
        fn new() -> Self {
            let folder =
                std::env::temp_dir().join(format!("tandem-lock-{}", Uuid::new_v4().simple()));
            let store = Store::open(&folder.join("state"), &folder.join("home")).unwrap();
            Journal { folder, store }
        }

        /// A prompt you typed, as the Claude Code hook records it: a point that holds 20 s forward.
        fn typed(&self, at: i64) {
            let project = self.project();
            let mut draft = Draft::new("claude", "human.prompt.submit", Actor::Human, at);
            draft.project = Some(&project);
            draft.payload = json!({ "turn_id": format!("t{at}") });
            self.store.append(draft).unwrap();
        }

        fn project(&self) -> String {
            let root = self.folder.join("home/app");
            std::fs::create_dir_all(root.join(".git")).unwrap();
            self.store.add_project(&root).unwrap().id
        }

        /// The ledger's human time in seconds, from every event in the journal.
        fn seconds(&self) -> i64 {
            let mut statement = self
                .store
                .db
                .prepare("SELECT seq, project, body FROM events ORDER BY seq")
                .unwrap();
            let events: Vec<Event> = statement
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .unwrap()
                .map(|row| {
                    let (seq, project, body) = row.unwrap();
                    let project = project.and_then(|p| Uuid::parse_str(&p).ok());
                    Event::check(Store::envelope(&body, seq, Uuid::nil(), project).unwrap())
                        .unwrap()
                })
                .collect();
            let ledger = compute(&events, &Policy::strict(), START + DAY_MS);
            ledger
                .totals(None, tandem_engine::Span::new(0, START + DAY_MS))
                .credit_ms
                / 1_000
        }

        fn states(&self) -> Vec<String> {
            let mut statement = self
                .store
                .db
                .prepare(
                    "SELECT body FROM events WHERE event_type = 'presence.change' ORDER BY seq",
                )
                .unwrap();
            statement
                .query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .map(|b| {
                    let value: serde_json::Value = serde_json::from_str(&b.unwrap()).unwrap();
                    value["payload"]["state"].as_str().unwrap().to_owned()
                })
                .collect()
        }
    }

    impl Drop for Journal {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn time_while_locked_is_not_counted_and_the_unlock_ends_it() {
        let journal = Journal::new();
        journal.typed(START + 2 * MINUTE - 5_000);
        observe(&journal.store, Ok(true), START + 2 * MINUTE).unwrap();
        observe(&journal.store, Ok(false), START + 12 * MINUTE).unwrap();
        journal.typed(START + 13 * MINUTE);
        assert_eq!(journal.states(), ["lock", "unlock"]);
        // The first keypress holds 20 s forward, cut by the lock after 5 s. The later one holds its full 20 s.
        assert_eq!(journal.seconds(), 25);
    }

    #[test]
    fn a_missed_unlock_is_ended_by_the_next_activity_of_a_person() {
        let journal = Journal::new();
        observe(&journal.store, Ok(true), START).unwrap();
        // The unlock was never seen. The person types 30 minutes later.
        journal.typed(START + 30 * MINUTE);
        assert_eq!(journal.states(), ["lock", "unlock"]);
        let unlock_at: i64 = journal
            .store
            .db
            .query_row(
                "SELECT occurred_at_ms FROM events WHERE event_type = 'presence.change' ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unlock_at, START + 30 * MINUTE);
        // The keypress after the missed unlock still counts, and nothing before it does.
        assert_eq!(journal.seconds(), 20);
    }

    #[test]
    fn activity_from_before_the_lock_does_not_end_it() {
        let journal = Journal::new();
        observe(&journal.store, Ok(true), START).unwrap();
        journal.typed(START - MINUTE);
        assert_eq!(journal.states(), ["lock"]);
    }

    #[test]
    fn an_unreadable_desktop_keeps_an_open_lock_and_is_recorded_after_the_grace_period() {
        let journal = Journal::new();
        observe(&journal.store, Ok(true), START).unwrap();
        let down = Err("the system bus is unavailable".to_owned());
        // A short failure, such as a bus that isn't up yet, changes nothing in the journal.
        observe(&journal.store, down.clone(), START + MINUTE).unwrap();
        observe(&journal.store, down.clone(), START + 2 * MINUTE).unwrap();
        assert_eq!(journal.states(), ["lock"]);
        assert_eq!(
            journal.store.meta(HEALTH).unwrap().as_deref(),
            Some(WORKING)
        );
        // Still unreadable after the grace period: recorded once, with how long it has lasted.
        observe(&journal.store, down.clone(), START + MINUTE + GRACE_MS).unwrap();
        observe(&journal.store, down, START + 2 * MINUTE + GRACE_MS).unwrap();
        assert_eq!(journal.states(), ["lock"]);
        assert_eq!(
            journal.store.meta(HEALTH).unwrap().as_deref(),
            Some(UNAVAILABLE)
        );
        let last: serde_json::Value = journal
            .store
            .db
            .query_row(
                "SELECT body FROM events WHERE event_type = 'source.health' ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get::<_, String>(0),
            )
            .map(|b| serde_json::from_str(&b).unwrap())
            .unwrap();
        assert_eq!(last["payload"]["code"], UNAVAILABLE);
        // Measured from the first failure, so it equals the grace period when it is recorded.
        assert_eq!(last["payload"]["gap_ms"], GRACE_MS);
        let recorded: i64 = journal
            .store
            .db
            .query_row(
                "SELECT count(*) FROM events WHERE event_type = 'source.health'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // Working when the lock was first seen, then unavailable once.
        assert_eq!(recorded, 2);
    }

    #[test]
    fn a_desktop_that_never_reports_a_lock_is_unconfirmed_not_covered() {
        let journal = Journal::new();
        observe(&journal.store, Ok(false), START).unwrap();
        observe(&journal.store, Ok(false), START + MINUTE).unwrap();
        assert_eq!(
            journal.store.meta(HEALTH).unwrap().as_deref(),
            Some(UNCONFIRMED)
        );
        let health: i64 = journal
            .store
            .db
            .query_row(
                "SELECT count(*) FROM events WHERE event_type = 'source.health'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // One record for the state, not one per poll.
        assert_eq!(health, 1);
        assert!(journal.states().is_empty());
    }
}

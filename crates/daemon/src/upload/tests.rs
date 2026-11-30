// SPDX-License-Identifier: AGPL-3.0-only
//! Upload against a stand-in server that fails on cue. Each event must arrive exactly once, and none may be lost.

use super::*;
use crate::standin::{Fault, Project, Standin};
use crate::store::Draft;
use std::collections::VecDeque;
use std::path::PathBuf;
use tandem_events::Actor;

/// A throwaway journal folder, removed when dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let root = std::env::temp_dir().join(format!("tandem-{name}-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(root.join("home/code/app")).unwrap();
        Folder(root)
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    fn open(&self) -> Mutex<Store> {
        Mutex::new(Store::open(&self.0.join("state"), &self.home()).unwrap())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Points the journal at the stand-in, with a key. The journal here isn't the default one, so the key stays in it.
fn paired(store: &Mutex<Store>, url: &str) {
    let store = lock(store);
    let device = Uuid::new_v4().to_string();
    store.set_meta("server", Some(url)).unwrap();
    store.set_meta("device", Some(&device)).unwrap();
    secrets::save(&store, &device, "TOKEN").unwrap();
}

fn quiet(store: &Store, at: i64) {
    let mut draft = Draft::new("recorder", "presence.change", Actor::Unknown, at);
    draft.payload = json!({ "state": "pause" });
    store.append(draft).unwrap();
}

fn focus(store: &Store, project: &str, at: i64) {
    let mut draft = Draft::new("vscode", "focus.sample", Actor::Unknown, at);
    draft.project = Some(project);
    draft.payload = json!({ "surface": "editor", "focused": true });
    store.append(draft).unwrap();
}

fn add_project(store: &Store, root: &Path) -> String {
    store.add_project(root).unwrap().id
}

fn origin(root: &Path, url: &str) {
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(
        root.join(".git/config"),
        format!("[remote \"origin\"]\n\turl = {url}\n"),
    )
    .unwrap();
}

fn waiting(store: &Mutex<Store>) -> i64 {
    lock(store)
        .db
        .query_row("SELECT count(*) FROM events WHERE sent = 0", [], |r| {
            r.get(0)
        })
        .unwrap()
}

/// The event IDs in the journal, in order.
fn event_ids(store: &Mutex<Store>) -> Vec<String> {
    let store = lock(store);
    let mut statement = store
        .db
        .prepare("SELECT body FROM events ORDER BY seq")
        .unwrap();
    statement
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|body| {
            let event: Value = serde_json::from_str(&body.unwrap()).unwrap();
            event["event_id"].as_str().unwrap().to_owned()
        })
        .collect()
}

/// Makes every mapped project's repository link due to be read again, as if an hour had passed.
fn due_now(store: &Mutex<Store>) {
    lock(store)
        .db
        .execute("UPDATE projects SET repo_checked_ms = NULL", [])
        .unwrap();
}

/// Sends until nothing is left, with a limit so a stuck queue fails the test. Returns the failed rounds.
async fn drain_all(store: &Mutex<Store>, client: &Client) -> usize {
    let mut failed = 0;
    for _ in 0..80 {
        let before = waiting(store);
        match once(store, client).await {
            Ok(sent) => {
                if sent.answered == 0 && sent.wait.is_none() && waiting(store) == 0 {
                    return failed;
                }
            }
            Err(_) => {
                failed += 1;
                assert_eq!(waiting(store), before, "a failed round settled events");
            }
        }
    }
    panic!("the queue never emptied");
}

fn stored_once(server: &Standin, ids: &[String]) {
    let book = server.book.lock().unwrap();
    assert_eq!(book.stored.len(), ids.len(), "{:?}", book.stored);
    assert!(book.stored.values().all(|n| *n == 1), "{:?}", book.stored);
    assert!(ids.iter().all(|id| book.stored.contains_key(id)));
}

#[tokio::test]
async fn events_wait_out_every_kind_of_failure_and_arrive_once() {
    let folder = Folder::new("outage");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let now = crate::now_ms();
    {
        let s = lock(&store);
        let project = add_project(&s, &folder.home().join("code/app"));
        for i in 0..5 {
            quiet(&s, now - 1_000 + i);
            focus(&s, &project, now + i);
        }
    }
    let ids = event_ids(&store);
    server.book.lock().unwrap().faults = VecDeque::from([
        Fault::Down,
        Fault::Status(500, None),
        Fault::Status(429, Some("1")),
        Fault::Garbage,
        Fault::Partial(2),
        Fault::LostAnswer,
        Fault::Status(503, None),
    ]);
    // Down, 500, garbage, a lost answer and 503 each fail their round. The 429 pauses, the partial answer
    // settles two, and the resend after a lost answer is counted as a duplicate.
    assert_eq!(drain_all(&store, &client().unwrap()).await, 5);
    assert_eq!(waiting(&store), 0);
    stored_once(&server, &ids);
    assert!(lock(&store).meta("sent_ms").unwrap().is_some());
    assert!(lock(&store).meta("problem").unwrap().is_some());
}

#[tokio::test]
async fn an_event_the_server_refuses_is_settled_alone_and_the_rest_arrive() {
    let folder = Folder::new("refused");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    {
        let s = lock(&store);
        for i in 0..4 {
            quiet(&s, crate::now_ms() + i);
        }
    }
    let ids = event_ids(&store);
    server.book.lock().unwrap().refuse = Some(ids[1].clone());
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    assert_eq!(waiting(&store), 0);
    let rejected: Vec<(String, String)> = {
        let s = lock(&store);
        let mut statement =
            s.db.prepare("SELECT body, rejected FROM events WHERE rejected IS NOT NULL")
                .unwrap();
        statement
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .map(|row| {
                let (body, reason) = row.unwrap();
                let event: Value = serde_json::from_str(&body).unwrap();
                (event["event_id"].as_str().unwrap().to_owned(), reason)
            })
            .collect()
    };
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].0, ids[1]);
    assert!(rejected[0].1.contains("HTTP 400"), "{rejected:?}");
    let book = server.book.lock().unwrap();
    assert_eq!(book.stored.len(), 3);
    assert!(!book.stored.contains_key(&ids[1]));
}

#[tokio::test]
async fn a_round_that_refuses_everything_settles_nothing() {
    let folder = Folder::new("systemic");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    quiet(&lock(&store), crate::now_ms());
    let bad = event_ids(&store)[0].clone();
    server.book.lock().unwrap().refuse = Some(bad);
    // Alone, the refusal may be the server's fault, so it is not settled.
    assert!(once(&store, &client().unwrap()).await.is_err());
    assert_eq!(waiting(&store), 1);
    assert!(lock(&store).meta("problem").unwrap().is_some());
    // A good event in the same round shows the server works, so the refused one is settled.
    quiet(&lock(&store), crate::now_ms() + 1);
    let sent = once(&store, &client().unwrap()).await.unwrap();
    assert_eq!(sent.answered, 2);
    assert_eq!(waiting(&store), 0);
}

#[tokio::test]
async fn a_closed_journal_keeps_its_events_and_its_key_for_the_next_run() {
    let folder = Folder::new("reopen");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    {
        let s = lock(&store);
        for i in 0..3 {
            quiet(&s, crate::now_ms() + i);
        }
    }
    let first = event_ids(&store);
    server.book.lock().unwrap().faults = VecDeque::from([Fault::Down]);
    assert!(once(&store, &client().unwrap()).await.is_err());
    drop(store);
    // A new process opens the same journal: the events and the key are still there.
    let store = folder.open();
    quiet(&lock(&store), crate::now_ms() + 9);
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    let mut all = first;
    all.extend(event_ids(&store).into_iter().skip(3));
    stored_once(&server, &all);
}

#[tokio::test]
async fn a_key_the_server_refuses_pauses_sending_and_says_so() {
    let folder = Folder::new("refused-key");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    quiet(&lock(&store), crate::now_ms());
    server.book.lock().unwrap().faults = VecDeque::from([Fault::Status(401, None)]);
    assert!(once(&store, &client().unwrap()).await.is_err());
    assert_eq!(waiting(&store), 1);
    let problem = lock(&store).meta("problem").unwrap().unwrap();
    assert!(problem.contains("Pair it again"), "{problem}");
    assert!(server.book.lock().unwrap().stored.is_empty());
}

#[tokio::test]
async fn a_project_deleted_on_the_server_is_mapped_again_and_its_events_arrive() {
    let folder = Folder::new("deleted");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let root = folder.home().join("code/app");
    {
        let s = lock(&store);
        let project = add_project(&s, &root);
        focus(&s, &project, crate::now_ms());
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    server.book.lock().unwrap().projects.clear();
    {
        let s = lock(&store);
        let project = s.projects().unwrap()[0].id.clone();
        focus(&s, &project, crate::now_ms() + 1);
    }
    // One drain maps the project again and sends its event, without waiting for the next round.
    assert_eq!(drain(&store, &client().unwrap()).await.unwrap(), (1, None));
    assert_eq!(waiting(&store), 0);
    let book = server.book.lock().unwrap();
    assert_eq!(book.created.len(), 2);
    assert_eq!(book.stored.len(), 2);
    assert!(book.stored.values().all(|n| *n == 1));
}

#[tokio::test]
async fn a_moved_folder_or_second_clone_joins_the_project_with_its_repository() {
    let folder = Folder::new("moved");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let id = Uuid::new_v4().to_string();
    server.book.lock().unwrap().projects.push(Project {
        id: id.clone(),
        name: "old-name".into(),
        repo_url: "https://github.com/acme/tool".into(),
    });
    let root = folder.home().join("code/new-name");
    origin(&root, "git@github.com:acme/tool.git");
    {
        let s = lock(&store);
        let project = add_project(&s, &root);
        focus(&s, &project, crate::now_ms());
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    let book = server.book.lock().unwrap();
    assert!(book.created.is_empty(), "{:?}", book.created);
    assert_eq!(book.accepted_projects, vec![Some(id)]);
}

#[tokio::test]
async fn one_folder_name_with_different_repositories_stays_apart() {
    let folder = Folder::new("apart");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let existing = Uuid::new_v4().to_string();
    server.book.lock().unwrap().projects.push(Project {
        id: existing.clone(),
        name: "app".into(),
        repo_url: "https://github.com/acme/app".into(),
    });
    let root = folder.home().join("code/app");
    origin(&root, "https://github.com/other/app");
    {
        let s = lock(&store);
        let project = add_project(&s, &root);
        focus(&s, &project, crate::now_ms());
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    let book = server.book.lock().unwrap();
    assert_eq!(book.created.len(), 1);
    assert_eq!(book.created[0]["name"], "app 2");
    assert_eq!(book.created[0]["repo_url"], "https://github.com/other/app");
    assert_ne!(
        book.accepted_projects[0].as_deref(),
        Some(existing.as_str())
    );
}

#[tokio::test]
async fn a_name_matches_an_unlinked_project_that_no_other_folder_uses() {
    let folder = Folder::new("names");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let by_name = Uuid::new_v4().to_string();
    server.book.lock().unwrap().projects.push(Project {
        id: by_name.clone(),
        name: "app".into(),
        repo_url: String::new(),
    });
    {
        let s = lock(&store);
        let project = add_project(&s, &folder.home().join("code/app"));
        focus(&s, &project, crate::now_ms());
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    assert!(server.book.lock().unwrap().created.is_empty());
    assert_eq!(
        server.book.lock().unwrap().accepted_projects,
        vec![Some(by_name)]
    );

    // That project is another folder's now, so a second folder of the same name gets its own.
    let linked = folder.home().join("elsewhere/app");
    origin(&linked, "https://codeberg.org/acme/app");
    {
        let s = lock(&store);
        let project = add_project(&s, &linked);
        focus(&s, &project, crate::now_ms() + 1);
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    let book = server.book.lock().unwrap();
    assert_eq!(book.created.len(), 1);
    assert_eq!(book.created[0]["repo_url"], "https://codeberg.org/acme/app");
}

#[tokio::test]
async fn pairing_again_rejoins_an_unlinked_project_and_then_links_it() {
    let folder = Folder::new("rejoin");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let existing = Uuid::new_v4().to_string();
    server.book.lock().unwrap().projects.push(Project {
        id: existing.clone(),
        name: "app".into(),
        repo_url: String::new(),
    });
    let root = folder.home().join("code/app");
    origin(&root, "https://github.com/acme/app");
    {
        let s = lock(&store);
        let project = add_project(&s, &root);
        focus(&s, &project, crate::now_ms());
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    {
        let book = server.book.lock().unwrap();
        assert!(book.created.is_empty(), "{:?}", book.created);
        assert_eq!(book.accepted_projects, vec![Some(existing.clone())]);
    }
    let on_server = || -> Option<String> {
        lock(&store)
            .db
            .query_row("SELECT repo_on_server FROM projects", [], |r| r.get(0))
            .unwrap()
    };
    // The link wasn't assumed to be there: it was sent.
    assert_eq!(on_server().as_deref(), Some("https://github.com/acme/app"));
    assert_eq!(
        server.book.lock().unwrap().projects[0].repo_url,
        "https://github.com/acme/app"
    );
}

#[tokio::test]
async fn a_link_that_appears_later_is_set_once_and_a_refusal_is_never_overwritten() {
    let folder = Folder::new("links");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    // A project made before its folder had a remote.
    let app = folder.home().join("code/app");
    {
        let s = lock(&store);
        let project = add_project(&s, &app);
        focus(&s, &project, crate::now_ms());
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    origin(&app, "https://github.com/acme/app");
    due_now(&store);
    once(&store, &client().unwrap()).await.unwrap();
    due_now(&store);
    once(&store, &client().unwrap()).await.unwrap();
    let puts = |book: &Standin| {
        book.book
            .lock()
            .unwrap()
            .requests
            .iter()
            .filter(|r| r.starts_with("PUT "))
            .count()
    };
    // Set once; the second check finds the server already has it.
    assert_eq!(puts(&server), 1);
    assert_eq!(
        server.book.lock().unwrap().projects[0].repo_url,
        "https://github.com/acme/app"
    );

    // A project matched by name with no link, whose owner then sets a different link on the server.
    let legacy = Uuid::new_v4().to_string();
    server.book.lock().unwrap().projects.push(Project {
        id: legacy,
        name: "legacy".into(),
        repo_url: String::new(),
    });
    let legacy_root = folder.home().join("code/legacy");
    {
        let s = lock(&store);
        let project = add_project(&s, &legacy_root);
        focus(&s, &project, crate::now_ms() + 1);
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    origin(&legacy_root, "https://github.com/acme/legacy");
    server.book.lock().unwrap().link_status = 409;
    due_now(&store);
    once(&store, &client().unwrap()).await.unwrap();
    due_now(&store);
    once(&store, &client().unwrap()).await.unwrap();
    assert_eq!(puts(&server), 2, "the refused link was retried");
}

#[tokio::test]
async fn a_server_without_link_support_is_not_an_error() {
    let folder = Folder::new("unsupported");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let app = folder.home().join("code/app");
    {
        let s = lock(&store);
        let project = add_project(&s, &app);
        focus(&s, &project, crate::now_ms());
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    origin(&app, "https://github.com/acme/app");
    server.book.lock().unwrap().link_status = 404;
    due_now(&store);
    // The link is tried once per check and events still go through.
    assert_eq!(
        once(&store, &client().unwrap()).await.unwrap(),
        Sent::default()
    );
    quiet(&lock(&store), crate::now_ms() + 1);
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    let s = lock(&store);
    let on_server: Option<String> =
        s.db.query_row("SELECT repo_on_server FROM projects", [], |r| r.get(0))
            .unwrap();
    assert_eq!(on_server, None);
    drop(s);
    assert_eq!(
        server
            .book
            .lock()
            .unwrap()
            .requests
            .iter()
            .filter(|r| r.starts_with("PUT "))
            .count(),
        1
    );
}

#[tokio::test]
async fn opting_out_sends_no_repository_link_at_all() {
    let folder = Folder::new("optout");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    lock(&store).set_meta("repo_links", Some("off")).unwrap();
    let root = folder.home().join("code/app");
    origin(&root, "https://github.com/acme/app");
    {
        let s = lock(&store);
        let project = add_project(&s, &root);
        focus(&s, &project, crate::now_ms());
    }
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    due_now(&store);
    quiet(&lock(&store), crate::now_ms() + 1);
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    let book = server.book.lock().unwrap();
    assert_eq!(book.created.len(), 1);
    assert_eq!(book.created[0]["repo_url"], "");
    assert!(book.requests.iter().all(|r| !r.starts_with("PUT ")));
}

#[test]
fn retry_after_is_honoured_in_seconds_or_as_a_date_and_capped() {
    assert_eq!(wait_for(Some("7")), Duration::from_secs(7));
    assert_eq!(wait_for(Some("0")), Duration::from_secs(1));
    assert_eq!(wait_for(Some("99999")), Duration::from_secs(900));
    assert_eq!(wait_for(None), Duration::from_secs(30));
    assert_eq!(wait_for(Some("soon")), Duration::from_secs(30));
    let date = (chrono::Utc::now() + chrono::Duration::seconds(120)).to_rfc2822();
    let waited = wait_for(Some(&date)).as_secs();
    assert!((100..=120).contains(&waited), "{waited}");
}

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
        // The recorder resolves links, so the stand-in lives where the links already are resolved (macOS keeps
        // its temp folder behind one).
        let base = std::env::temp_dir();
        #[cfg(unix)]
        let base = base.canonicalize().unwrap_or(base);
        let root = base.join(format!("tandem-{name}-{}", Uuid::new_v4().simple()));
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
    // Resolved first, as `tandem add` does: on Windows the temp folder arrives in its short form.
    // Some tests add a folder that isn't there.
    let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    store.add_project(&root).unwrap().id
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
async fn widget_shows_only_unresolved_upload_problems() {
    let folder = Folder::new("widget-sync");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let client = client().unwrap();
    let widget = || crate::widget::state(&lock(&store), crate::now_ms()).unwrap();
    let now = crate::now_ms();
    quiet(&lock(&store), now - 500);
    quiet(&lock(&store), now - 400);
    server.book.lock().unwrap().faults = VecDeque::from([Fault::Down, Fault::Partial(1)]);

    assert!(once(&store, &client).await.is_err());
    assert!(widget()["problem"].is_string());
    assert_eq!(once(&store, &client).await.unwrap().answered, 1);
    // Even a partial batch can advance sent_ms. One event is still waiting.
    lock(&store)
        .set_meta("problem_ms", Some(&(now - 100).to_string()))
        .unwrap();
    assert!(widget()["problem"].is_string());
    assert_eq!(once(&store, &client).await.unwrap().answered, 1);
    assert!(widget()["problem"].is_null());
    assert!(lock(&store).meta("problem").unwrap().is_some());

    // Fresh activity between syncs must not bring the old warning back.
    quiet(&lock(&store), crate::now_ms() + 1);
    assert!(widget()["problem"].is_null());
    server.book.lock().unwrap().faults.push_back(Fault::Down);
    assert!(once(&store, &client).await.is_err());
    assert!(widget()["problem"].is_string());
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
async fn project_lookup_reports_a_refused_device_key() {
    let response = reqwest::Response::from(
        axum::http::Response::builder()
            .status(401)
            .body("")
            .unwrap(),
    );
    assert!(upload_detail(response).await.contains("tandem login"));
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

/// The kinds of text a prompt and a patch really carry: a live key, a token, an address, a name, a path, a
/// session id, a reference someone's work is filed under, and a passphrase in the code. None of these words
/// is a word the recorder uses for itself, and none is a fixture's own project or file name.
const HOSTILE: [&str; 8] = [
    concat!("sk_li", "ve_51M7qXp2eZvKYlo2CwR4bT9x"),
    "ghp_9Kj2mNpQrStUvWxYz0123456789AbCd",
    "marsh.prieto@example-corp.invalid",
    "Marsh Prieto",
    "/var/lib/marsh/receipts/ledger-2024.log",
    "sid-notareal-cookie",
    "ACME-KYC-9931",
    "hunter2-correct-horse-battery",
];

fn prompt_text() -> String {
    format!(
        "Rewrite the appraisal notes: {name} sent {key} from {mail} and the deploy log at {path} shows \
         {token} in the auth header, filed under {ticket} for {cookie}. Guard the arithmetic.",
        name = HOSTILE[3],
        key = HOSTILE[0],
        mail = HOSTILE[2],
        path = HOSTILE[4],
        token = HOSTILE[1],
        ticket = HOSTILE[6],
        cookie = HOSTILE[5],
    )
}

fn patch_lines() -> Vec<String> {
    vec![
        "-fn notes() -> u32 { 0 }".to_owned(),
        format!(
            "+fn notes() -> u32 {{ priced({}) }} // {name}",
            HOSTILE[6],
            name = HOSTILE[3]
        ),
        format!("+// ask {} by {}", HOSTILE[2], HOSTILE[7]),
        format!(
            "+// see {}",
            HOSTILE[4].rsplit('/').next().unwrap_or_default()
        ),
    ]
}

/// A second run with the switch on and words that share nothing with the hostile report. Whatever the recorder
/// writes here is its own shape: a record's field names and closed labels appear whatever the text was, and a
/// word that only shows up in the hostile run came out of that text.
fn shape_text() -> String {
    "Does the ribbon redraw when a card folds? Check the marquee widths and prune the drift list."
        .to_owned()
}

fn shape_lines() -> Vec<String> {
    vec![
        "-fn ribbon() -> u32 { 0 }".to_owned(),
        "+fn ribbon() -> u32 { 4 } // folded once".to_owned(),
    ]
}

/// One prompt and one patch out of one session, as a harness would hand them over.
fn reports(
    store: &Store,
    root: &std::path::Path,
    file: &std::path::Path,
    words: &str,
    lines: &[String],
) {
    let at = crate::now_ms();
    let busy = || {
        Some(crate::idle::Reading {
            idle_ms: 0,
            proves_input: true,
            lately: None,
        })
    };
    crate::observe::hook(
        store,
        "claude",
        &json!({
            "hook_event_name": "UserPromptSubmit", "session_id": "trip", "cwd": root,
            "model": "claude-sonnet-5", "prompt": words,
        }),
        busy(),
        at,
    )
    .unwrap();
    crate::observe::hook(
        store,
        "claude",
        &json!({
            "hook_event_name": "PostToolUse", "session_id": "trip", "cwd": root,
            "tool_name": "Edit", "tool_use_id": "call-notes-1",
            "tool_input": {"file_path": file, "old_string": "fn notes() -> u32 { 0 }"},
            "tool_response": {"filePath": file, "structuredPatch": [{
                "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": lines.len() as i64 + 1,
                "lines": lines,
            }]},
        }),
        busy(),
        at + 1_000,
    )
    .unwrap();
}

/// Every byte a recorder wrote: each row of its outbox, then the file that holds them and its sidecars. The
/// outbox is the events table, so its rows are in the first half and the log, key and lock files in the second.
fn written_under(state: &std::path::Path, store: &Store) -> Vec<String> {
    let mut out: Vec<String> = store
        .db
        .prepare("SELECT event_type, body, rejected FROM events")
        .unwrap()
        .query_map([], |r| {
            Ok(format!(
                "{} {} {}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default()
            ))
        })
        .unwrap()
        .map(|row| row.unwrap())
        .collect();
    let mut stack = vec![state.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(raw) = std::fs::read(&path) {
                out.push(format!(
                    "{} {}",
                    path.display(),
                    String::from_utf8_lossy(&raw)
                ));
            }
        }
    }
    out
}

/// The switch's own state, and whether anything was refused on the way in.
fn records(store: &Store) -> i64 {
    store
        .db
        .query_row(
            "SELECT count(*) FROM events WHERE event_type = 'feature.record'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn health(store: &Store) -> Vec<String> {
    store
        .db
        .prepare("SELECT body FROM events WHERE event_type = 'source.health'")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|row| row.unwrap())
        .collect()
}

/// Two readings of the same bytes. Rows, logs and request bodies are text, so a run of four characters of
/// reported text inside them is a leak. A database file is binary, and there a run that short can be bytes
/// that only look like letters, so those are read at six or more.
fn capture(state: &std::path::Path, store: &Store, wire: &[String]) -> (String, String) {
    let rows = written_under(state, store);
    let text = rows
        .iter()
        .filter(|row| {
            let path = row.split(' ').next().unwrap_or_default();
            !(path.ends_with(".sqlite3") || path.ends_with("-wal") || path.ends_with("-shm"))
        })
        .chain(wire)
        .cloned()
        .collect::<Vec<String>>()
        .join("\n")
        .to_lowercase();
    let all = rows.concat().to_lowercase();
    (text, all)
}

/// Windows of four or more characters taken from one word of the reported text, lowercased. Words are runs of
/// letters, digits, hyphens and underscores; a window needs two letters from outside hex, because ids and
/// digests are made of hex and a signature of them would be a coin flip. No word of anyone's text is only hex.
fn grams(text: &str, shortest: usize) -> Vec<String> {
    let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    let mut out = Vec::new();
    for word in text
        .to_lowercase()
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    {
        for width in shortest..=word.len().min(12) {
            for start in 0..=word.len() - width {
                let gram = &word[start..start + width];
                if gram
                    .chars()
                    .filter(|c| c.is_ascii_alphabetic() && !hex(*c))
                    .count()
                    >= 2
                    && !out.contains(&gram.to_owned())
                {
                    out.push(gram.to_owned());
                }
            }
        }
    }
    out
}

/// Ids, digests and hashes only. A record's other strings are labels: lowercase, short, no spaces or slashes.
fn closed(value: &str) -> bool {
    let id = value.len() == 36
        && value.bytes().nth(8) == Some(b'-')
        && value.bytes().nth(13) == Some(b'-')
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-' || b == b'_');
    let digest = value.starts_with("sha256:")
        && value[7..].len() == 64
        && value[7..].bytes().all(|b| b.is_ascii_hexdigit());
    let label = value.len() <= 48
        && !value.is_empty()
        && value.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b':' | b'.')
        })
        && value.bytes().any(|b| b.is_ascii_lowercase());
    id || digest || label
}

fn every_string(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(list) => {
            for item in list {
                every_string(item, out);
            }
        }
        Value::Object(fields) => {
            for (key, item) in fields {
                out.push(key.clone());
                every_string(item, out);
            }
        }
        _ => {}
    }
}

/// M28 and M29: every row the daemon journals, every byte of the files it owns, and every body it posts, read
/// against the text it was handed. A word that the recorder writes with nothing switched on, or with other
/// text, is its own vocabulary; a word that only appears because this text came in came out of the text.
#[tokio::test]
async fn a_record_leaves_the_machine_and_its_words_do_not() {
    // The control: the same two reports with nothing switched on.
    let aside = Folder::new("record-off");
    let (plain, plain_all) = {
        let store = aside.open();
        let root = aside.home().join("code/appraisal");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("notes.rs");
        std::fs::write(&file, "fn notes() -> u32 { 0 }\n").unwrap();
        {
            let s = lock(&store);
            add_project(&s, &root);
            reports(&s, &root, &file, &prompt_text(), &patch_lines());
        }
        let made = capture(&aside.0.join("state"), &lock(&store), &[]);
        assert_eq!(records(&lock(&store)), 0, "the switch off made a record");
        assert!(
            !made.1.contains("feature.record"),
            "the control replay wrote a record with nothing switched on"
        );
        made
    };

    // The shape: the switch on, with text that shares nothing with the hostile run.
    let shape = Folder::new("record-shape");
    let (shaped, shaped_all) = {
        let store = shape.open();
        let root = shape.home().join("code/appraisal");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("notes.rs");
        std::fs::write(&file, "fn ribbon() -> u32 { 0 }\n").unwrap();
        {
            let s = lock(&store);
            add_project(&s, &root);
            s.set_meta(crate::features::SWITCH, Some("on")).unwrap();
            reports(&s, &root, &file, &shape_text(), &shape_lines());
            assert_eq!(
                records(&s),
                2,
                "one record for a prompt and one for a patch; health: {:?}; wrote: {:?}",
                health(&s),
                written_under(&shape.0.join("state"), &s)
                    .iter()
                    .map(|row| row.chars().take(120).collect::<String>())
                    .take(8)
                    .collect::<Vec<_>>()
            );
            let notes = health(&s);
            assert!(notes.is_empty(), "the shape run was refused: {notes:?}");
        }
        let made = capture(&shape.0.join("state"), &lock(&store), &[]);
        // The same proof runs on this text too: it is a report like any other.
        for gram in grams(&shape_text(), 4) {
            assert!(
                !made.0.contains(&gram),
                "a run of the second text is in what the recorder wrote: {gram}"
            );
        }
        for gram in grams(&shape_lines().join(" "), 6) {
            assert!(
                !made.1.contains(&gram),
                "a run of the second patch is in the files the recorder wrote: {gram}"
            );
        }
        made
    };

    let folder = Folder::new("record-trip");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let root = folder.home().join("code/appraisal");
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("notes.rs");
    std::fs::write(&file, "fn notes() -> u32 { 0 }\n").unwrap();
    {
        let s = lock(&store);
        add_project(&s, &root);
        s.set_meta(crate::features::SWITCH, Some("on")).unwrap();
        reports(&s, &root, &file, &prompt_text(), &patch_lines());
        assert_eq!(
            records(&s),
            2,
            "one record for a prompt and one for a patch"
        );
        let notes = health(&s);
        assert!(
            notes.is_empty(),
            "extraction was refused on the way in: {notes:?}"
        );
    };
    let ids = event_ids(&store);
    assert_eq!(drain_all(&store, &client().unwrap()).await, 0);
    stored_once(&server, &ids);

    // Every body the recorder posted is part of what it wrote.
    let bodies = server.book.lock().unwrap().bodies.clone();
    let (text, all) = capture(&folder.0.join("state"), &lock(&store), &bodies);
    let input = format!("{} {}", prompt_text(), patch_lines().join(" "));

    let input_all = format!("{} {}", prompt_text(), patch_lines().join(" ")).to_lowercase();
    for secret in HOSTILE {
        // Each canary is really in the text it is meant to catch, so the search below has something to do.
        assert!(
            input_all.contains(&secret.to_lowercase()),
            "{secret} is not in the report at all"
        );
        assert!(
            !all.contains(&secret.to_lowercase()),
            "{secret} is in what the recorder wrote or sent"
        );
    }
    assert!(
        grams(&input_all, 4).len() > 400,
        "the search had almost nothing to look for"
    );
    for (grams, blob) in [(grams(&input, 4), &text), (grams(&input, 6), &all)] {
        for gram in grams {
            if plain.contains(&gram)
                || shaped.contains(&gram)
                || plain_all.contains(&gram)
                || shaped_all.contains(&gram)
            {
                continue;
            }
            assert!(
                !blob.contains(&gram),
                "a run of the reported text is in what the recorder wrote: {gram} in {}",
                written_under(&folder.0.join("state"), &lock(&store))
                    .into_iter()
                    .chain(bodies.clone())
                    .filter(|row| row.to_lowercase().contains(&gram))
                    .map(|row| {
                        let raw = row.as_bytes();
                        let at = row.to_lowercase().find(&gram).unwrap_or(0);
                        String::from_utf8_lossy(
                            &raw[at.saturating_sub(90)..(at + 90).min(raw.len())],
                        )
                        .into_owned()
                    })
                    .collect::<Vec<String>>()
                    .join(" | ")
            );
        }
    }

    // What reached the server is a record the strict decode takes, holding only ids, digests and labels.
    let mut sent = 0;
    for body in &bodies {
        // Only the batch posts carry events; a pairing or preferences body has none of this to say.
        let Ok(batch) = serde_json::from_str::<Value>(body) else {
            continue;
        };
        for event in batch["events"].as_array().unwrap_or(&Vec::new()) {
            if event["event_type"] != json!("feature.record") {
                continue;
            }
            sent += 1;
            let decoded = tandem_events::Event::parse(event)
                .expect("a sent record survives the strict decode");
            assert!(matches!(
                decoded.payload,
                tandem_events::Payload::FeatureRecord(_)
            ));
            let mut words = Vec::new();
            every_string(&event["payload"], &mut words);
            for word in &words {
                assert!(
                    closed(word),
                    "a record holds {word}, which is no id, digest or closed label"
                );
            }
        }
    }
    assert_eq!(sent, 2, "both records should have reached the server");
}

/// Rounds until one settles nothing, returning how many events were settled and how many batches were posted.
async fn rounds(store: &Mutex<Store>, server: &Standin) -> (usize, usize) {
    let client = client().unwrap();
    let mut settled = 0;
    for _ in 0..10 {
        let sent = once(store, &client).await.unwrap();
        settled += sent.answered;
        if sent.answered == 0 {
            break;
        }
    }
    let batches = server
        .book
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter(|r| r.contains("/api/v1/events/batch"))
        .count();
    (settled, batches)
}

#[tokio::test]
async fn unreadable_local_rows_do_not_block_the_next_batch_or_count_as_sent() {
    let folder = Folder::new("local-hold");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let client = client().unwrap();
    let now = crate::now_ms();
    {
        let s = lock(&store);
        for _ in 0..BATCH {
            quiet(&s, now);
        }
        s.db.execute("UPDATE events SET body = '['", []).unwrap();
    }
    assert_eq!(drain(&store, &client).await.unwrap(), (0, None));
    assert!(lock(&store).meta("sent_ms").unwrap().is_none());
    assert!(server.book.lock().unwrap().stored.is_empty());
    {
        let s = lock(&store);
        s.db.execute("UPDATE events SET held_ms = 0", []).unwrap();
        quiet(&s, now);
    }
    assert_eq!(drain(&store, &client).await.unwrap(), (1, None));
    assert_eq!(server.book.lock().unwrap().stored.len(), 1);
    assert_eq!(waiting(&store), BATCH);
    let s = lock(&store);
    let saved: i64 = s.db.query_row(
        "SELECT count(*) FROM events WHERE sent=0 AND held_ms>0 AND rejected IS NULL AND body='['",
        [], |r| r.get(0)
    ).unwrap();
    assert_eq!(saved, BATCH);
    assert_eq!(crate::report::since(&s, now).unwrap().len(), 1);
    let widget = crate::widget::state(&s, now).unwrap();
    assert!(widget["problem"].as_str().unwrap().contains("local events"));
}

#[tokio::test]
async fn a_full_batch_held_by_the_server_does_not_block_later_events() {
    let folder = Folder::new("remote-hold");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    let client = client().unwrap();
    {
        let s = lock(&store);
        let project = add_project(&s, &folder.home().join("code/app"));
        for _ in 0..BATCH {
            focus(&s, &project, crate::now_ms());
        }
        quiet(&s, crate::now_ms());
    }
    let ids = event_ids(&store);
    server.book.lock().unwrap().unreadable = Some("focus.sample".into());
    assert_eq!(drain(&store, &client).await.unwrap(), (1, None));
    assert_eq!(waiting(&store), BATCH);
    stored_once(&server, &ids[BATCH as usize..]);
    server.book.lock().unwrap().unreadable = None;
    lock(&store)
        .db
        .execute("UPDATE events SET held_ms=0 WHERE sent=0", [])
        .unwrap();
    assert_eq!(
        drain(&store, &client).await.unwrap(),
        (BATCH as usize, None)
    );
    stored_once(&server, &ids);
}

#[tokio::test]
async fn events_an_older_server_cannot_read_are_held_visibly_and_sent_after_it_is_upgraded() {
    let folder = Folder::new("older-server");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    {
        let s = lock(&store);
        for i in 0..3 {
            quiet(&s, crate::now_ms() + i);
        }
        let project = add_project(&s, &folder.home().join("code/app"));
        for i in 0..2 {
            focus(&s, &project, crate::now_ms() + 10 + i);
        }
    }
    // The server knows every event type but focus samples, as if the recorder were newer than it.
    server.book.lock().unwrap().unreadable = Some("focus.sample".into());
    let (settled, batches) = rounds(&store, &server).await;
    assert_eq!(settled, 3);
    // Nothing was thrown away: the two it could not read are still here and say so, and the others arrived.
    let held: i64 = lock(&store)
        .db
        .query_row(
            "SELECT count(*) FROM events WHERE sent = 0 AND held_ms IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(held, 2);
    assert_eq!(waiting(&store), 2, "held events still count as waiting");
    let note = lock(&store).meta("problem").unwrap().unwrap();
    assert!(note.contains("older than this recorder"), "{note}");
    // A newer send must not hide the held events in the desktop app.
    lock(&store).set_meta("problem_ms", Some("1")).unwrap();
    let widget = || crate::widget::state(&lock(&store), crate::now_ms()).unwrap();
    assert_eq!(widget()["problem"], note);
    // They are not hammered at the server on every round.
    let (settled, again) = rounds(&store, &server).await;
    assert_eq!((settled, again), (0, batches));

    // The server is upgraded and the retry time passes: the held events go, exactly once.
    server.book.lock().unwrap().unreadable = None;
    lock(&store)
        .db
        .execute(
            "UPDATE events SET held_ms = held_ms - ?1",
            [HOLD_RETRY_MS + 1],
        )
        .unwrap();
    let (settled, _) = rounds(&store, &server).await;
    assert_eq!(settled, 2);
    assert_eq!(waiting(&store), 0);
    assert!(widget()["problem"].is_null());
    stored_once(&server, &event_ids(&store));
}

#[tokio::test]
async fn an_event_held_past_the_limit_is_settled_as_rejected() {
    let folder = Folder::new("held-too-long");
    let server = Standin::start();
    let store = folder.open();
    paired(&store, &server.url);
    quiet(&lock(&store), crate::now_ms() - HOLD_LIMIT_MS - 1_000);
    server.book.lock().unwrap().unreadable = Some("presence.change".into());
    rounds(&store, &server).await;
    assert_eq!(waiting(&store), 0);
    let reason: String = lock(&store)
        .db
        .query_row("SELECT rejected FROM events", [], |r| r.get(0))
        .unwrap();
    assert!(reason.contains("payload does not match"), "{reason}");
}

#[test]
fn claude_status_keeps_only_unexpired_usage_counters() {
    let input = json!({"transcript_path":"private","rate_limits":{
        "five_hour":{"used_percentage":18.6,"resets_at":120,"other":"private"},
        "seven_day":{"used_percentage":100,"resets_at":90}
    }});
    assert_eq!(
        claude_windows(&input, 100),
        vec![json!({"minutes":300,"used_percent":19,"resets_at":120})]
    );
}

#[test]
fn enrolling_another_account_cannot_adopt_queued_or_held_work_silently() {
    let dir = Folder::new("accounts");
    let journal = dir.open();
    let store = lock(&journal);
    let url = "https://example.org";
    preview(&store, url, None).unwrap();
    quiet(&store, 1000);
    assert!(preview(&store, url, None).is_err());
    preview(&store, url, Some(History::Send)).unwrap();
    partition(&store, Some(History::Send)).unwrap();
    assert_eq!(unsent(&store).unwrap().len(), 1);
    partition(&store, Some(History::KeepLocal)).unwrap();
    quiet(&store, 2000);
    partition(&store, Some(History::Send)).unwrap();
    assert_eq!(unsent(&store).unwrap().len(), 1);
    assert_eq!(unsent(&store).unwrap()[0].seq, 2);
    crate::pause::pause(&store, 3000, None).unwrap();
    quiet(&store, 4000);
    assert!(preview(&store, url, Some(History::Send)).is_err());
}

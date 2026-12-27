// SPDX-License-Identifier: AGPL-3.0-only
//! The browser's native messaging host, `surf.fazin.tandem`. A browser starts `tandem` with an extension's origin
//! (Chrome) or its manifest path and ID (Firefox), and talks over stdio: each message is a 4-byte native-endian
//! length and UTF-8 JSON. Only framed replies reach stdout.
//!
//! The extension sends no URLs, titles or hostnames. A preview request carries only the localhost port, and the
//! port is mapped to a project here, never trusted from the extension.

use crate::attribution::{self, Cache, Found};
use crate::idle::Reading;
use crate::store::{Draft, Project, Store};
use crate::{atomically, now_ms};
use anyhow::Result;
use serde_json::{Map, Value, json};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tandem_events::Actor;

pub const CHROME_ID: &str = "mckigbklgahfapgccbfcojpppngappjd";
pub const FIREFOX_ID: &str = "tandem@fazin.surf";
/// The largest request accepted. A real request is a few dozen bytes.
pub const MAX_REQUEST: usize = 4096;
/// Longest time since a tab's input that the request may report. Anything older is idle, and stays idle.
const MAX_AGE_MS: u64 = 86_400_000;
/// The slice a tab reports: the time it was focused, at most this long.
const SLICE_MS: std::ops::RangeInclusive<u64> = 1_000..=15_000;
/// Allowance between the tab's clock and the desktop's idle reading.
const GRACE_MS: i64 = 2_000;

/// Whether the browser started this process as the host for one of our extensions.
pub fn invoked(args: &[OsString]) -> bool {
    let Some(args) = args
        .iter()
        .skip(1)
        .map(|a| a.to_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()
    else {
        return false;
    };
    match args.as_slice() {
        [origin] => chrome_origin(origin),
        // Windows adds the browser's window handle.
        [origin, parent] if parent.starts_with("--parent-window=") => chrome_origin(origin),
        [manifest, id] => id == FIREFOX_ID && manifest.ends_with(".json"),
        _ => false,
    }
}

fn chrome_origin(origin: &str) -> bool {
    origin
        .strip_prefix("chrome-extension://")
        .is_some_and(|rest| rest.trim_end_matches('/') == CHROME_ID)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Source {
    /// A localhost preview on this port.
    Preview(u16),
    Docs,
    AiChat,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Recovery(crate::recovery::Probe),
    Status,
    Activity {
        source: Source,
        ms: u32,
        age_ms: u64,
        end_ms: Option<i64>,
    },
}

/// A request in the contract's shape, or nothing. Unknown fields, other versions and out-of-range values are refused.
pub fn parse(bytes: &[u8]) -> Option<Request> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let mut value = value;
    let object = value.as_object_mut()?;
    if object.get("v")?.as_u64()? != 1 {
        return None;
    }
    match object.get("type")?.as_str()? {
        "recovery" => crate::recovery::Probe::parse(bytes).map(Request::Recovery),
        "status" => exactly(object, &["v", "type"]).then_some(Request::Status),
        "activity" => {
            // Old companions supply no endpoint. Never silently shift a
            // timestamped slice to arrival time when the host is delayed.
            let end_ms = match object.remove("end_ms") {
                Some(v) => Some(v.as_i64().filter(|n| *n >= 15_000)?),
                None => None,
            };
            let ms = object
                .get("ms")?
                .as_u64()
                .filter(|m| SLICE_MS.contains(m))? as u32;
            let age_ms = object
                .get("interaction_age_ms")?
                .as_u64()
                .filter(|a| *a <= MAX_AGE_MS)?;
            let source = match object.get("kind")?.as_str()? {
                "preview" => {
                    if !exactly(
                        object,
                        &["v", "type", "kind", "port", "ms", "interaction_age_ms"],
                    ) {
                        return None;
                    }
                    let port = object
                        .get("port")?
                        .as_u64()
                        .filter(|p| (1..=65535).contains(p))?;
                    Source::Preview(port as u16)
                }
                "research" => {
                    if !exactly(
                        object,
                        &["v", "type", "kind", "category", "ms", "interaction_age_ms"],
                    ) {
                        return None;
                    }
                    match object.get("category")?.as_str()? {
                        "docs" => Source::Docs,
                        "ai_chat" => Source::AiChat,
                        _ => return None,
                    }
                }
                _ => return None,
            };
            Some(Request::Activity {
                source,
                ms,
                age_ms,
                end_ms,
            })
        }
        _ => None,
    }
}

fn exactly(object: &Map<String, Value>, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|k| object.contains_key(*k))
}

/// What the host answers. `Skipped` names why nothing was recorded.
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Binding(String),
    Status {
        paired: bool,
        paused: bool,
    },
    Recorded,
    Skipped(&'static str),
    /// The journal couldn't be read, so an activity is skipped as unsupported here.
    Unavailable,
    /// The journal couldn't be read, so the status is unknown.
    StatusUnavailable,
    Refused,
}

impl Reply {
    pub fn json(&self) -> Value {
        match self {
            Reply::Binding(token) => json!({"v":1,"ok":true,"binding":token}),
            Reply::Status { paired, paused } => {
                json!({ "v": 1, "ok": true, "paired": paired, "paused": paused })
            }
            Reply::Recorded => json!({ "v": 1, "ok": true, "recorded": true, "reason": null }),
            Reply::Skipped(reason) => {
                json!({ "v": 1, "ok": true, "recorded": false, "reason": reason })
            }
            Reply::Unavailable => {
                json!({ "v": 1, "ok": true, "recorded": false, "reason": "unsupported" })
            }
            Reply::StatusUnavailable => json!({ "v": 1, "ok": false, "reason": "unsupported" }),
            Reply::Refused => json!({ "v": 1, "ok": false, "reason": "bad_request" }),
        }
    }
}

/// Answers one request. `reading` is the desktop's input reading, from the running daemon, if any.
pub fn respond(
    store: &Store,
    cache: &mut Cache,
    request: &Request,
    reading: Option<Reading>,
    now: i64,
) -> Result<Reply> {
    match request {
        Request::Recovery(p) => p.record(store, reading, now),
        Request::Status => Ok(Reply::Status {
            paired: store.meta("server")?.is_some(),
            paused: store.paused()?,
        }),
        Request::Activity {
            source,
            ms,
            age_ms,
            end_ms,
        } => {
            let end = end_ms.unwrap_or(now);
            if end > now || now - end > GRACE_MS {
                return Ok(Reply::Skipped("idle"));
            }
            // A fixed slice endpoint is an idempotency key. Claim it inside
            // the same transaction as the append, before resolving location.
            let receipt = end_ms
                .map(|_| store.key("browser-slice", &format!("{end}:{source:?}:{ms}:{age_ms}")));
            if let Some(id) = &receipt
                && let Some(prior) = store.db.query_row(
                    "SELECT (SELECT fingerprint FROM receipts WHERE id=?1)",
                    [id],
                    |r| r.get::<_, Option<String>>(0),
                )?
            {
                return Ok(if prior == "paused" {
                    Reply::Skipped("paused")
                } else {
                    Reply::Recorded
                });
            }
            let reading = reading.and_then(|mut r| {
                r.idle_ms = r.idle_ms.checked_sub(now - end)?;
                (r.idle_ms >= 0).then_some(r)
            });
            let reply = activity(store, cache, *source, *ms, *age_ms, reading, end)?;
            if let Some(id) = receipt
                && matches!(reply, Reply::Recorded | Reply::Skipped("paused"))
            {
                store.db.execute(
                    "INSERT INTO receipts VALUES(?1,?2,?3)",
                    rusqlite::params![
                        id,
                        if matches!(reply, Reply::Recorded) {
                            "recorded"
                        } else {
                            "paused"
                        },
                        now
                    ],
                )?;
            }
            Ok(reply)
        }
    }
}

fn activity(
    store: &Store,
    cache: &mut Cache,
    source: Source,
    ms: u32,
    age_ms: u64,
    reading: Option<Reading>,
    now: i64,
) -> Result<Reply> {
    // Only real input counts: the tab must have seen input during this slice, and so must the desktop.
    let Some(reading) = reading.filter(|r| r.proves_input) else {
        return Ok(Reply::Skipped("unsupported"));
    };
    let tab_input = age_ms <= u64::from(ms);
    let desktop_input = reading.idle_ms <= i64::from(ms) + GRACE_MS;
    if !(tab_input && desktop_input) {
        return Ok(Reply::Skipped("idle"));
    }
    let project = match source {
        Source::Preview(port) => match attribution::preview(store, cache, port) {
            Found::Project(project) => project,
            Found::Nothing => return Ok(Reply::Skipped("no_project")),
            Found::Unsupported => return Ok(Reply::Skipped("unsupported")),
        },
        Source::Docs | Source::AiChat => match attribution::research(store, now) {
            Found::Project(project) => project,
            _ => return Ok(Reply::Skipped("no_project")),
        },
    };
    record(store, source, &project, ms, now)?;
    // While paused the journal holds the activity apart, and the extension still shows the pause.
    if store.paused()? {
        return Ok(Reply::Skipped("paused"));
    }
    Ok(Reply::Recorded)
}

/// One slice of focused, input-backed time, as a measured span that starts when the slice did. It has no task, so
/// it can't count toward delegated work.
fn record(store: &Store, source: Source, project: &Project, ms: u32, now: i64) -> Result<()> {
    let (surface, activity) = match source {
        Source::Preview(_) => ("preview", "test"),
        Source::Docs => ("research", "read"),
        Source::AiChat => ("ai_chat", "read"),
    };
    let mut draft = Draft::new(
        "browser",
        "human.activity.span",
        Actor::Human,
        now - i64::from(ms),
    );
    draft.duration = Some(u64::from(ms));
    draft.project = Some(&project.id);
    draft.payload = json!({ "surface": surface, "activity": activity });
    store.append(draft)
}

/// Reads one message. A message longer than the cap is refused without being read, so nothing after it can be
/// trusted to be framed.
enum Frame {
    Message(Vec<u8>),
    TooLarge,
    Closed,
}

fn read_frame(input: &mut impl Read) -> Frame {
    let mut length = [0u8; 4];
    if input.read_exact(&mut length).is_err() {
        return Frame::Closed;
    }
    let length = u32::from_ne_bytes(length) as usize;
    if length > MAX_REQUEST {
        return Frame::TooLarge;
    }
    let mut body = vec![0u8; length];
    match input.read_exact(&mut body) {
        Ok(()) => Frame::Message(body),
        Err(_) => Frame::Closed,
    }
}

fn write_frame(output: &mut impl Write, value: &Value) -> std::io::Result<()> {
    let body = value.to_string();
    output.write_all(&(body.len() as u32).to_ne_bytes())?;
    output.write_all(body.as_bytes())?;
    output.flush()
}

/// Serves one browser connection until the browser closes it. Nothing but framed replies is written to stdout.
pub fn serve() -> ExitCode {
    // A panic must not print anything into the stream the browser reads.
    std::panic::set_hook(Box::new(|_| {}));
    let home = std::env::home_dir();
    let state = std::env::var_os("TANDEM_STATE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.as_deref().map(|h| crate::data_folder(h).join("state")));
    let (Some(home), Some(state)) = (home, state) else {
        return ExitCode::FAILURE;
    };
    let mut cache = Cache::default();
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let (mut input, mut output) = (stdin.lock(), stdout.lock());
    loop {
        let (reply, last) = match read_frame(&mut input) {
            Frame::Closed => break,
            Frame::TooLarge => (Reply::Refused, true),
            Frame::Message(bytes) => (answer(&bytes, &state, &home, &mut cache), false),
        };
        if write_frame(&mut output, &reply.json()).is_err() || last {
            break;
        }
    }
    ExitCode::SUCCESS
}

fn answer(bytes: &[u8], state: &Path, home: &Path, cache: &mut Cache) -> Reply {
    let Some(request) = parse(bytes) else {
        return Reply::Refused;
    };
    let store = match Store::open(state, home) {
        Ok(store) => store,
        Err(_) => return unavailable(&request),
    };
    let reading = match request {
        Request::Activity { .. } | Request::Recovery(_) => crate::daemon_reading(&store, false),
        Request::Status => None,
    };
    let now = now_ms();
    atomically(&store, || respond(&store, cache, &request, reading, now))
        .unwrap_or_else(|_| unavailable(&request))
}

fn unavailable(request: &Request) -> Reply {
    match request {
        Request::Status => Reply::StatusUnavailable,
        Request::Activity { .. } | Request::Recovery(_) => Reply::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::DAY_MS;
    use tandem_engine::{Policy, compute};
    use tandem_events::Event;
    use uuid::Uuid;

    const NOW: i64 = 1_795_903_200_000;
    const SECOND: i64 = 1_000;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_our_two_extensions_start_the_host() {
        let chrome = format!("chrome-extension://{CHROME_ID}/");
        assert!(invoked(&os(&["tandem", &chrome])));
        assert!(invoked(&os(&["tandem", &chrome, "--parent-window=65540"])));
        assert!(invoked(&os(&[
            "tandem",
            "/home/a/.mozilla/native-messaging-hosts/surf.fazin.tandem.json",
            FIREFOX_ID
        ])));
        // Another extension ID, a sub-path, or a different scheme is someone else.
        assert!(!invoked(&os(&[
            "tandem",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/"
        ])));
        assert!(!invoked(&os(&[
            "tandem",
            &format!("chrome-extension://{CHROME_ID}/x")
        ])));
        assert!(!invoked(&os(&["tandem", &format!("https://{CHROME_ID}/")])));
        assert!(!invoked(&os(&[
            "tandem",
            "/tmp/m.json",
            "someone@else.org"
        ])));
        assert!(!invoked(&os(&["tandem", "/tmp/m.txt", FIREFOX_ID])));
        // Ordinary commands are never mistaken for a browser.
        assert!(!invoked(&os(&["tandem", "status"])));
        assert!(!invoked(&os(&["tandem", "hook", "claude"])));
        assert!(!invoked(&os(&["tandem"])));
    }

    fn request_bytes(kind: &str, extra: Value) -> Vec<u8> {
        let mut value = json!({"v": 1, "type": "activity", "kind": kind, "ms": 15000, "interaction_age_ms": 4200});
        for (k, v) in extra.as_object().unwrap() {
            value[k] = v.clone();
        }
        value.to_string().into_bytes()
    }

    #[test]
    fn delayed_browser_slice_cannot_move_to_a_later_project() {
        let j = Journal::new();
        let req = parse(&request_bytes(
            "research",
            json!({"category":"docs","end_ms":100_000}),
        ))
        .unwrap();
        assert_eq!(
            respond(&j.store, &mut Cache::default(), &req, None, 110_000).unwrap(),
            Reply::Skipped("idle")
        );
    }
    #[test]
    fn the_contract_is_accepted_exactly() {
        assert_eq!(parse(br#"{"v":1,"type":"status"}"#), Some(Request::Status));
        assert_eq!(
            parse(&request_bytes("preview", json!({"port": 5173}))),
            Some(Request::Activity {
                source: Source::Preview(5173),
                ms: 15000,
                end_ms: None,
                age_ms: 4200
            })
        );
        assert_eq!(
            parse(&request_bytes("research", json!({"category": "docs"}))),
            Some(Request::Activity {
                source: Source::Docs,
                ms: 15000,
                end_ms: None,
                age_ms: 4200
            })
        );
        assert_eq!(
            parse(&request_bytes("research", json!({"category": "ai_chat"}))),
            Some(Request::Activity {
                source: Source::AiChat,
                ms: 15000,
                end_ms: None,
                age_ms: 4200
            })
        );
    }

    #[test]
    fn junk_unknown_fields_wrong_versions_and_bad_values_are_refused() {
        let refused: Vec<Vec<u8>> = vec![
            b"".to_vec(),
            b"{not json".to_vec(),
            b"[1,2,3]".to_vec(),
            br#"{"v":2,"type":"status"}"#.to_vec(),
            br#"{"type":"status"}"#.to_vec(),
            br#"{"v":"1","type":"status"}"#.to_vec(),
            br#"{"v":1,"type":"status","url":"https://x"}"#.to_vec(),
            br#"{"v":1,"type":"tab"}"#.to_vec(),
            request_bytes("preview", json!({"port": 5173, "title": "a page"})),
            request_bytes("preview", json!({"port": 5173, "category": "docs"})),
            request_bytes("preview", json!({"port": 0})),
            request_bytes("preview", json!({"port": 65536})),
            request_bytes("preview", json!({"port": 5173.5})),
            request_bytes("preview", json!({"port": "5173"})),
            request_bytes("preview", json!({"port": null})),
            request_bytes("research", json!({"category": "docs", "port": 5173})),
            request_bytes("research", json!({"category": "news"})),
            request_bytes("research", json!({"category": "https://example.org"})),
            request_bytes("video", json!({})),
            request_bytes("preview", json!({"port": 5173, "ms": 999})),
            request_bytes("preview", json!({"port": 5173, "ms": 15001})),
            request_bytes("preview", json!({"port": 5173, "ms": 2.5})),
            request_bytes("preview", json!({"port": 5173, "ms": -1})),
            request_bytes("preview", json!({"port": 5173, "interaction_age_ms": -1})),
            request_bytes(
                "preview",
                json!({"port": 5173, "interaction_age_ms": 86_400_001}),
            ),
        ];
        for bytes in refused {
            assert_eq!(parse(&bytes), None, "{}", String::from_utf8_lossy(&bytes));
        }
        // Missing required fields.
        assert_eq!(
            parse(br#"{"v":1,"type":"activity","kind":"preview","port":5173,"ms":15000}"#),
            None
        );
    }

    /// The framing rules, on bytes the way a browser sends them.
    #[test]
    fn frames_are_read_by_length_and_oversized_or_cut_ones_are_refused() {
        let body = br#"{"v":1,"type":"status"}"#;
        let mut framed = (body.len() as u32).to_ne_bytes().to_vec();
        framed.extend_from_slice(body);
        match read_frame(&mut framed.as_slice()) {
            Frame::Message(bytes) => assert_eq!(bytes, body),
            _ => panic!("a whole frame is a message"),
        }
        let huge = ((MAX_REQUEST + 1) as u32).to_ne_bytes();
        assert!(matches!(read_frame(&mut huge.as_slice()), Frame::TooLarge));
        // A declared length the stream never delivers is a closed connection, not a message.
        let mut cut = 40u32.to_ne_bytes().to_vec();
        cut.extend_from_slice(b"{\"v\":1");
        assert!(matches!(read_frame(&mut cut.as_slice()), Frame::Closed));
        // A header cut short is closed too.
        assert!(matches!(read_frame(&mut &[1u8, 0][..]), Frame::Closed));
        assert!(matches!(read_frame(&mut &[0u8; 0][..]), Frame::Closed));
        // Replies have the same framing.
        let mut out = Vec::new();
        write_frame(&mut out, &Reply::Recorded.json()).unwrap();
        let length = u32::from_ne_bytes(out[..4].try_into().unwrap()) as usize;
        assert_eq!(length, out.len() - 4);
        assert_eq!(
            serde_json::from_slice::<Value>(&out[4..]).unwrap(),
            json!({"v": 1, "ok": true, "recorded": true, "reason": null})
        );
    }

    #[test]
    fn replies_have_the_contract_shape() {
        assert_eq!(
            Reply::Status {
                paired: true,
                paused: false
            }
            .json(),
            json!({"v": 1, "ok": true, "paired": true, "paused": false})
        );
        assert_eq!(
            Reply::Skipped("no_project").json(),
            json!({"v": 1, "ok": true, "recorded": false, "reason": "no_project"})
        );
        assert_eq!(
            Reply::Refused.json(),
            json!({"v": 1, "ok": false, "reason": "bad_request"})
        );
        assert_eq!(
            Reply::StatusUnavailable.json(),
            json!({"v": 1, "ok": false, "reason": "unsupported"})
        );
    }

    /// A journal in a throwaway home, with one git project that the person types in.
    struct Journal {
        folder: PathBuf,
        store: Store,
        app: Project,
    }

    impl Journal {
        fn new() -> Self {
            let folder =
                std::env::temp_dir().join(format!("tandem-native-{}", Uuid::new_v4().simple()));
            let home = folder.join("home");
            std::fs::create_dir_all(home.join("app/.git")).unwrap();
            let store = Store::open(&folder.join("state"), &home).unwrap();
            let app = store
                .add_project(&home.join("app").canonicalize().unwrap())
                .unwrap();
            Journal { folder, store, app }
        }

        fn typed(&self, at: i64) {
            let mut draft = Draft::new("vscode", "human.activity.span", Actor::Human, at);
            draft.duration = Some(1_000);
            draft.project = Some(&self.app.id);
            draft.payload = json!({ "surface": "editor", "activity": "edit" });
            self.store.append(draft).unwrap();
        }

        /// The engine's view of this journal under the strict policy: credited spans with their reasons.
        fn credited(&self) -> Vec<(i64, i64, String)> {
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
            let ledger = compute(&events, &Policy::strict(), NOW + DAY_MS);
            ledger
                .spans
                .iter()
                .map(|s| (s.span.start, s.span.end, s.reason.code().to_owned()))
                .collect()
        }

        fn seconds(&self) -> i64 {
            self.credited().iter().map(|(s, e, _)| e - s).sum::<i64>() / SECOND
        }
    }

    impl Drop for Journal {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    fn live(age: u64, ms: u32) -> (u64, u32, Option<Reading>) {
        (
            age,
            ms,
            Some(Reading {
                idle_ms: 1_000,
                proves_input: true,
                lately: None,
            }),
        )
    }

    fn ask(
        journal: &Journal,
        source: Source,
        at: i64,
        (age, ms, reading): (u64, u32, Option<Reading>),
    ) -> Reply {
        respond(
            &journal.store,
            &mut Cache::default(),
            &Request::Activity {
                source,
                ms,
                age_ms: age,
                end_ms: None,
            },
            reading,
            at,
        )
        .unwrap()
    }

    #[test]
    fn a_lost_browser_ack_cannot_append_a_second_event() {
        let journal = Journal::new();
        journal.typed(NOW - 60 * SECOND);
        let (age_ms, ms, reading) = live(2000, 15000);
        let request = Request::Activity {
            source: Source::Docs,
            ms,
            age_ms,
            end_ms: Some(NOW),
        };
        for at in [NOW, NOW + 150] {
            let reply = atomically(&journal.store, || {
                respond(&journal.store, &mut Cache::default(), &request, reading, at)
            })
            .unwrap();
            assert_eq!(reply, Reply::Recorded);
        }
        assert_eq!(
            journal
                .store
                .db
                .query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn a_research_tab_earns_only_beside_your_own_typing_and_never_a_task() {
        // Research alone, with no project activity nearby: nothing is recorded, so nothing is credited.
        let alone = Journal::new();
        assert_eq!(
            ask(&alone, Source::Docs, NOW, live(2_000, 15_000)),
            Reply::Skipped("no_project")
        );
        assert_eq!(alone.seconds(), 0);

        // With you typing in the project a minute before the slice, the slice is credited to that project as research.
        // The engine also bridges the 44 s between your typing and the slice, as it does for two typed moments.
        let beside = Journal::new();
        beside.typed(NOW - 60 * SECOND);
        assert_eq!(
            ask(&beside, Source::Docs, NOW, live(2_000, 15_000)),
            Reply::Recorded
        );
        let credited = beside.credited();
        assert!(
            credited.contains(&(NOW - 15 * SECOND, NOW, "RESEARCH_LINKED".into())),
            "{credited:?}"
        );
        assert_eq!(beside.seconds(), 60, "{credited:?}");
        // Recorded with no task, so it can never qualify delegated work.
        let tasked: i64 = beside
            .store
            .db
            .query_row(
                "SELECT count(*) FROM events WHERE body LIKE '%root_task_id%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tasked, 0);
    }
}

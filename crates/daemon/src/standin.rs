// SPDX-License-Identifier: AGPL-3.0-only
//! A stand-in for the Tandem server, for tests. It answers as the server does (PRD §14.3), keeps a count of what it
//! stored by event ID, and can be told to fail its next requests.

use base64::Engine as _;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// The connection drops before anything is answered. Nothing is stored.
    Down,
    /// The batch is stored, then the connection drops, so the answer is lost.
    LostAnswer,
    /// A refusal with this status, and an optional `Retry-After` header. Nothing is stored.
    Status(u16, Option<&'static str>),
    /// A 202 whose body isn't an answer. The batch is stored.
    Garbage,
    /// A 202 that answers only the first `n` events. All of them are stored.
    Partial(usize),
}

#[derive(Clone, Debug)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub repo_url: String,
}

#[derive(Default)]
pub struct Book {
    /// What the next requests get, in order. A request with no fault left succeeds.
    pub faults: VecDeque<Fault>,
    /// How many times each event ID was stored. Exactly once is the goal.
    pub stored: HashMap<String, u32>,
    /// The project each accepted event named, in acceptance order.
    pub accepted_projects: Vec<Option<String>>,
    /// The server's projects.
    pub projects: Vec<Project>,
    /// Project creations, as sent.
    pub created: Vec<Value>,
    /// Every request as "METHOD path".
    pub requests: Vec<String>,
    /// Every request body, in order. What left the machine, byte for byte, is what a privacy test reads.
    pub bodies: Vec<String>,
    /// Status answered to repository link changes. 200 when set.
    pub link_status: u16,
    /// A batch containing this event ID is refused as a whole, as a malformed batch would be.
    pub refuse: Option<String>,
    /// Events whose type this server does not know yet, as an older server says of a newer recorder's events.
    pub unreadable: Option<String>,
    /// Pairing codes not yet used, with the challenge a browser code needs. A typed code has none.
    pub codes: HashMap<String, Option<String>>,
    /// The challenge of each browser code exchanged, in order.
    pub redeemed: Vec<String>,
}

pub struct Standin {
    pub url: String,
    pub book: Arc<Mutex<Book>>,
}

impl Standin {
    pub fn start() -> Standin {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let book = Arc::new(Mutex::new(Book {
            link_status: 200,
            ..Default::default()
        }));
        let shared = book.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                handle(stream, &shared);
            }
        });
        Standin { url, book }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        if header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().ok()?;
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some((method, path, String::from_utf8_lossy(&body).into_owned()))
}

fn respond(stream: &mut TcpStream, status: u16, retry_after: Option<&str>, body: &str) {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let extra = retry_after
        .map(|s| format!("Retry-After: {s}\r\n"))
        .unwrap_or_default();
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n{extra}\r\n",
        body.len()
    );
    let _ = stream.write_all(format!("{head}{body}").as_bytes());
}

fn handle(mut stream: TcpStream, book: &Mutex<Book>) {
    let Some((method, path, body)) = read_request(&mut stream) else {
        return;
    };
    let mut book = book.lock().unwrap();
    book.requests.push(format!("{method} {path}"));
    book.bodies.push(body.clone());
    // Faults are for event batches only, so a project lookup can't use up one meant for a batch.
    let fault = if path == "/api/v1/events/batch" {
        book.faults.pop_front()
    } else {
        None
    };
    let project_path = path.strip_prefix("/api/v1/projects");
    let (status, retry, text) = match (method.as_str(), path.as_str(), fault) {
        (_, _, Some(Fault::Down)) => return,
        (_, _, Some(Fault::Status(code, after))) => {
            (code, after, "{\"detail\":\"injected\"}".into())
        }
        ("POST", "/api/v1/events/batch", fault) => {
            if book.refuse.as_deref().is_some_and(|id| body.contains(id)) {
                (400, None, "{\"detail\":\"malformed batch\"}".into())
            } else {
                let parsed: Value = serde_json::from_str(&body).unwrap_or_default();
                let mut results = Vec::new();
                for (index, event) in parsed["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    results.push(judge(&mut book, index, event));
                }
                match fault {
                    Some(Fault::LostAnswer) => return,
                    Some(Fault::Garbage) => (202, None, "<html>not an answer</html>".into()),
                    Some(Fault::Partial(n)) => {
                        results.truncate(n);
                        (202, None, json!({ "results": results }).to_string())
                    }
                    _ => (202, None, json!({ "results": results }).to_string()),
                }
            }
        }
        ("POST", "/api/v1/devices/browser-codes", _) => {
            let asked: Value = serde_json::from_str(&body).unwrap_or_default();
            let code = format!("tdp_{}", uuid::Uuid::new_v4().simple());
            let challenge = asked["challenge"].as_str().map(str::to_owned);
            book.codes.insert(code.clone(), challenge);
            (
                201,
                None,
                json!({ "code": code, "expires_in_seconds": 120 }).to_string(),
            )
        }
        ("POST", "/api/v1/devices/register", _) => register(&mut book, &body),
        ("GET", "/api/v1/projects", _) => {
            let list: Vec<Value> = book.projects.iter().map(project_json).collect();
            (200, None, Value::Array(list).to_string())
        }
        ("POST", "/api/v1/projects", _) => {
            let new: Value = serde_json::from_str(&body).unwrap_or_default();
            let created = Project {
                id: uuid::Uuid::new_v4().to_string(),
                name: new["name"].as_str().unwrap_or_default().to_owned(),
                repo_url: new["repo_url"].as_str().unwrap_or_default().to_owned(),
            };
            let answer = project_json(&created).to_string();
            book.projects.push(created);
            book.created.push(new);
            (201, None, answer)
        }
        ("PUT", _, _) if project_path.is_some_and(|p| p.ends_with("/repo")) => {
            let id = project_path
                .unwrap()
                .trim_start_matches('/')
                .trim_end_matches("/repo")
                .to_owned();
            let link: Value = serde_json::from_str(&body).unwrap_or_default();
            let status = book.link_status;
            if status == 200 {
                if let Some(project) = book.projects.iter_mut().find(|p| p.id == id) {
                    project.repo_url = link["repo_url"].as_str().unwrap_or_default().to_owned();
                }
            }
            (status, None, "{}".into())
        }
        _ => (404, None, "{\"detail\":\"no such route\"}".into()),
    };
    respond(&mut stream, status, retry, &text);
}

/// Exchanges a code as the server does: once, a browser code only with the verifier of its challenge, and a typed
/// code only without a verifier.
fn register(book: &mut Book, body: &str) -> (u16, Option<&'static str>, String) {
    let asked: Value = serde_json::from_str(body).unwrap_or_default();
    let code = asked["code"].as_str().unwrap_or_default().trim().to_owned();
    let verifier = asked["code_verifier"].as_str().map(str::to_owned);
    let refused = |status, detail: &str| (status, None, json!({ "detail": detail }).to_string());
    let wrong = "That pairing code is wrong, used or expired.";
    let Some(challenge) = book.codes.remove(&code) else {
        return refused(401, wrong);
    };
    match challenge {
        None if verifier.is_some() => {
            book.codes.insert(code, None);
            return refused(
                400,
                "This code was made for typing in, so it takes no code_verifier.",
            );
        }
        None => {}
        Some(challenge) => {
            let proof = verifier.map(|v| {
                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(v))
            });
            if proof.as_deref() != Some(challenge.as_str()) {
                return refused(401, wrong);
            }
            book.redeemed.push(challenge);
        }
    }
    let answer = json!({
        "device_id": uuid::Uuid::new_v4(),
        "token": format!("tdd_{}", uuid::Uuid::new_v4().simple()),
    });
    (201, None, answer.to_string())
}

fn project_json(project: &Project) -> Value {
    json!({
        "id": project.id,
        "name": project.name,
        "repo_url": project.repo_url,
        "public": false,
        "archived": false,
    })
}

/// Answers for one event the way the server does.
fn judge(book: &mut Book, index: usize, event: &Value) -> Value {
    let id = event["event_id"].as_str().unwrap_or_default().to_owned();
    let project = event["project_id"].as_str().map(str::to_owned);
    if let Some(project) = &project {
        if !book.projects.iter().any(|p| &p.id == project) {
            return json!({ "index": index, "status": "rejected", "reason": "unknown project" });
        }
    }
    if book
        .unreadable
        .as_deref()
        .is_some_and(|kind| event["event_type"] == kind)
    {
        return json!({ "index": index, "status": "rejected", "reason": "payload does not match the event type" });
    }
    if book.stored.contains_key(&id) {
        return json!({ "index": index, "status": "duplicate" });
    }
    book.stored.insert(id, 1);
    book.accepted_projects.push(project);
    json!({ "index": index, "status": "accepted" })
}

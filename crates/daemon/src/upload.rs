// SPDX-License-Identifier: AGPL-3.0-only
//! Pairing and upload (PRD §14.3). An event is marked sent only after the server answers for it, and the server
//! counts a repeated one once.

use crate::store::Store;
use anyhow::{Context, Result, bail};
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use uuid::Uuid;

const BATCH: i64 = 200;

#[derive(Debug, PartialEq)]
pub enum Sent {
    /// Nothing to send, or not paired.
    Idle,
    /// This many events were answered for.
    Events(usize),
    /// The server asked to wait.
    Wait(Duration),
}

#[derive(Clone)]
struct Server {
    url: String,
    token: String,
    device: Uuid,
}

pub fn lock(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    // A panic while holding the journal leaves SQLite consistent, so carry on.
    store
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn client() -> Result<Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(Client::builder()
        .user_agent(concat!("tandem-recorder/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

/// The server's origin. Plain http is only for a server on this computer.
pub fn origin(raw: &str) -> Result<String> {
    let url = url::Url::parse(raw.trim()).context("that isn't a server address")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || url.scheme() == "http" && local) {
        bail!("use an https server address");
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("leave sign-in details out of the server address");
    }
    Ok(url.origin().ascii_serialization())
}

fn json_body(request: RequestBuilder, body: &Value) -> RequestBuilder {
    request
        .header("content-type", "application/json")
        .body(body.to_string())
}

async fn problem(response: reqwest::Response) -> anyhow::Error {
    let status = response.status();
    let detail = response
        .text()
        .await
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["detail"].as_str().map(str::to_owned));
    match detail {
        Some(detail) => anyhow::anyhow!("{detail} ({status})"),
        None => anyhow::anyhow!("the server answered {status}"),
    }
}

async fn read_json<T: serde::de::DeserializeOwned>(response: reqwest::Response) -> Result<T> {
    Ok(serde_json::from_slice(&response.bytes().await?)?)
}

/// Exchanges a one-time pairing code for this computer's device key.
pub async fn pair(store: &Mutex<Store>, server: &str, code: &str) -> Result<()> {
    let url = origin(server)?;
    #[derive(Deserialize)]
    struct Registered {
        device_id: Uuid,
        token: String,
    }
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let request = client()?.post(format!("{url}/api/v1/devices/register"));
    let response = json_body(
        request,
        &json!({ "code": code.trim(), "platform": platform }),
    )
    .send()
    .await?;
    if response.status() != StatusCode::CREATED {
        return Err(problem(response).await);
    }
    let registered: Registered = read_json(response).await?;
    let store = lock(store);
    let tx = store.db.unchecked_transaction()?;
    store.set_meta("server", Some(&url))?;
    store.set_meta("token", Some(&registered.token))?;
    store.set_meta("device", Some(&registered.device_id.to_string()))?;
    store.set_meta("problem", None)?;
    // Projects belong to an account, so they're looked up again.
    tx.execute("UPDATE projects SET server_id = NULL", [])?;
    tx.commit()?;
    Ok(())
}

pub fn unpair(store: &Store) -> Result<()> {
    for key in ["server", "token", "device", "problem"] {
        store.set_meta(key, None)?;
    }
    Ok(())
}

fn paired(store: &Store) -> Result<Option<Server>> {
    let (Some(url), Some(token), Some(device)) = (
        store.meta("server")?,
        store.meta("token")?,
        store.meta("device")?,
    ) else {
        return Ok(None);
    };
    Ok(Some(Server {
        url,
        token,
        device: Uuid::parse_str(&device)?,
    }))
}

struct Waiting {
    seq: i64,
    project: Option<String>,
    body: String,
}

fn request(client: &Client, server: &Server, method: Method, path: &str) -> RequestBuilder {
    client
        .request(method, format!("{}{path}", server.url))
        .bearer_auth(&server.token)
}

/// Handles an answer that isn't about particular events.
async fn refused(store: &Mutex<Store>, response: reqwest::Response) -> Result<Sent> {
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            lock(store).set_meta(
                "problem",
                Some("The server no longer accepts this computer's key. Pair it again."),
            )?;
            bail!("the device key was refused")
        }
        StatusCode::TOO_MANY_REQUESTS => {
            let seconds = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.parse().ok())
                .unwrap_or(30u64);
            Ok(Sent::Wait(Duration::from_secs(seconds.min(900))))
        }
        _ => Err(problem(response).await),
    }
}

/// Finds or creates the server project for each local one that has none yet.
async fn map_projects(
    store: &Mutex<Store>,
    client: &Client,
    server: &Server,
    needed: &[String],
) -> Result<Option<Sent>> {
    #[derive(Deserialize)]
    struct Remote {
        id: Uuid,
        name: String,
    }
    let response = request(client, server, Method::GET, "/api/v1/projects")
        .send()
        .await?;
    if !response.status().is_success() {
        return refused(store, response).await.map(Some);
    }
    let mut remote: Vec<Remote> = read_json(response).await?;
    for local in needed {
        let (name, taken) = {
            let store = lock(store);
            let name: Option<String> = store
                .db
                .query_row("SELECT name FROM projects WHERE id = ?1", [local], |r| {
                    r.get(0)
                })
                .optional()?;
            let mut statement = store
                .db
                .prepare("SELECT server_id FROM projects WHERE server_id IS NOT NULL")?;
            let taken: Vec<String> = statement
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            (name, taken)
        };
        let Some(name) = name else { continue };
        // Two folders on this computer never share a project just because they share a name.
        let free = |id: Uuid| !taken.contains(&id.to_string());
        let id = match remote.iter().find(|r| r.name == name && free(r.id)) {
            Some(found) => found.id,
            None => {
                let mut label = name.clone();
                let mut number = 2;
                while remote.iter().any(|r| r.name == label) {
                    label = format!("{name} {number}");
                    number += 1;
                }
                let request = request(client, server, Method::POST, "/api/v1/projects");
                let response = json_body(request, &json!({ "name": label })).send().await?;
                if response.status() != StatusCode::CREATED {
                    return refused(store, response).await.map(Some);
                }
                let created: Remote = read_json(response).await?;
                let id = created.id;
                remote.push(created);
                id
            }
        };
        lock(store).db.execute(
            "UPDATE projects SET server_id = ?2 WHERE id = ?1",
            params![local, id.to_string()],
        )?;
    }
    Ok(None)
}

/// Sends the oldest unsent events, up to one batch.
pub async fn once(store: &Mutex<Store>, client: &Client) -> Result<Sent> {
    let (server, waiting, unmapped) = {
        let store = lock(store);
        let Some(server) = paired(&store)? else {
            return Ok(Sent::Idle);
        };
        let mut statement = store.db.prepare(
            "SELECT seq, project, body FROM events WHERE sent = 0 ORDER BY seq LIMIT ?1",
        )?;
        let waiting: Vec<Waiting> = statement
            .query_map([BATCH], |r| {
                Ok(Waiting {
                    seq: r.get(0)?,
                    project: r.get(1)?,
                    body: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut unmapped = Vec::new();
        for local in waiting.iter().filter_map(|w| w.project.as_ref()) {
            let mapped: bool = store.db.query_row(
                "SELECT EXISTS (SELECT 1 FROM projects WHERE id = ?1 AND server_id IS NOT NULL)",
                [local],
                |r| r.get(0),
            )?;
            if !mapped && !unmapped.contains(local) {
                unmapped.push(local.clone());
            }
        }
        (server, waiting, unmapped)
    };
    if waiting.is_empty() {
        return Ok(Sent::Idle);
    }
    if !unmapped.is_empty() {
        if let Some(stop) = map_projects(store, client, &server, &unmapped).await? {
            return Ok(stop);
        }
    }
    let (events, sending) = {
        let store = lock(store);
        let mut ids: BTreeMap<String, Uuid> = BTreeMap::new();
        let mut statement = store
            .db
            .prepare("SELECT id, server_id FROM projects WHERE server_id IS NOT NULL")?;
        for row in
            statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (local, remote) = row?;
            ids.insert(local, Uuid::parse_str(&remote)?);
        }
        let mut events = Vec::new();
        let mut sending = Vec::new();
        for item in &waiting {
            let project = match &item.project {
                Some(local) => match ids.get(local) {
                    Some(id) => Some(*id),
                    // Its folder was removed while sending.
                    None => continue,
                },
                None => None,
            };
            events.push(Store::envelope(
                &item.body,
                item.seq,
                server.device,
                project,
            )?);
            sending.push((item.seq, item.project.clone()));
        }
        (events, sending)
    };
    if events.is_empty() {
        return Ok(Sent::Idle);
    }
    let post = request(client, &server, Method::POST, "/api/v1/events/batch");
    let response = json_body(post, &json!({ "events": events })).send().await?;
    if response.status() != StatusCode::ACCEPTED {
        return refused(store, response).await;
    }
    #[derive(Deserialize)]
    struct Answer {
        index: usize,
        status: String,
        reason: Option<String>,
    }
    #[derive(Deserialize)]
    struct Answers {
        results: Vec<Answer>,
    }
    let answers: Answers = read_json(response).await?;
    let store = lock(store);
    let tx = store.db.unchecked_transaction()?;
    let mut answered = 0;
    for answer in answers.results {
        let Some((seq, project)) = sending.get(answer.index) else {
            continue;
        };
        if answer.reason.as_deref() == Some("unknown project") {
            // It was deleted on the server. Look it up again next time.
            tx.execute(
                "UPDATE projects SET server_id = NULL WHERE id = ?1",
                [project],
            )?;
            continue;
        }
        let rejected = (answer.status == "rejected").then(|| answer.reason.unwrap_or_default());
        tx.execute(
            "UPDATE events SET sent = 1, rejected = ?2 WHERE seq = ?1",
            params![seq, rejected],
        )?;
        answered += 1;
    }
    tx.commit()?;
    store.set_meta("problem", None)?;
    store.set_meta("sent_ms", Some(&crate::now_ms().to_string()))?;
    Ok(Sent::Events(answered))
}

// SPDX-License-Identifier: AGPL-3.0-only
//! The deletion journal's Google Cloud Storage backend (see `journal`). Cloud Run's disk isn't persistent, and the
//! Cloud Storage FUSE documentation doesn't say that an exclusive create, an fsync or a failed close reaches the
//! application, so the journal calls the JSON API instead. It uses three things the API documents: a write with
//! `ifGenerationMatch=0` fails with 412 when the name already exists, a 2xx answer means the object is stored, and
//! listing by prefix. Credentials come from the Cloud Run metadata server, so no key file exists.

use anyhow::{Context, bail};
use serde::Deserialize;
use std::time::Duration;
use url::Url;

const API: &str = "https://storage.googleapis.com";
const TOKEN_URL: &str =
    "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token";
const ATTEMPTS: u32 = 3;

/// A folder in a bucket, such as `gs://tandem-journal/deletions`. Object names are given relative to it.
#[derive(Debug, Clone)]
pub struct Bucket {
    name: String,
    prefix: String,
    api: String,
    token_url: String,
}

#[derive(Deserialize)]
struct Listing {
    #[serde(default)]
    items: Vec<Item>,
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Item {
    name: String,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

impl Bucket {
    /// Reads `gs://BUCKET/FOLDER`. A folder is required, so the journal never sits at the bucket root.
    pub fn parse(location: &str) -> anyhow::Result<Self> {
        let rest = location
            .strip_prefix("gs://")
            .context("the journal location must start with gs://")?;
        let (name, prefix) = rest
            .split_once('/')
            .context("the journal location needs a folder: gs://BUCKET/FOLDER")?;
        let prefix = prefix.trim_end_matches('/');
        let valid_name = (3..=63).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b));
        anyhow::ensure!(valid_name, "{name} is not a valid bucket name");
        anyhow::ensure!(
            prefix
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != ".."),
            "the journal folder in {location} is not valid"
        );
        Ok(Bucket {
            name: name.to_owned(),
            prefix: prefix.to_owned(),
            api: API.to_owned(),
            token_url: TOKEN_URL.to_owned(),
        })
    }

    /// Points the client at other addresses. Only tests and stand-ins use it.
    pub fn with_endpoints(mut self, api: &str, token_url: &str) -> Self {
        self.api = api.trim_end_matches('/').to_owned();
        self.token_url = token_url.to_owned();
        self
    }

    /// The full object name of `relative` inside the folder. An empty name gives the folder itself.
    fn object(&self, relative: &str) -> String {
        format!("{}/{relative}", self.prefix)
    }

    /// Stores an empty object under `relative` unless one already exists there. Returns true when it was stored and
    /// false when the name was taken, which a repeated deletion produces. Ok means Cloud Storage has stored it.
    pub async fn create(&self, relative: &str) -> anyhow::Result<bool> {
        let client = client()?;
        let mut url = Url::parse(&format!("{}/upload/storage/v1/b/{}/o", self.api, self.name))?;
        url.query_pairs_mut()
            .append_pair("uploadType", "media")
            .append_pair("name", &self.object(relative))
            .append_pair("ifGenerationMatch", "0");
        let response = self.send(&client, reqwest::Method::POST, url).await?;
        let status = response.status();
        if status.is_success() {
            Ok(true)
        } else if status == reqwest::StatusCode::PRECONDITION_FAILED {
            Ok(false)
        } else {
            bail!("Cloud Storage did not store the deletion journal entry ({status})")
        }
    }

    /// Names under `relative`, relative to this bucket folder, in name order. With `first_only` it reads one page and
    /// stops at the first name, which is enough to ask whether anything is there.
    pub async fn list(&self, relative: &str, first_only: bool) -> anyhow::Result<Vec<String>> {
        let client = client()?;
        let folder = self.object(relative);
        let root = format!("{}/", self.prefix);
        let mut names = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut url = Url::parse(&format!("{}/storage/v1/b/{}/o", self.api, self.name))?;
            {
                let mut query = url.query_pairs_mut();
                query.append_pair("prefix", &folder);
                if first_only {
                    query.append_pair("maxResults", "1");
                }
                if let Some(token) = &page {
                    query.append_pair("pageToken", token);
                }
            }
            let response = self.send(&client, reqwest::Method::GET, url).await?;
            anyhow::ensure!(
                response.status().is_success(),
                "Cloud Storage could not list the deletion journal ({})",
                response.status()
            );
            let listing: Listing = serde_json::from_slice(&response.bytes().await?)
                .context("Cloud Storage sent a listing that could not be read")?;
            for item in listing.items {
                let name = item
                    .name
                    .strip_prefix(&root)
                    .context("Cloud Storage listed an object outside the journal folder")?;
                names.push(name.to_owned());
            }
            match listing.next_page_token {
                Some(next) if !(first_only && !names.is_empty()) => page = Some(next),
                _ => break,
            }
        }
        Ok(names)
    }

    /// Sends a request with a fresh token. Server errors, rate limits and dropped connections are retried with a short
    /// pause. Any other answer, including 412, goes back to the caller to decide.
    async fn send(
        &self,
        client: &reqwest::Client,
        method: reqwest::Method,
        url: Url,
    ) -> anyhow::Result<reqwest::Response> {
        for attempt in 1..=ATTEMPTS {
            let token = self.token(client).await?;
            let request = client
                .request(method.clone(), url.clone())
                .bearer_auth(token);
            let request = if method == reqwest::Method::POST {
                request
                    .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                    .body("")
            } else {
                request
            };
            let outcome = request.send().await;
            let retry = match &outcome {
                Ok(response) => {
                    response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS
                        || response.status().is_server_error()
                }
                Err(_) => true,
            };
            if !retry || attempt == ATTEMPTS {
                return Ok(outcome?);
            }
            tokio::time::sleep(Duration::from_millis(300 * u64::from(attempt))).await;
        }
        unreachable!("the last attempt always returns")
    }

    async fn token(&self, client: &reqwest::Client) -> anyhow::Result<String> {
        // Cloud Run's metadata server is the only source of credentials here. Without it, the journal can't be used.
        let response = client
            .get(&self.token_url)
            .header("Metadata-Flavor", "Google")
            .send()
            .await
            .context("the deletion journal needs Cloud Run's metadata server for credentials")?
            .error_for_status()?;
        let token: Token = serde_json::from_slice(&response.bytes().await?)
            .context("the metadata server sent no access token")?;
        Ok(token.access_token)
    }
}

fn client() -> anyhow::Result<reqwest::Client> {
    // The same provider the database connection and the rest of the server use. A second install is a no-op.
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path as AxumPath, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use serde_json::{Value, json};
    use sqlx::PgPool;
    use std::collections::{BTreeSet, HashMap};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use uuid::Uuid;

    /// A stand-in for the three JSON API calls. It keeps the rules the journal depends on: a create with
    /// `ifGenerationMatch=0` gets 412 when the name exists, and listings come back in name order, one page at a time.
    #[derive(Default)]
    struct Stand {
        names: Mutex<BTreeSet<String>>,
        fail_next: AtomicUsize,
        page_size: AtomicUsize,
    }

    impl Stand {
        /// Answers 401 without the test token, and 503 for the next requests a test asks to fail.
        fn refuse(&self, headers: &HeaderMap) -> Option<Response> {
            if headers.get("authorization").map(|v| v.as_bytes()) != Some(b"Bearer stand-in") {
                return Some(StatusCode::UNAUTHORIZED.into_response());
            }
            let failing = self.fail_next.load(Ordering::SeqCst) > 0
                && self.fail_next.fetch_sub(1, Ordering::SeqCst) > 0;
            failing.then(|| StatusCode::SERVICE_UNAVAILABLE.into_response())
        }
    }

    async fn token(headers: HeaderMap) -> Response {
        if headers.get("metadata-flavor").map(|v| v.as_bytes()) != Some(b"Google") {
            return StatusCode::FORBIDDEN.into_response();
        }
        axum::Json(json!({"access_token": "stand-in", "expires_in": 3600, "token_type": "Bearer"}))
            .into_response()
    }

    async fn upload(
        State(stand): State<Arc<Stand>>,
        AxumPath(bucket): AxumPath<String>,
        headers: HeaderMap,
        Query(query): Query<HashMap<String, String>>,
    ) -> Response {
        if let Some(response) = stand.refuse(&headers) {
            return response;
        }
        if query.get("uploadType").map(String::as_str) != Some("media") {
            return StatusCode::BAD_REQUEST.into_response();
        }
        if headers.get("content-type").map(|value| value.as_bytes())
            != Some(b"application/octet-stream")
        {
            return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
        }
        let name = query.get("name").cloned().unwrap_or_default();
        let key = format!("{bucket}/{name}");
        let mut names = stand.names.lock().unwrap();
        if query.get("ifGenerationMatch").map(String::as_str) == Some("0") && names.contains(&key) {
            let body = json!({"error": {"code": 412, "message": "At least one of the pre-conditions you specified did not hold."}});
            return (StatusCode::PRECONDITION_FAILED, axum::Json(body)).into_response();
        }
        names.insert(key);
        axum::Json(json!({"bucket": bucket, "name": name})).into_response()
    }

    async fn list(
        State(stand): State<Arc<Stand>>,
        AxumPath(bucket): AxumPath<String>,
        headers: HeaderMap,
        Query(query): Query<HashMap<String, String>>,
    ) -> Response {
        if let Some(response) = stand.refuse(&headers) {
            return response;
        }
        let prefix = format!(
            "{bucket}/{}",
            query.get("prefix").map_or("", String::as_str)
        );
        let asked: usize = query
            .get("maxResults")
            .and_then(|v| v.parse().ok())
            .unwrap_or(usize::MAX);
        let size = asked.min(stand.page_size.load(Ordering::SeqCst).max(1));
        let start: usize = query
            .get("pageToken")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let names = stand.names.lock().unwrap();
        let matching: Vec<&String> = names
            .iter()
            .filter(|key| key.starts_with(&prefix))
            .collect();
        let items: Vec<Value> = matching
            .iter()
            .skip(start)
            .take(size)
            .map(|key| json!({"name": &key[bucket.len() + 1..]}))
            .collect();
        let mut body = json!({"kind": "storage#objects", "items": items});
        if start + size < matching.len() {
            body["nextPageToken"] = json!((start + size).to_string());
        }
        axum::Json(body).into_response()
    }

    /// Serves the stand-in on its own thread and runtime, so blocking callers in the tests can't stop it.
    fn stand_in() -> (Arc<Stand>, String) {
        let stand = Arc::new(Stand::default());
        stand.page_size.store(1000, Ordering::SeqCst);
        let (address_tx, address_rx) = std::sync::mpsc::channel();
        let serving = stand.clone();
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async move {
                    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                    address_tx.send(listener.local_addr().unwrap()).unwrap();
                    let app = axum::Router::new()
                        .route("/token", get(token))
                        .route("/upload/storage/v1/b/{bucket}/o", post(upload))
                        .route("/storage/v1/b/{bucket}/o", get(list))
                        .with_state(serving);
                    axum::serve(listener, app).await.unwrap();
                });
        });
        let address = address_rx.recv().unwrap();
        (stand, format!("http://{address}"))
    }

    fn bucket_at(api: &str, location: &str) -> Bucket {
        Bucket::parse(location)
            .unwrap()
            .with_endpoints(api, &format!("{api}/token"))
    }

    #[test]
    fn locations_must_name_a_bucket_and_a_folder() {
        let ok = Bucket::parse("gs://tandem-v3-journal-123/journal/").unwrap();
        assert_eq!(ok.name, "tandem-v3-journal-123");
        assert_eq!(ok.prefix, "journal");
        assert!(Bucket::parse("gs://tandem-journal").is_err(), "no folder");
        assert!(Bucket::parse("gs://Bad_Name/journal").is_err(), "capitals");
        assert!(
            Bucket::parse("gs://bucket/a/../b").is_err(),
            "no parent folders"
        );
        assert!(
            Bucket::parse("https://bucket/journal").is_err(),
            "not a bucket"
        );
    }

    #[tokio::test]
    async fn create_is_exclusive_and_retries_a_server_error() {
        let (stand, api) = stand_in();
        let bucket = bucket_at(&api, "gs://journal-test/deletions");
        stand.fail_next.store(1, Ordering::SeqCst);
        assert!(
            bucket.create("one").await.unwrap(),
            "a 503 is retried, then stored"
        );
        assert!(
            !bucket.create("one").await.unwrap(),
            "a second create of the same name gets 412 from ifGenerationMatch=0"
        );
        assert_eq!(bucket.list("", false).await.unwrap(), vec!["one"]);
        assert!(bucket.list("", true).await.unwrap().len() == 1);
    }

    #[tokio::test]
    async fn listings_read_every_page() {
        let (stand, api) = stand_in();
        let bucket = bucket_at(&api, "gs://journal-test/paged");
        for name in ["a", "b", "c", "d", "e"] {
            bucket.create(name).await.unwrap();
        }
        stand.page_size.store(2, Ordering::SeqCst);
        assert_eq!(
            bucket.list("", false).await.unwrap(),
            vec!["a", "b", "c", "d", "e"]
        );
        assert_eq!(bucket.list("", true).await.unwrap(), vec!["a"]);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn a_journal_in_a_bucket_is_bound_and_replayed(db: PgPool) {
        use crate::journal::Journal;
        let (_stand, api) = stand_in();
        let home = bucket_at(&api, "gs://journal-test/deletions");
        let (journal, applied) = Journal::open_bucket(&db, home.clone()).await.unwrap();
        assert_eq!(applied, 0);
        let user = Uuid::new_v4();
        sqlx::query("INSERT INTO users (id, handle) VALUES ($1, 'leaving-member')")
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
        journal.record(user).unwrap();
        journal.record(user).unwrap();
        // A restored backup brings the member back; reopening the same bucket deletes them again.
        let (_, applied) = Journal::open_bucket(&db, home.clone()).await.unwrap();
        assert_eq!(applied, 1);
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(left, 0);
        // Another folder is a different journal, and an emptied database refuses a folder that already holds one.
        let elsewhere = bucket_at(&api, "gs://journal-test/elsewhere");
        assert!(Journal::open_bucket(&db, elsewhere).await.is_err());
        sqlx::query("DELETE FROM deletion_journal")
            .execute(&db)
            .await
            .unwrap();
        assert!(Journal::open_bucket(&db, home).await.is_err());
    }
}

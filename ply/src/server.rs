// SPDX-License-Identifier: AGPL-3.0-only
use crate::model::{Batch, CommitClaim, ServerReceipt, SIGNATURE_ALGORITHM};
use crate::store::{Account, AuditRecord, Device, Store, StoreError};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{TimeZone, Utc};
use rand::{rngs::OsRng, RngCore};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Request, Response, Server};
use uuid::Uuid;

const MAX_REQUEST_BYTES: usize = 1_048_576;

pub type BatchIssuer = fn(&Batch, &Device, i64) -> Result<ServerReceipt, String>;
pub type AuditSelector = fn(&mut Store, Uuid, &AuditCreation) -> Result<Value, String>;
pub type OpeningVerifier = fn(&AuditRecord, &Value) -> Result<Vec<(String, String)>, String>;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditCreation {
    pub reason: String,
    pub claimed_hours: f64,
    #[serde(default)]
    pub uncertain_segments: Vec<String>,
}

#[derive(Debug)]
pub struct HttpError {
    pub status: u16,
    pub message: String,
}

impl HttpError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self { status, message: message.into() }
    }
}

impl From<StoreError> for HttpError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => Self::new(404, "not found"),
            StoreError::Forbidden => Self::new(403, "forbidden"),
            StoreError::Conflict(message) => Self::new(409, message),
            StoreError::Invalid(message) => Self::new(400, message),
            StoreError::UploadCap => Self::new(429, "daily upload cap exceeded"),
            StoreError::Database(_) => Self::new(500, "storage failed"),
        }
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.message)
    }
}

pub struct PlyService {
    pub store: Store,
    pub issue_batch: BatchIssuer,
    pub select_audit: AuditSelector,
    pub verify_opening: OpeningVerifier,
    pub bootstrap_token: String,
    pub admin_token: String,
    pub ui_origin: String,
    pub clock: fn() -> i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountInput {
    handle: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceInput {
    device_id: String,
    key_id: String,
    public_key_hex: String,
    #[serde(default = "software_tier")]
    trust_tier: String,
}

fn software_tier() -> String { "software".to_string() }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileInput {
    public: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HeartbeatInput {
    time: f64,
    #[serde(default)]
    project: String,
    #[serde(default)]
    is_write: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HeartbeatBatch {
    device_id: String,
    heartbeats: Vec<HeartbeatInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommitInput {
    project: String,
    claim: CommitClaim,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionInput {
    outcome: String,
    reason: String,
}

impl PlyService {
    pub fn system_time() -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
    }

    fn json_response(&self, status: u16, value: Value) -> Response<std::io::Cursor<Vec<u8>>> {
        let mut response = Response::from_string(value.to_string()).with_status_code(status);
        response.add_header(Header::from_bytes("Content-Type", "application/json").expect("static header"));
        response.add_header(Header::from_bytes("Cache-Control", "no-store").expect("static header"));
        response.add_header(Header::from_bytes("X-Content-Type-Options", "nosniff").expect("static header"));
        response.add_header(Header::from_bytes("Access-Control-Allow-Origin", self.ui_origin.as_str()).expect("configured origin"));
        response.add_header(Header::from_bytes("Access-Control-Allow-Headers", "Authorization, Content-Type, X-Ply-Bootstrap").expect("static header"));
        response.add_header(Header::from_bytes("Access-Control-Allow-Methods", "GET, POST, PUT, OPTIONS").expect("static header"));
        response.add_header(Header::from_bytes("Vary", "Authorization").expect("static header"));
        response
    }

    fn error_response(&self, error: HttpError) -> Response<std::io::Cursor<Vec<u8>>> {
        self.json_response(error.status, json!({"error": error.message}))
    }

    fn bearer(&mut self, request: &Request) -> Result<Account, HttpError> {
        let header = request.headers().iter().find(|header| header.field.equiv("Authorization"))
            .ok_or_else(|| HttpError::new(401, "missing bearer token"))?;
        let value = header.value.as_str();
        let token = value.strip_prefix("Bearer ").ok_or_else(|| HttpError::new(401, "invalid bearer token"))?;
        if token.len() < 32 || token.len() > 256 {
            return Err(HttpError::new(401, "invalid bearer token"));
        }
        let digest = Sha256::digest(token.as_bytes()).to_vec();
        self.store.account_by_token(&digest).map_err(|_| HttpError::new(403, "forbidden"))
    }

    fn read_json_sized<T: DeserializeOwned>(&self, request: &mut Request) -> Result<(T, usize), HttpError> {
        let mut bytes = Vec::new();
        request.as_reader().take((MAX_REQUEST_BYTES + 1) as u64).read_to_end(&mut bytes)
            .map_err(|_| HttpError::new(400, "could not read request body"))?;
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err(HttpError::new(413, "request body exceeds 1 MiB"));
        }
        let size = bytes.len();
        let value = serde_json::from_slice(&bytes).map_err(|_| HttpError::new(400, "invalid JSON or unknown fields"))?;
        Ok((value, size))
    }

    fn read_json<T: DeserializeOwned>(&self, request: &mut Request) -> Result<T, HttpError> {
        self.read_json_sized(request).map(|(value, _)| value)
    }

    fn route(&mut self, method: &Method, path: &str, request: &mut Request) -> Result<Value, HttpError> {
        if *method == Method::Post && path == "/v1/accounts" {
            let supplied = request.headers().iter().find(|header| header.field.equiv("X-Ply-Bootstrap"))
                .ok_or_else(|| HttpError::new(403, "missing bootstrap token"))?;
            if supplied.value.as_str() != self.bootstrap_token {
                return Err(HttpError::new(403, "invalid bootstrap token"));
            }
            let input: AccountInput = self.read_json(request)?;
            let token = random_token();
            let account = self.store.create_account(&input.handle, false, &Sha256::digest(token.as_bytes()).to_vec())?;
            return Ok(json!({"account": account, "account_token": token}));
        }

        if *method == Method::Post && path == "/v1/admin/reviewers" {
            let supplied = request.headers().iter().find(|header| header.field.equiv("X-Ply-Admin"))
                .ok_or_else(|| HttpError::new(403, "missing administrator token"))?;
            if supplied.value.as_str() != self.admin_token {
                return Err(HttpError::new(403, "invalid administrator token"));
            }
            let input: AccountInput = self.read_json(request)?;
            let token = random_token();
            let account = self.store.create_account(&input.handle, true, &Sha256::digest(token.as_bytes()).to_vec())?;
            return Ok(json!({"account": account, "account_token": token}));
        }

        if *method == Method::Get && path.starts_with("/v1/public/") {
            let handle = path.trim_start_matches("/v1/public/");
            return Ok(self.store.public_stats(handle)?);
        }
        if *method == Method::Get && path.starts_with("/v1/transparency/") {
            let day = path.trim_start_matches("/v1/transparency/");
            return Ok(self.store.checkpoint(day)?);
        }

        let account = self.bearer(request)?;
        match (method, path) {
            (Method::Get, "/v1/me") => Ok(json!({"account_id": account.account_id, "handle": account.handle, "reviewer": account.reviewer})),
            (Method::Get, "/v1/stats") => Ok(self.store.account_stats(account.account_id)?),
            (Method::Put, "/v1/profile") => {
                let input: ProfileInput = self.read_json(request)?;
                self.store.set_public(account.account_id, input.public)?;
                Ok(json!({"public": input.public}))
            }
            (Method::Post, "/v1/devices") => {
                let input: DeviceInput = self.read_json(request)?;
                if input.trust_tier != "software" && input.trust_tier != "keyring" && input.trust_tier != "tpm" && input.trust_tier != "secure_enclave" {
                    return Err(HttpError::new(400, "invalid device trust tier"));
                }
                self.store.register_device(account.account_id, &input.device_id, &input.key_id, &input.public_key_hex, &input.trust_tier)?;
                Ok(json!({"registered": true, "key_id": input.key_id}))
            }
            (Method::Post, "/v1/devices/rotate") => {
                let input: DeviceInput = self.read_json(request)?;
                self.store.rotate_device_key(account.account_id, &input.device_id, &input.key_id, &input.public_key_hex)?;
                Ok(json!({"rotated": true, "key_id": input.key_id}))
            }
            (Method::Post, "/v1/heartbeats") => {
                let input: HeartbeatBatch = self.read_json(request)?;
                if input.heartbeats.len() > 10_000 {
                    return Err(HttpError::new(413, "too many heartbeats"));
                }
                let heartbeats = input.heartbeats.into_iter().map(|heartbeat| (heartbeat.time, heartbeat.project, heartbeat.is_write)).collect::<Vec<_>>();
                let accepted = self.store.add_heartbeats(account.account_id, &input.device_id, &heartbeats)?;
                Ok(json!({"accepted": accepted, "credit": "claims_only", "state": "tracked"}))
            }
            (Method::Post, "/v1/batches") => {
                let (batch, body_bytes): (Batch, usize) = self.read_json_sized(request)?;
                if batch.account_id != account.account_id.to_string() {
                    return Err(HttpError::new(403, "batch account does not match token"));
                }
                if batch.signature_algorithm != SIGNATURE_ALGORITHM {
                    return Err(HttpError::new(400, "unsupported signature algorithm"));
                }
                let now = (self.clock)();
                let day = Utc.timestamp_opt(now, 0).single().ok_or_else(|| HttpError::new(500, "invalid server time"))?.format("%Y-%m-%d").to_string();
                let issuer = self.issue_batch;
                let receipt = self.store.issue_batch(account.account_id, &batch.device_id, &batch, body_bytes, &day, now, issuer)?;
                Ok(json!({"receipt": receipt}))
            }
            (Method::Post, "/v1/commits") => {
                let input: CommitInput = self.read_json(request)?;
                self.store.record_commit(account.account_id, &input.project, &input.claim, (self.clock)())?;
                Ok(json!({"received": true, "author_time_is_claim": true}))
            }
            (Method::Get, "/v1/audits") => Ok(json!({"audits": self.store.list_audits(&account)?})),
            (Method::Post, "/v1/audits") => {
                if account.reviewer {
                    return Err(HttpError::new(403, "reviewer accounts cannot request audits"));
                }
                let creation: AuditCreation = self.read_json(request)?;
                if !creation.claimed_hours.is_finite() || creation.claimed_hours <= 0.0 || creation.claimed_hours > 100_000.0 {
                    return Err(HttpError::new(400, "claimed_hours must be positive, finite and at most 100000"));
                }
                let selection = (self.select_audit)(&mut self.store, account.account_id, &creation).map_err(|message| HttpError::new(400, message))?;
                Ok(json!({"audit": self.store.create_audit(account.account_id, &creation.reason, selection)?}))
            }
            _ => {
                if let Some(rest) = path.strip_prefix("/v1/audits/") {
                    if *method == Method::Get {
                        let id = Uuid::parse_str(rest).map_err(|_| HttpError::new(404, "audit not found"))?;
                        return Ok(json!(self.store.audit_scoped(id, account.account_id)?));
                    }
                    if *method == Method::Post && rest.ends_with("/open") {
                        let audit_id = Uuid::parse_str(rest.trim_end_matches("/open"))
                            .map_err(|_| HttpError::new(404, "audit not found"))?;
                        let audit = self.store.audit_scoped(audit_id, account.account_id)?;
                        if audit.account_id != account.account_id {
                            return Err(HttpError::new(403, "only the evidence owner can open segments"));
                        }
                        let opening: Value = self.read_json(request)?;
                        let outcomes = (self.verify_opening)(&audit, &opening).map_err(|message| HttpError::new(400, message))?;
                        for (segment, outcome) in &outcomes {
                            self.store.record_opening(audit_id, account.account_id, segment, outcome)?;
                        }
                        return Ok(json!({"recorded": outcomes, "server_decision": "pending_reviewer"}));
                    }
                    if *method == Method::Post && path.ends_with("/decision") {
                        let audit_id = Uuid::parse_str(path.trim_start_matches("/v1/audits/").trim_end_matches("/decision"))
                            .map_err(|_| HttpError::new(404, "audit not found"))?;
                        if !account.reviewer {
                            return Err(HttpError::new(403, "reviewer role required"));
                        }
                        let decision: DecisionInput = self.read_json(request)?;
                        self.store.decide_audit(audit_id, account.account_id, &decision.outcome, &decision.reason)?;
                        return Ok(json!({"decision": decision.outcome, "recorded": true}));
                    }
                }
                Err(HttpError::new(404, "route not found"))
            }
        }
    }

    pub fn handle(&mut self, mut request: Request) {
        let method = request.method().clone();
        if method == Method::Options {
            let response = self.json_response(204, json!({}));
            request.respond(response).unwrap_or(());
            return;
        }
        let path = request.url().split('?').next().unwrap_or("/").to_string();
        let result = self.route(&method, &path, &mut request);
        match result {
            Ok(value) => request.respond(self.json_response(200, value)).unwrap_or(()),
            Err(error) => request.respond(self.error_response(error)).unwrap_or(()),
        }
    }

    pub fn serve(mut self, address: &str) -> Result<(), String> {
        let loopback_http = self.ui_origin.starts_with("http://127.0.0.1:") || self.ui_origin.starts_with("http://localhost:");
        if self.bootstrap_token.len() < 32 || self.admin_token.len() < 32 || self.ui_origin.contains(['\r', '\n']) || (!self.ui_origin.starts_with("https://") && !loopback_http) {
            return Err("bootstrap and administrator tokens must be at least 32 characters and UI origin must be HTTPS or loopback HTTP".into());
        }
        if !address.starts_with("127.0.0.1:") && !address.starts_with("[::1]:") {
            return Err("service must bind loopback and be exposed through the configured HTTPS reverse proxy".into());
        }
        let server = Server::http(address).map_err(|error| error.to_string())?;
        for request in server.incoming_requests() {
            self.handle(request);
        }
        Ok(())
    }
}

fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

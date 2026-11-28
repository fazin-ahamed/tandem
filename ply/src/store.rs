// SPDX-License-Identifier: AGPL-3.0-only
use crate::model::{Batch, CommitClaim, CreditDecision, ServerReceipt};
use postgres::{Client, GenericClient, NoTls, Row};
use postgres_native_tls::MakeTlsConnector;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;
use uuid::Uuid;

pub const DAILY_UPLOAD_CAP_BYTES: i64 = 5_000_000;
const SCHEMA: &str = include_str!("../schema.sql");

#[derive(Debug)]
pub enum StoreError {
    Database(postgres::Error),
    NotFound,
    Forbidden,
    Conflict(String),
    Invalid(String),
    UploadCap,
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(error) => write!(formatter, "database error: {error}"),
            Self::NotFound => write!(formatter, "not found"),
            Self::Forbidden => write!(formatter, "forbidden"),
            Self::Conflict(message) | Self::Invalid(message) => write!(formatter, "{message}"),
            Self::UploadCap => write!(formatter, "daily upload cap exceeded"),
        }
    }
}

impl std::error::Error for StoreError {}
impl From<postgres::Error> for StoreError {
    fn from(error: postgres::Error) -> Self { Self::Database(error) }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub account_id: Uuid,
    pub handle: String,
    pub public: bool,
    pub reviewer: bool,
    pub trust_level: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub account_id: Uuid,
    pub device_id: String,
    pub public_key_hex: String,
    pub key_id: String,
    pub trust_tier: String,
    pub last_counter: u64,
    pub last_receipt_hash: Option<String>,
    pub last_nonce: Option<String>,
    pub last_server_time: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditRecord {
    pub id: Uuid,
    pub account_id: Uuid,
    pub reviewer_id: Uuid,
    pub status: String,
    pub reason: String,
    pub selection: Value,
    pub events: Vec<Value>,
}

pub struct Store {
    client: Client,
}

impl Store {
    pub fn connect(database_url: &str) -> Result<Self, StoreError> {
        let parsed = url::Url::parse(database_url).map_err(|error| StoreError::Invalid(format!("invalid database URL: {error}")))?;
        let host = parsed.host_str().ok_or_else(|| StoreError::Invalid("database URL has no host".into()))?.to_ascii_lowercase();
        let loopback = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]");
        if loopback {
            return Ok(Self { client: Client::connect(database_url, NoTls)? });
        }
        let sslmode = parsed.query_pairs().find(|(key, _)| key == "sslmode").map(|(_, value)| value.into_owned()).unwrap_or_else(|| "prefer".into());
        if !matches!(sslmode.as_str(), "require" | "verify-ca" | "verify-full") {
            return Err(StoreError::Invalid("remote PostgreSQL requires sslmode=require, verify-ca or verify-full".into()));
        }
        let connector = native_tls::TlsConnector::builder().build().map_err(|error| StoreError::Invalid(format!("could not initialize PostgreSQL TLS: {error}")))?;
        Ok(Self { client: Client::connect(database_url, MakeTlsConnector::new(connector))? })
    }

    pub fn migrate(&mut self) -> Result<(), StoreError> {
        self.client.batch_execute(SCHEMA)?;
        Ok(())
    }

    pub fn raw_client(&mut self) -> &mut Client {
        &mut self.client
    }

    fn account_from_row(row: &Row) -> Account {
        Account {
            account_id: row.get("id"),
            handle: row.get("handle"),
            public: row.get("public"),
            reviewer: row.get("reviewer"),
            trust_level: row.get("trust_level"),
        }
    }

    fn device_from_row(row: &Row) -> Device {
        Device {
            account_id: row.get("account_id"),
            device_id: row.get("device_id"),
            public_key_hex: row.get("public_key_hex"),
            key_id: row.get("key_id"),
            trust_tier: row.get("trust_tier"),
            last_counter: row.get::<_, i64>("last_counter") as u64,
            last_receipt_hash: row.get("last_receipt_hash"),
            last_nonce: row.get("last_nonce"),
            last_server_time: row.get("last_server_time"),
        }
    }

    pub fn create_account(&mut self, handle: &str, reviewer: bool, token_digest: &[u8]) -> Result<Account, StoreError> {
        if handle.len() < 3 || handle.len() > 32 {
            return Err(StoreError::Invalid("handle must contain 3 to 32 characters".into()));
        }
        let row = self.client.query_one(
            "INSERT INTO ply_accounts (handle, reviewer) VALUES ($1, $2) RETURNING id, handle, public, reviewer, trust_level",
            &[&handle, &reviewer],
        ).map_err(|error| {
            if error.to_string().contains("duplicate key") { StoreError::Conflict("handle already exists".into()) }
            else { StoreError::Database(error) }
        })?;
        let account = Self::account_from_row(&row);
        self.client.execute(
            "INSERT INTO ply_account_tokens (digest, account_id) VALUES ($1, $2)",
            &[&token_digest, &account.account_id],
        )?;
        Ok(account)
    }

    pub fn account_by_token(&mut self, token_digest: &[u8]) -> Result<Account, StoreError> {
        let row = self.client.query_opt(
            "SELECT id, handle, public, reviewer, trust_level FROM ply_accounts WHERE id=(SELECT account_id FROM ply_account_tokens WHERE digest=$1)",
            &[&token_digest],
        )?;
        row.map(|row| Self::account_from_row(&row)).ok_or(StoreError::Forbidden)
    }

    pub fn account_by_id(&mut self, account_id: Uuid) -> Result<Account, StoreError> {
        let row = self.client.query_opt(
            "SELECT id, handle, public, reviewer, trust_level FROM ply_accounts WHERE id=$1",
            &[&account_id],
        )?;
        row.map(|row| Self::account_from_row(&row)).ok_or(StoreError::NotFound)
    }

    pub fn set_public(&mut self, account_id: Uuid, public: bool) -> Result<(), StoreError> {
        self.client.execute("UPDATE ply_accounts SET public=$2 WHERE id=$1", &[&account_id, &public])?;
        Ok(())
    }

    pub fn register_device(&mut self, account_id: Uuid, device_id: &str, key_id: &str, public_key_hex: &str, trust_tier: &str) -> Result<(), StoreError> {
        if device_id.is_empty() || device_id.len() > 128 || key_id.is_empty() || key_id.len() > 128 || public_key_hex.len() != 64 {
            return Err(StoreError::Invalid("invalid device identity, key identity or public key".into()));
        }
        let mut transaction = self.client.transaction()?;
        transaction.execute(
            "INSERT INTO ply_devices (account_id, device_id, public_key_hex, key_id, trust_tier) VALUES ($1, $2, $3, $4, $5)",
            &[&account_id, &device_id, &public_key_hex, &key_id, &trust_tier],
        ).map_err(|error| {
            if error.to_string().contains("duplicate key") { StoreError::Conflict("device or key is already registered".into()) }
            else { StoreError::Database(error) }
        })?;
        transaction.execute(
            "INSERT INTO ply_device_keys (account_id, device_id, key_id, public_key_hex) VALUES ($1, $2, $3, $4)",
            &[&account_id, &device_id, &key_id, &public_key_hex],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn rotate_device_key(&mut self, account_id: Uuid, device_id: &str, key_id: &str, public_key_hex: &str) -> Result<(), StoreError> {
        if key_id.is_empty() || key_id.len() > 128 || public_key_hex.len() != 64 {
            return Err(StoreError::Invalid("invalid key rotation".into()));
        }
        let mut transaction = self.client.transaction()?;
        transaction.query_one(
            "SELECT 1 FROM ply_devices WHERE account_id=$1 AND device_id=$2 AND revoked_at IS NULL FOR UPDATE",
            &[&account_id, &device_id],
        ).map_err(|_| StoreError::NotFound)?;
        transaction.execute(
            "UPDATE ply_device_keys SET revoked_at=now() WHERE account_id=$1 AND device_id=$2 AND revoked_at IS NULL",
            &[&account_id, &device_id],
        )?;
        transaction.execute(
            "INSERT INTO ply_device_keys (account_id, device_id, key_id, public_key_hex) VALUES ($1, $2, $3, $4)",
            &[&account_id, &device_id, &key_id, &public_key_hex],
        ).map_err(|error| {
            if error.to_string().contains("duplicate key") { StoreError::Conflict("key identity or public key already exists".into()) }
            else { StoreError::Database(error) }
        })?;
        transaction.execute(
            "UPDATE ply_devices SET key_id=$3, public_key_hex=$4 WHERE account_id=$1 AND device_id=$2",
            &[&account_id, &device_id, &key_id, &public_key_hex],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn add_heartbeats(&mut self, account_id: Uuid, device_id: &str, heartbeats: &[(f64, String, bool)]) -> Result<usize, StoreError> {
        if heartbeats.iter().any(|(time, project, _)| !time.is_finite() || *time < 0.0 || project.len() > 512) {
            return Err(StoreError::Invalid("heartbeat timestamps must be finite and project names bounded".into()));
        }
        let mut transaction = self.client.transaction()?;
        transaction.query_one(
            "SELECT 1 FROM ply_devices WHERE account_id=$1 AND device_id=$2 AND revoked_at IS NULL FOR UPDATE",
            &[&account_id, &device_id],
        ).map_err(|_| StoreError::Forbidden)?;
        for (client_time, project, is_write) in heartbeats {
            transaction.execute(
                "INSERT INTO ply_heartbeats (account_id, device_id, client_time, project, is_write) VALUES ($1, $2, $3, $4, $5)",
                &[&account_id, &device_id, client_time, project, is_write],
            )?;
        }
        transaction.commit()?;
        Ok(heartbeats.len())
    }

    pub fn issue_batch<F>(
        &mut self,
        account_id: Uuid,
        device_id: &str,
        batch: &Batch,
        upload_bytes: usize,
        day: &str,
        now: i64,
        issuer: F,
    ) -> Result<ServerReceipt, StoreError>
    where
        F: FnOnce(&Batch, &Device, i64) -> Result<ServerReceipt, String>,
    {
        let sequence = i64::try_from(batch.sequence).map_err(|_| StoreError::Invalid("batch sequence exceeds storage range".into()))?;
        let mut transaction = self.client.transaction()?;
        let row = transaction.query_opt(
            "SELECT account_id, device_id, public_key_hex, key_id, trust_tier, last_counter, last_receipt_hash, last_nonce, last_server_time FROM ply_devices WHERE account_id=$1 AND device_id=$2 AND revoked_at IS NULL FOR UPDATE",
            &[&account_id, &device_id],
        )?;
        let device = row.map(|row| Self::device_from_row(&row)).ok_or(StoreError::Forbidden)?;
        let receipt = issuer(batch, &device, now).map_err(StoreError::Invalid)?;
        let daily: i64 = upload_bytes.try_into().map_err(|_| StoreError::UploadCap)?;
        let batch_bytes: i32 = upload_bytes.try_into().map_err(|_| StoreError::UploadCap)?;
        let updated = transaction.query_opt(
            "INSERT INTO ply_upload_daily (account_id, day, uploaded_bytes) VALUES ($1, $2, $3) ON CONFLICT (account_id, day) DO UPDATE SET uploaded_bytes=ply_upload_daily.uploaded_bytes+$3 WHERE ply_upload_daily.uploaded_bytes+$3 <= $4 RETURNING uploaded_bytes",
            &[&account_id, &day, &daily, &DAILY_UPLOAD_CAP_BYTES],
        )?;
        if updated.is_none() {
            return Err(StoreError::UploadCap);
        }
        let inserted = transaction.execute(
            "INSERT INTO ply_batches (account_id, device_id, sequence, payload_root, batch_json, client_start, client_end, receipt_json, upload_bytes) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            &[&account_id, &device_id, &sequence, &batch.payload_root, &serde_json::to_value(batch).map_err(|error| StoreError::Invalid(error.to_string()))?, &batch.client_start, &batch.client_end, &serde_json::to_value(&receipt).map_err(|error| StoreError::Invalid(error.to_string()))?, &batch_bytes],
        ).map_err(|error| {
            if error.to_string().contains("duplicate key") { StoreError::Conflict("batch sequence or payload root already exists".into()) }
            else { StoreError::Database(error) }
        })?;
        if inserted != 1 {
            return Err(StoreError::Conflict("batch was not inserted".into()));
        }
        let counter = i64::try_from(receipt.counter).map_err(|_| StoreError::Invalid("receipt counter exceeds storage range".into()))?;
        transaction.execute(
            "UPDATE ply_devices SET last_counter=$3, last_receipt_hash=$4, last_nonce=$5, last_server_time=$6 WHERE account_id=$1 AND device_id=$2",
            &[&account_id, &device_id, &counter, &receipt.receipt_hash, &receipt.nonce, &receipt.server_time],
        )?;
        transaction.commit()?;
        Ok(receipt)
    }

    pub fn batches_for_account(&mut self, account_id: Uuid) -> Result<Vec<Batch>, StoreError> {
        let rows = self.client.query(
            "SELECT batch_json FROM ply_batches WHERE account_id=$1 ORDER BY client_start, device_id, sequence",
            &[&account_id],
        )?;
        rows.into_iter().map(|row| {
            serde_json::from_value(row.get("batch_json")).map_err(|error| StoreError::Invalid(error.to_string()))
        }).collect()
    }

    pub fn record_commit(&mut self, account_id: Uuid, project: &str, claim: &CommitClaim, server_time: i64) -> Result<(), StoreError> {
        self.client.execute(
            "INSERT INTO ply_commit_receipts (account_id, project, commit_hash, author_time, committer_time, server_time, reflog_rewrite, signed) VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (account_id, commit_hash) DO NOTHING",
            &[&account_id, &project, &claim.hash, &claim.author_time, &claim.committer_time, &server_time, &claim.reflog_rewrite, &claim.signed],
        )?;
        Ok(())
    }

    pub fn save_credit_decision(&mut self, account_id: Uuid, decision: &CreditDecision) -> Result<(), StoreError> {
        self.client.execute(
            "INSERT INTO ply_credit_receipts (account_id, window_start, window_end, decision_json, model_version) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (account_id, window_start, window_end) DO UPDATE SET decision_json=EXCLUDED.decision_json, model_version=EXCLUDED.model_version",
            &[&account_id, &decision.start, &decision.end, &serde_json::to_value(decision).map_err(|error| StoreError::Invalid(error.to_string()))?, &decision.model_version],
        )?;
        Ok(())
    }

    pub fn account_stats(&mut self, account_id: Uuid) -> Result<Value, StoreError> {
        let account = self.account_by_id(account_id)?;
        let totals = self.client.query_one(
            "SELECT COALESCE(sum((decision_json->>'tracked_seconds')::bigint), 0)::bigint AS tracked, COALESCE(sum((decision_json->>'engaged_seconds')::bigint), 0)::bigint AS engaged, COALESCE(sum((decision_json->>'verified_seconds')::bigint), 0)::bigint AS verified, COALESCE(sum(CASE WHEN decision_json->>'origin'='agent' THEN (decision_json->>'tracked_seconds')::bigint ELSE 0 END), 0)::bigint AS agent, COALESCE(sum(CASE WHEN decision_json->>'state'='checker' THEN (decision_json->>'tracked_seconds')::bigint ELSE 0 END), 0)::bigint AS unseen, COALESCE(sum(CASE WHEN jsonb_array_length(decision_json->'failed_invariants')>0 THEN (decision_json->>'tracked_seconds')::bigint ELSE 0 END), 0)::bigint AS contradictions FROM ply_credit_receipts WHERE account_id=$1",
            &[&account_id],
        )?;
        Ok(json!({
            "handle": account.handle,
            "tracked": totals.get::<_, i64>("tracked"),
            "engaged": totals.get::<_, i64>("engaged"),
            "verified": totals.get::<_, i64>("verified"),
            "agent": totals.get::<_, i64>("agent"),
            "unseen": totals.get::<_, i64>("unseen"),
            "contradictions": totals.get::<_, i64>("contradictions")
        }))
    }

    pub fn public_stats(&mut self, handle: &str) -> Result<Value, StoreError> {
        let row = self.client.query_opt(
            "SELECT id, handle, public, reviewer, trust_level FROM ply_accounts WHERE handle=$1 AND public=true",
            &[&handle],
        )?;
        let account = row.map(|row| Self::account_from_row(&row)).ok_or(StoreError::NotFound)?;
        let totals = self.client.query_one(
            "SELECT COALESCE(sum((decision_json->>'tracked_seconds')::bigint), 0)::bigint AS tracked, COALESCE(sum((decision_json->>'engaged_seconds')::bigint), 0)::bigint AS engaged, COALESCE(sum((decision_json->>'verified_seconds')::bigint), 0)::bigint AS verified FROM ply_credit_receipts WHERE account_id=$1",
            &[&account.account_id],
        )?;
        Ok(json!({
            "handle": account.handle,
            "tracked": totals.get::<_, i64>("tracked"),
            "engaged": totals.get::<_, i64>("engaged"),
            "verified": totals.get::<_, i64>("verified"),
            "evidence_detail": "not_public"
        }))
    }

    pub fn save_checkpoint(&mut self, day: &str, root: &str, checkpoint: &Value, server_signature: &str, witness_signature: &str) -> Result<(), StoreError> {
        self.client.execute(
            "INSERT INTO ply_transparency_checkpoints (day, root, checkpoint_json, server_signature, witness_signature) VALUES ($1, $2, $3, $4, $5)",
            &[&day, &root, checkpoint, &server_signature, &witness_signature],
        ).map_err(|error| {
            if error.to_string().contains("duplicate key") { StoreError::Conflict("daily checkpoint is immutable".into()) }
            else { StoreError::Database(error) }
        })?;
        Ok(())
    }

    pub fn checkpoint(&mut self, day: &str) -> Result<Value, StoreError> {
        let row = self.client.query_opt(
            "SELECT checkpoint_json, server_signature, witness_signature FROM ply_transparency_checkpoints WHERE day=$1",
            &[&day],
        )?;
        let row = row.ok_or(StoreError::NotFound)?;
        Ok(json!({
            "checkpoint": row.get::<_, Value>("checkpoint_json"),
            "server_signature": row.get::<_, String>("server_signature"),
            "witness_signature": row.get::<_, String>("witness_signature")
        }))
    }

    fn reviewer_with_fewest_open_audits<C: GenericClient>(client: &mut C) -> Result<Uuid, StoreError> {
        let row = client.query_opt(
            "SELECT a.id FROM ply_accounts a WHERE a.reviewer=true ORDER BY (SELECT count(*) FROM ply_audit_requests r WHERE r.reviewer_id=a.id AND r.status='open'), a.created_at DESC, a.id LIMIT 1",
            &[],
        )?;
        row.map(|row| row.get("id")).ok_or_else(|| StoreError::Conflict("no reviewer is available".into()))
    }

    pub fn create_audit(&mut self, account_id: Uuid, reason: &str, selection: Value) -> Result<AuditRecord, StoreError> {
        if reason.trim().is_empty() || reason.len() > 1000 {
            return Err(StoreError::Invalid("audit reason must contain 1 to 1000 characters".into()));
        }
        let mut transaction = self.client.transaction()?;
        let reviewer_id = Self::reviewer_with_fewest_open_audits(&mut transaction)?;
        let id = transaction.query_one(
            "INSERT INTO ply_audit_requests (account_id, reviewer_id, selection_json, reason) VALUES ($1, $2, $3, $4) RETURNING id",
            &[&account_id, &reviewer_id, &selection, &reason],
        )?.get("id");
        transaction.execute(
            "INSERT INTO ply_audit_events (audit_id, actor_account_id, action, outcome) VALUES ($1, $2, 'created', 'consented')",
            &[&id, &account_id],
        )?;
        transaction.commit()?;
        self.audit_scoped(id, account_id)
    }

    fn audit_from_row(row: &Row, events: Vec<Value>) -> AuditRecord {
        AuditRecord {
            id: row.get("id"),
            account_id: row.get("account_id"),
            reviewer_id: row.get("reviewer_id"),
            status: row.get("status"),
            reason: row.get("reason"),
            selection: row.get("selection_json"),
            events,
        }
    }

    pub fn list_audits(&mut self, account: &Account) -> Result<Vec<AuditRecord>, StoreError> {
        let rows = if account.reviewer {
            self.client.query(
                "SELECT id, account_id, reviewer_id, status, reason, selection_json FROM ply_audit_requests WHERE reviewer_id=$1 ORDER BY created_at",
                &[&account.account_id],
            )?
        } else {
            self.client.query(
                "SELECT id, account_id, reviewer_id, status, reason, selection_json FROM ply_audit_requests WHERE account_id=$1 ORDER BY created_at",
                &[&account.account_id],
            )?
        };
        Ok(rows.into_iter().map(|row| Self::audit_from_row(&row, Vec::new())).collect())
    }

    pub fn audit_scoped(&mut self, id: Uuid, actor_id: Uuid) -> Result<AuditRecord, StoreError> {
        let row = self.client.query_opt(
            "SELECT id, account_id, reviewer_id, status, reason, selection_json FROM ply_audit_requests WHERE id=$1 AND (account_id=$2 OR reviewer_id=$2)",
            &[&id, &actor_id],
        )?;
        let row = row.ok_or(StoreError::NotFound)?;
        let events = self.client.query(
            "SELECT actor_account_id, action, segment, outcome, created_at::text AS created_at FROM ply_audit_events WHERE audit_id=$1 ORDER BY id",
            &[&id],
        )?.into_iter().map(|event| json!({
            "actor_account_id": event.get::<_, Option<Uuid>>("actor_account_id"),
            "action": event.get::<_, String>("action"),
            "segment": event.get::<_, Option<String>>("segment"),
            "outcome": event.get::<_, String>("outcome"),
            "created_at": event.get::<_, String>("created_at")
        })).collect();
        Ok(Self::audit_from_row(&row, events))
    }

    pub fn record_opening(&mut self, audit_id: Uuid, actor_id: Uuid, segment: &str, outcome: &str) -> Result<(), StoreError> {
        let mut transaction = self.client.transaction()?;
        let open = transaction.query_opt(
            "SELECT id FROM ply_audit_requests WHERE id=$1 AND account_id=$2 AND status='open' FOR UPDATE",
            &[&audit_id, &actor_id],
        )?;
        if open.is_none() {
            return Err(StoreError::Conflict("audit is resolved or not open for this owner".into()));
        }
        transaction.execute(
            "INSERT INTO ply_audit_events (audit_id, actor_account_id, action, segment, outcome) VALUES ($1, $2, 'opened', $3, $4)",
            &[&audit_id, &actor_id, &segment, &outcome],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn decide_audit(&mut self, audit_id: Uuid, reviewer_id: Uuid, outcome: &str, reason: &str) -> Result<(), StoreError> {
        if !matches!(outcome, "passed" | "failed" | "declined") || reason.trim().is_empty() || reason.len() > 1000 {
            return Err(StoreError::Invalid("invalid audit outcome or reason".into()));
        }
        let mut transaction = self.client.transaction()?;
        let changed = transaction.execute(
            "UPDATE ply_audit_requests SET status=$3, resolved_at=now() WHERE id=$1 AND reviewer_id=$2 AND status='open'",
            &[&audit_id, &reviewer_id, &outcome],
        )?;
        if changed != 1 {
            return Err(StoreError::Conflict("audit is not assigned or is already resolved".into()));
        }
        transaction.execute(
            "INSERT INTO ply_audit_events (audit_id, actor_account_id, action, outcome) VALUES ($1, $2, 'decision', $3)",
            &[&audit_id, &reviewer_id, &format!("{outcome}: {reason}")],
        )?;
        transaction.commit()?;
        Ok(())
    }
}

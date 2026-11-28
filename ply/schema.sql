-- SPDX-License-Identifier: AGPL-3.0-only
CREATE TABLE IF NOT EXISTS ply_accounts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    handle text NOT NULL UNIQUE CHECK (handle ~ '^[a-z0-9][a-z0-9-]{1,30}[a-z0-9]$'),
    public boolean NOT NULL DEFAULT false,
    reviewer boolean NOT NULL DEFAULT false,
    trust_level text NOT NULL DEFAULT 'L0' CHECK (trust_level IN ('L0', 'L1', 'L2', 'L3')),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS ply_account_tokens (
    digest bytea PRIMARY KEY,
    account_id uuid NOT NULL REFERENCES ply_accounts ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS ply_devices (
    account_id uuid NOT NULL REFERENCES ply_accounts ON DELETE CASCADE,
    device_id text NOT NULL CHECK (char_length(device_id) BETWEEN 1 AND 128),
    public_key_hex text NOT NULL UNIQUE CHECK (public_key_hex ~ '^[0-9a-f]{64}$'),
    key_id text NOT NULL CHECK (char_length(key_id) BETWEEN 1 AND 128),
    trust_tier text NOT NULL DEFAULT 'software' CHECK (trust_tier IN ('software', 'keyring', 'tpm', 'secure_enclave')),
    last_counter bigint NOT NULL DEFAULT 0,
    last_receipt_hash text,
    last_nonce text,
    last_server_time bigint,
    revoked_at timestamptz,
    PRIMARY KEY (account_id, device_id)
);
CREATE TABLE IF NOT EXISTS ply_device_keys (
    account_id uuid NOT NULL,
    device_id text NOT NULL,
    key_id text NOT NULL CHECK (char_length(key_id) BETWEEN 1 AND 128),
    public_key_hex text NOT NULL UNIQUE CHECK (public_key_hex ~ '^[0-9a-f]{64}$'),
    registered_at timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz,
    PRIMARY KEY (account_id, device_id, key_id),
    FOREIGN KEY (account_id, device_id) REFERENCES ply_devices ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS ply_batches (
    account_id uuid NOT NULL,
    device_id text NOT NULL,
    sequence bigint NOT NULL,
    payload_root text NOT NULL UNIQUE CHECK (payload_root ~ '^[0-9a-f]{64}$'),
    batch_json jsonb NOT NULL,
    client_start bigint NOT NULL,
    client_end bigint NOT NULL,
    receipt_json jsonb NOT NULL,
    upload_bytes integer NOT NULL CHECK (upload_bytes > 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, device_id, sequence),
    FOREIGN KEY (account_id, device_id) REFERENCES ply_devices ON DELETE CASCADE,
    CHECK (client_start >= 0 AND client_end >= client_start)
);
CREATE INDEX IF NOT EXISTS ply_batches_account_time ON ply_batches (account_id, client_start, client_end);
CREATE TABLE IF NOT EXISTS ply_heartbeats (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    account_id uuid NOT NULL REFERENCES ply_accounts ON DELETE CASCADE,
    device_id text NOT NULL,
    client_time double precision NOT NULL CHECK (client_time <> 'NaN' AND client_time <> 'Infinity' AND client_time <> '-Infinity'),
    project text NOT NULL DEFAULT '',
    is_write boolean NOT NULL DEFAULT false,
    received_at timestamptz NOT NULL DEFAULT now(),
    claim_only boolean NOT NULL DEFAULT true CHECK (claim_only)
);
CREATE INDEX IF NOT EXISTS ply_heartbeats_account_time ON ply_heartbeats (account_id, client_time);
CREATE TABLE IF NOT EXISTS ply_commit_receipts (
    account_id uuid NOT NULL REFERENCES ply_accounts ON DELETE CASCADE,
    project text NOT NULL,
    commit_hash text NOT NULL CHECK (commit_hash ~ '^[0-9a-f]{40,64}$'),
    author_time bigint NOT NULL,
    committer_time bigint NOT NULL,
    server_time bigint NOT NULL,
    reflog_rewrite boolean NOT NULL DEFAULT false,
    signed boolean NOT NULL DEFAULT false,
    received_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, commit_hash)
);
CREATE INDEX IF NOT EXISTS ply_commits_project_time ON ply_commit_receipts (project, committer_time);
CREATE TABLE IF NOT EXISTS ply_credit_receipts (
    account_id uuid NOT NULL REFERENCES ply_accounts ON DELETE CASCADE,
    window_start bigint NOT NULL,
    window_end bigint NOT NULL,
    decision_json jsonb NOT NULL,
    model_version text NOT NULL,
    PRIMARY KEY (account_id, window_start, window_end),
    CHECK (window_start >= 0 AND window_end > window_start)
);
CREATE TABLE IF NOT EXISTS ply_transparency_checkpoints (
    day text PRIMARY KEY CHECK (day ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'),
    root text NOT NULL CHECK (root ~ '^[0-9a-f]{64}$'),
    checkpoint_json jsonb NOT NULL,
    server_signature text NOT NULL,
    witness_signature text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS ply_audit_requests (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id uuid NOT NULL REFERENCES ply_accounts ON DELETE CASCADE,
    reviewer_id uuid NOT NULL REFERENCES ply_accounts ON DELETE CASCADE,
    selection_json jsonb NOT NULL,
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'passed', 'failed', 'declined')),
    reason text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    resolved_at timestamptz
);
CREATE TABLE IF NOT EXISTS ply_audit_events (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    audit_id uuid NOT NULL REFERENCES ply_audit_requests ON DELETE CASCADE,
    actor_account_id uuid REFERENCES ply_accounts ON DELETE SET NULL,
    action text NOT NULL,
    segment text,
    outcome text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ply_audit_events_audit ON ply_audit_events (audit_id, id);
CREATE INDEX IF NOT EXISTS ply_audit_requests_reviewer ON ply_audit_requests (reviewer_id, status, created_at);
CREATE TABLE IF NOT EXISTS ply_upload_daily (
    account_id uuid NOT NULL REFERENCES ply_accounts ON DELETE CASCADE,
    day text NOT NULL CHECK (day ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'),
    uploaded_bytes bigint NOT NULL DEFAULT 0 CHECK (uploaded_bytes >= 0),
    PRIMARY KEY (account_id, day)
);

-- SPDX-License-Identifier: AGPL-3.0-only
-- Tandem v3. A new schema for a new database; it does not touch the earlier Go service's tables.
CREATE EXTENSION IF NOT EXISTS btree_gist;

CREATE TABLE users (
    id uuid PRIMARY KEY,
    handle text NOT NULL UNIQUE CHECK (handle ~ '^[a-z0-9][a-z0-9-]{1,30}[a-z0-9]$'),
    -- Public by default shows only the handle. A total appears only when the member turns it on.
    public boolean NOT NULL DEFAULT true,
    share_total boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE login_codes (
    digest bytea PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    expires_at timestamptz NOT NULL
);

CREATE TABLE sessions (
    digest bytea PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    expires_at timestamptz NOT NULL
);

CREATE TABLE pairing_codes (
    digest bytea PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    label text NOT NULL CHECK (char_length(label) BETWEEN 1 AND 80),
    expires_at timestamptz NOT NULL
);

CREATE TABLE devices (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    label text NOT NULL CHECK (char_length(label) BETWEEN 1 AND 80),
    platform text NOT NULL DEFAULT '' CHECK (char_length(platform) <= 40),
    token_digest bytea NOT NULL UNIQUE,
    created_at timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz,
    revoked_at timestamptz
);

CREATE TABLE projects (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    repo_url text NOT NULL DEFAULT '' CHECK (char_length(repo_url) <= 200),
    public boolean NOT NULL DEFAULT false,
    archived_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (id, user_id)
);

-- Minimized events. A repeated delivery with identical contents is one row; the same ID with other contents is
-- kept too, so the engine can see the conflict and trust neither.
CREATE TABLE events (
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    device_id uuid NOT NULL REFERENCES devices ON DELETE CASCADE,
    event_id uuid NOT NULL,
    digest bytea NOT NULL,
    occurred_at_ms bigint NOT NULL,
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    source_id text NOT NULL,
    event_type text NOT NULL,
    envelope jsonb NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (device_id, event_id, digest)
);
CREATE INDEX events_user_time ON events (user_id, occurred_at_ms);

-- Users whose ledger is out of date. "seq" moves on every new input, so a worker never clears newer work.
CREATE TABLE dirty_users (
    user_id uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    seq bigint NOT NULL DEFAULT 1,
    due_at timestamptz NOT NULL DEFAULT now()
);

-- Credit before this moment is final: raw events from before it may be gone, so its spans are carried forward.
CREATE TABLE retention (
    user_id uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    frozen_before_ms bigint NOT NULL
);

-- One row per computed revision of a person's ledger under one policy.
CREATE TABLE ledgers (
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    policy_id text NOT NULL,
    revision bigint NOT NULL,
    policy_digest text NOT NULL,
    engine_version text NOT NULL,
    content_digest bytea NOT NULL,
    ledger_digest text NOT NULL,
    cutoff_ms bigint NOT NULL,
    -- Per-project evidence status, findings, agent runtime and runs.
    detail jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, policy_id, revision)
);

CREATE TABLE current_ledgers (
    user_id uuid NOT NULL,
    policy_id text NOT NULL,
    revision bigint NOT NULL,
    as_of timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, policy_id),
    FOREIGN KEY (user_id, policy_id, revision) REFERENCES ledgers ON DELETE CASCADE
);

CREATE TABLE credit_spans (
    user_id uuid NOT NULL,
    policy_id text NOT NULL,
    revision bigint NOT NULL,
    project_id uuid NOT NULL,
    span int8range NOT NULL CHECK (NOT isempty(span) AND NOT lower_inf(span) AND NOT upper_inf(span)),
    kind text NOT NULL CHECK (kind IN ('direct', 'inferred', 'waiting_allowance', 'delegation_allowance')),
    reason text NOT NULL,
    FOREIGN KEY (user_id, policy_id, revision) REFERENCES ledgers ON DELETE CASCADE,
    -- Defence in depth behind the engine: one person's credited moments never overlap, across all projects.
    EXCLUDE USING gist (user_id WITH =, policy_id WITH =, revision WITH =, span WITH &&)
);
CREATE INDEX credit_spans_project ON credit_spans (user_id, policy_id, revision, project_id);

-- Programs allowed to read hours through OAuth.
CREATE TABLE oauth_apps (
    id uuid PRIMARY KEY,
    owner_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    redirect_uris text[] NOT NULL CHECK (cardinality(redirect_uris) BETWEEN 1 AND 10),
    secret_digest bytea,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE grants (
    id uuid PRIMARY KEY,
    app_id uuid NOT NULL REFERENCES oauth_apps ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    scopes text[] NOT NULL,
    -- NULL means every project, including later ones.
    project_ids uuid[],
    created_at timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz
);

CREATE TABLE oauth_codes (
    digest bytea PRIMARY KEY,
    grant_id uuid NOT NULL REFERENCES grants ON DELETE CASCADE,
    redirect_uri text NOT NULL,
    code_challenge text NOT NULL,
    expires_at timestamptz NOT NULL,
    used_at timestamptz
);

CREATE TABLE tokens (
    digest bytea PRIMARY KEY,
    grant_id uuid NOT NULL REFERENCES grants ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('access', 'refresh')),
    expires_at timestamptz NOT NULL,
    -- A refresh token is used once. Seeing it again means it was copied, and the grant is revoked.
    used_at timestamptz
);

-- A frozen figure a program can point to. It is a record of a computation, not a submission or approval.
CREATE TABLE measurements (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    grant_id uuid REFERENCES grants ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    from_ms bigint NOT NULL,
    to_ms bigint NOT NULL CHECK (to_ms > from_ms),
    policy_id text NOT NULL,
    revision bigint NOT NULL,
    response jsonb NOT NULL,
    idempotency_key text,
    request_digest bytea NOT NULL,
    superseded_notified boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    FOREIGN KEY (user_id, policy_id, revision) REFERENCES ledgers
);

-- One result per caller and idempotency key; calls without a key are always new.
CREATE UNIQUE INDEX measurements_idempotency ON measurements (user_id, coalesce(grant_id, '00000000-0000-0000-0000-000000000000'), idempotency_key)
    WHERE idempotency_key IS NOT NULL;

-- Where developer apps hear about changes. The secret is kept because each request is signed with it.
CREATE TABLE webhooks (
    id uuid PRIMARY KEY,
    app_id uuid NOT NULL REFERENCES oauth_apps ON DELETE CASCADE,
    url text NOT NULL CHECK (char_length(url) <= 500),
    secret bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE deliveries (
    id uuid PRIMARY KEY,
    webhook_id uuid NOT NULL REFERENCES webhooks ON DELETE CASCADE,
    -- Kept after account deletion so the app still hears its grant ended; the body holds no personal data.
    user_id uuid REFERENCES users ON DELETE SET NULL,
    event_type text NOT NULL,
    body jsonb NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    delivered_at timestamptz,
    dead_at timestamptz,
    last_status integer,
    last_error text,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX deliveries_due ON deliveries (next_attempt_at) WHERE delivered_at IS NULL AND dead_at IS NULL;
CREATE INDEX deliveries_webhook ON deliveries (webhook_id, created_at DESC);

-- Which deletion journal this database belongs to, so a restore can't run without it. At most one row.
CREATE TABLE deletion_journal (
    id uuid PRIMARY KEY,
    only_one boolean NOT NULL DEFAULT true UNIQUE CHECK (only_one)
);

CREATE TABLE access_log (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    grant_id uuid REFERENCES grants ON DELETE SET NULL,
    action text NOT NULL,
    project_id uuid,
    at timestamptz NOT NULL DEFAULT now()
);

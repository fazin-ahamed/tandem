CREATE TABLE development_jobs (
    id uuid PRIMARY KEY,
    manifest jsonb NOT NULL,
    manifest_digest text NOT NULL UNIQUE,
    state text NOT NULL DEFAULT 'queued'
        CHECK (state IN ('queued', 'running', 'completed', 'failed', 'cancelled')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 3),
    fence bigint NOT NULL DEFAULT 0 CHECK (fence >= 0),
    lease_until timestamptz,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    deadline timestamptz NOT NULL DEFAULT clock_timestamp() + interval '10 minutes',
    artifact jsonb,
    failure text CHECK (failure IN ('attempts_exhausted', 'deadline', 'runner_failed', 'invalid_artifact', 'sandbox_unavailable', 'runner_mismatch', 'timeout')),
    CHECK ((state = 'running') = (lease_until IS NOT NULL)),
    CHECK ((state = 'completed') = (artifact IS NOT NULL)),
    CHECK ((state = 'failed') = (failure IS NOT NULL))
);

CREATE INDEX development_jobs_pending ON development_jobs (created_at, id)
    WHERE state IN ('queued', 'running');

CREATE TABLE development_attempts (
    job_id uuid NOT NULL REFERENCES development_jobs(id),
    fence bigint NOT NULL,
    started_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    finished_at timestamptz,
    outcome text CHECK (outcome IN ('completed', 'failed', 'cancelled', 'lease_expired', 'deadline')),
    reserved_oracle_calls integer NOT NULL CHECK (reserved_oracle_calls BETWEEN 1 AND 40000),
    observed_oracle_calls integer CHECK (observed_oracle_calls >= 0 AND observed_oracle_calls <= reserved_oracle_calls),
    CHECK ((finished_at IS NOT NULL) = (outcome IS NOT NULL)),
    PRIMARY KEY (job_id, fence)
);

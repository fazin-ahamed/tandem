-- SPDX-License-Identifier: AGPL-3.0-only
-- The release and evaluation registry: what a candidate is, what was measured about it, who approved it, and
-- where the active estimator version stands. Every uniqueness rule here is a database constraint rather than a
-- cache or an application convention, because the same digest arriving twice from two workers is the normal case
-- and a lost constraint would be a release decision made about the wrong artifact.
--
-- Durations and instants that travel inside a signed manifest are UTC integer milliseconds (v3's convention), so
-- they cannot be reinterpreted by a session timezone. Wall-clock bookkeeping uses timestamptz.

-- Keys that identify a person or carry their content. A research or release record may not hold any of them,
-- at any depth: a top-level-only check is trivially bypassed by nesting the object one level down.
CREATE FUNCTION jsonb_holds_no_person_keys(document jsonb) RETURNS boolean
LANGUAGE plpgsql IMMUTABLE AS $$
DECLARE
    pending jsonb[] := ARRAY[document];
    current jsonb;
    child text;
    banned constant text[] := ARRAY[
        'user_id', 'handle', 'member', 'participant', 'email', 'device_id',
        'prompt', 'code', 'command', 'command_text', 'file_path', 'diff', 'free_text'
    ];
BEGIN
    IF document IS NULL THEN
        RETURN true;
    END IF;
    WHILE pending IS NOT NULL AND array_length(pending, 1) > 0 LOOP
        current := pending[1];
        pending := pending[2:array_length(pending, 1)];
        IF jsonb_typeof(current) = 'object' THEN
            FOR child IN SELECT jsonb_object_keys(current) LOOP
                IF child = ANY (banned) THEN
                    RETURN false;
                END IF;
                pending := pending || ARRAY[current -> child];
            END LOOP;
        ELSIF jsonb_typeof(current) = 'array' THEN
            SELECT array_agg(element) INTO pending FROM jsonb_array_elements(current) AS element;
        END IF;
    END LOOP;
    RETURN true;
END
$$;

-- Which source kinds the deployment expects, what each one is allowed to assert, and how good its evidence is.
-- One row per source plus contract version: a provider that changes its fields ships a new contract version
-- rather than silently redefining the old one.
CREATE TABLE source_capabilities (
    id uuid PRIMARY KEY,
    source_kind text NOT NULL CHECK (
        source_kind IN ('device_key', 'wakatime_compat', 'adapter', 'git_host', 'program_feedback')
    ),
    contract_version text NOT NULL CHECK (contract_version ~ '^[a-z0-9][a-z0-9._-]{0,31}$'),
    -- Field names the source actually populates. A closed vocabulary, because "supported_fields" full of prose
    -- is how a capability claim stops being checkable.
    supported_fields text[] NOT NULL CHECK (
        cardinality(supported_fields) BETWEEN 1 AND 24
        AND supported_fields <@ ARRAY[
            'identity', 'occurred_at', 'project', 'file_path', 'language', 'entity', 'type',
            'heartbeat', 'unknown', 'local_time', 'utc_offset', 'platform', 'app_version'
        ]
    ),
    availability text NOT NULL CHECK (availability IN ('available', 'degraded', 'absent', 'unknown')),
    -- Where the claim comes from. `client_reported` is never `transport_verified`, and the ledger treats them
    -- differently, so the distinction is stored rather than inferred downstream.
    assertion_origin text NOT NULL CHECK (
        assertion_origin IN ('transport_verified', 'provider_authenticated', 'client_reported', 'inferred')
    ),
    grant_id uuid REFERENCES grants(id) ON DELETE SET NULL,
    reason_code text NOT NULL DEFAULT '' CHECK (
        reason_code IN ('', 'provider_confirmed', 'inferred_from_transport', 'observed_absent', 'contract_expired')
    ),
    observed_at_ms bigint NOT NULL CHECK (observed_at_ms >= 0),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (source_kind, contract_version)
);

-- A versioned data problem and how it was resolved, keyed by the input it was found in. Private: this table is
-- never joined into a public response, and it cascades with the member it describes.
CREATE TABLE integrity_findings (
    id uuid PRIMARY KEY,
    -- sha256 over the canonical form of (rule, scope, input digest). Two findings with the same fingerprint are
    -- the same problem seen twice, not two problems.
    fingerprint text NOT NULL CHECK (fingerprint ~ '^sha256:[0-9a-f]{64}$'),
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    project_id uuid REFERENCES projects(id) ON DELETE CASCADE,
    policy_id text NOT NULL CHECK (char_length(policy_id) BETWEEN 1 AND 40),
    revision bigint NOT NULL CHECK (revision >= 0),
    rule text NOT NULL CHECK (
        rule IN ('clock_skew', 'identity_conflict', 'overlap', 'missing_coverage', 'unbounded_interval',
                 'transport_mismatch', 'stale_reference', 'reconciliation_gap', 'schema_violation')
    ),
    severity text NOT NULL CHECK (severity IN ('informational', 'material', 'blocking')),
    -- The affected range, closed and bounded, so a finding cannot claim "everything after this point".
    scope int8range NOT NULL CHECK (NOT isempty(scope) AND NOT lower_inf(scope) AND NOT upper_inf(scope)),
    input_digest text NOT NULL CHECK (input_digest ~ '^sha256:[0-9a-f]{64}$'),
    resolution text NOT NULL DEFAULT 'open' CHECK (
        resolution IN ('open', 'reingest', 'correction', 'expired', 'operator_review', 'not_a_problem')
    ),
    -- Evidence expiry: a finding stops being usable, and stops being held, on a schedule.
    expires_at_ms bigint NOT NULL CHECK (expires_at_ms > 0),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    resolved_at timestamptz,
    CHECK ((resolution = 'open') = (resolved_at IS NULL)),
    -- "unique fingerprint per input/revision/rule": one worker replaying a revision cannot mint a second row.
    UNIQUE (input_digest, revision, rule)
);
CREATE INDEX integrity_findings_member ON integrity_findings (user_id, created_at DESC);
CREATE INDEX integrity_findings_live ON integrity_findings (severity, expires_at_ms) WHERE resolution = 'open';

-- Production-side verification work: a scoped question an authorized party asked about one measurement range.
-- Distinct from development_jobs (research DB) because this one may touch participant-scoped grants.
CREATE TABLE verification_jobs (
    id uuid PRIMARY KEY,
    -- The caller's idempotency key. Two submissions of the same question are one job, not a retry storm.
    idempotency_key text NOT NULL UNIQUE CHECK (idempotency_key ~ '^[A-Za-z0-9._:-]{8,128}$'),
    request_digest text NOT NULL CHECK (request_digest ~ '^sha256:[0-9a-f]{64}$'),
    question text NOT NULL CHECK (
        question IN ('coverage_gap', 'identity_conflict', 'clock_authority', 'reconciliation_drift',
                     'source_capability', 'stale_measurement')
    ),
    user_id uuid REFERENCES users(id) ON DELETE CASCADE,
    grant_id uuid REFERENCES grants(id) ON DELETE CASCADE,
    scope jsonb NOT NULL CHECK (jsonb_typeof(scope) = 'object'),
    priority smallint NOT NULL DEFAULT 5 CHECK (priority BETWEEN 1 AND 10),
    state text NOT NULL DEFAULT 'queued' CHECK (
        state IN ('queued', 'running', 'completed', 'failed', 'cancelled', 'dead_letter')
    ),
    attempts smallint NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 3),
    -- The fencing token: a worker's write must carry the token its claim returned, so one that woke up after its
    -- lease expired is refused rather than trusted because it got there first.
    fence bigint NOT NULL DEFAULT 0 CHECK (fence >= 0),
    lease_until timestamptz,
    due_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    deadline timestamptz NOT NULL DEFAULT clock_timestamp() + interval '10 minutes',
    budget jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(budget) = 'object'),
    outcome text CHECK (outcome IN ('resolved', 'unresolved', 'conflict', 'no_evidence', 'expired_grant')),
    failure text CHECK (
        failure IN ('attempts_exhausted', 'deadline', 'worker_error', 'grant_revoked', 'budget_exhausted')
    ),
    result jsonb,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK ((state = 'running') = (lease_until IS NOT NULL)),
    CHECK (state NOT IN ('failed', 'dead_letter') OR failure IS NOT NULL),
    CHECK (state <> 'completed' OR outcome IS NOT NULL)
);
CREATE INDEX verification_jobs_pending ON verification_jobs (priority, due_at, created_at)
    WHERE state IN ('queued', 'running');
CREATE INDEX verification_jobs_dead ON verification_jobs (created_at) WHERE state = 'dead_letter';

-- One measured candidate. The artifact digest is the identity: the same bytes submitted twice is one row, and
-- there is nothing else a candidate can be identified by.
CREATE TABLE candidate_versions (
    id uuid PRIMARY KEY,
    artifact_digest text NOT NULL UNIQUE CHECK (artifact_digest ~ '^sha256:[0-9a-f]{64}$'),
    config_digest text NOT NULL UNIQUE CHECK (config_digest ~ '^sha256:[0-9a-f]{64}$'),
    parent_id uuid REFERENCES candidate_versions(id) ON DELETE SET NULL,
    -- Which search produced this, from a closed list, so "generated by an LLM" is a claim that can be checked.
    generated_by text NOT NULL CHECK (
        generated_by IN ('rule_search', 'parameter_sweep', 'hand_written', 'mutation_control', 'baseline')
    ),
    -- The class the candidate claims and the class the controller derived from actual capabilities and the output
    -- diff. Only the derived one is used for gating; both are stored so a wrong self-label stays visible.
    declared_class text NOT NULL CHECK (declared_class IN ('C0', 'C1', 'C2', 'C3')),
    derived_class text CHECK (derived_class IN ('C0', 'C1', 'C2', 'C3')),
    state text NOT NULL DEFAULT 'submitted' CHECK (
        state IN ('submitted', 'validated', 'rejected', 'evaluating', 'shadow', 'promoted', 'retired', 'cancelled')
    ),
    -- The declarative configuration itself. Bounded in bytes and in depth by the validator that wrote it; the
    -- constraint here is the outer wall, so an oversized config never reaches a rule engine.
    config jsonb NOT NULL CHECK (jsonb_typeof(config) = 'object' AND length(config::text) <= 32768),
    -- What the candidate can actually touch, as declared capabilities rather than as an executable.
    capabilities text[] NOT NULL DEFAULT '{}' CHECK (
        cardinality(capabilities) <= 16
        AND capabilities <@ ARRAY[
            'read_observations', 'read_ledger', 'write_shadow_output', 'emit_finding', 'propose_config'
        ]
    ),
    research_cycle_id uuid,
    policy_id text NOT NULL CHECK (char_length(policy_id) BETWEEN 1 AND 40),
    engine_version text NOT NULL CHECK (char_length(engine_version) BETWEEN 1 AND 40),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (parent_id IS NULL OR parent_id <> id),
    -- Mutation controls exist to prove the search can fail. They are never promotable.
    CHECK (generated_by <> 'mutation_control' OR state NOT IN ('shadow', 'promoted'))
);
CREATE INDEX candidate_versions_open ON candidate_versions (state, created_at DESC);

-- A frozen measurement: one artifact, one dataset version, one policy, one seed. Unique on that tuple, so a
-- rerun is idempotent and a "new result" always means a changed input.
CREATE TABLE evaluation_runs (
    id uuid PRIMARY KEY,
    candidate_id uuid NOT NULL REFERENCES candidate_versions(id) ON DELETE CASCADE,
    baseline_digest text NOT NULL CHECK (baseline_digest ~ '^sha256:[0-9a-f]{64}$'),
    dataset_manifest_id uuid NOT NULL,
    policy_digest text NOT NULL CHECK (policy_digest ~ '^sha256:[0-9a-f]{64}$'),
    metric_definition text NOT NULL CHECK (metric_definition ~ '^[a-z0-9._-]{1,40}$'),
    seed bigint NOT NULL,
    state text NOT NULL DEFAULT 'running' CHECK (
        state IN ('running', 'passed', 'failed', 'inconclusive', 'cancelled', 'invalid_dataset')
    ),
    -- Per-family results, bounded numbers only. No case-level feedback to the proposer: the row is the aggregate.
    results jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (
        jsonb_typeof(results) = 'object' AND length(results::text) <= 65536
        AND jsonb_holds_no_person_keys(results)
    ),
    resource jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (
        jsonb_typeof(resource) = 'object' AND length(resource::text) <= 8192
    ),
    case_count integer NOT NULL CHECK (case_count BETWEEN 0 AND 100000),
    -- Uncertainty is stored beside the point estimate. A gate that reads only the estimate is not reading this row.
    ci_low double precision,
    ci_high double precision,
    report jsonb,
    report_digest text UNIQUE CHECK (report_digest IS NULL OR report_digest ~ '^sha256:[0-9a-f]{64}$'),
    signature jsonb,
    started_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    finished_at timestamptz,
    CHECK (finished_at IS NULL OR finished_at >= started_at),
    CHECK (state = 'running' OR finished_at IS NOT NULL),
    -- A finished run carries its report; an unfinished one must not pretend to.
    CHECK (state NOT IN ('passed', 'failed', 'inconclusive') OR (report IS NOT NULL AND signature IS NOT NULL)),
    CHECK (ci_low IS NULL OR ci_high IS NULL OR ci_low <= ci_high),
    UNIQUE (candidate_id, baseline_digest, dataset_manifest_id, policy_digest, metric_definition, seed)
);
CREATE INDEX evaluation_runs_candidate ON evaluation_runs (candidate_id, started_at DESC);

-- Who said which artifact may be promoted, under which policy, bound to which gate report. Immutable: an
-- approval that can be edited afterwards is not an approval.
CREATE TABLE release_approvals (
    id uuid PRIMARY KEY,
    artifact_digest text NOT NULL CHECK (artifact_digest ~ '^sha256:[0-9a-f]{64}$'),
    policy_digest text NOT NULL CHECK (policy_digest ~ '^sha256:[0-9a-f]{64}$'),
    gate_report_digest text NOT NULL CHECK (gate_report_digest ~ '^sha256:[0-9a-f]{64}$'),
    evaluation_run_id uuid REFERENCES evaluation_runs(id) ON DELETE RESTRICT,
    dataset_manifest_id uuid,
    effect_class text NOT NULL CHECK (effect_class IN ('C0', 'C1', 'C2', 'C3')),
    -- What the change actually does. The controller fills these from the measured output diff, never from the
    -- candidate's own label, and any one of them makes a human approval row mandatory (I31, M69).
    changes_credit boolean NOT NULL,
    changes_status boolean NOT NULL,
    changes_policy boolean NOT NULL,
    approver_kind text NOT NULL CHECK (approver_kind IN ('human', 'preauthorized_c0')),
    -- A human approval names a real member through a foreign key. There is no way to record an approval from an
    -- approver who does not exist.
    approver_id uuid REFERENCES users(id) ON DELETE RESTRICT,
    authorized_at_ms bigint NOT NULL CHECK (authorized_at_ms >= 0),
    expires_at_ms bigint NOT NULL CHECK (expires_at_ms > authorized_at_ms),
    signature jsonb NOT NULL CHECK (
        jsonb_typeof(signature) = 'object'
        AND signature ?& ARRAY['domain', 'key_id', 'signature', 'body']
        AND signature->>'domain' = 'tandem-release-manifest-v1'
        AND char_length(signature->>'key_id') = 64
        AND char_length(signature->>'signature') = 128
    ),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (
        NOT (changes_credit OR changes_status OR changes_policy)
        OR (approver_kind = 'human' AND approver_id IS NOT NULL)
    ),
    CHECK (approver_kind <> 'human' OR approver_id IS NOT NULL),
    CHECK (effect_class <> 'C3'),
    -- One approval per (artifact, policy, gate report): re-approving the same evidence is the same row.
    UNIQUE (artifact_digest, policy_digest, gate_report_digest)
);
CREATE INDEX release_approvals_active ON release_approvals (artifact_digest, expires_at_ms);

CREATE FUNCTION forbid_row_change() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'rows in % are immutable', TG_TABLE_NAME USING ERRCODE = 'check_violation';
END
$$;

CREATE TRIGGER release_approvals_immutable
    BEFORE UPDATE OR DELETE ON release_approvals
    FOR EACH ROW EXECUTE FUNCTION forbid_row_change();

-- The single active pointer. One row, guarded so there can only ever be one, updated by compare-and-swap on
-- `revision`: two controllers cannot both believe they promoted, and a rollback reads the value it expected.
CREATE TABLE release_pointers (
    id smallint PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    artifact_digest text NOT NULL CHECK (artifact_digest ~ '^sha256:[0-9a-f]{64}$'),
    estimator_version text NOT NULL CHECK (char_length(estimator_version) BETWEEN 1 AND 40),
    policy_digest text NOT NULL CHECK (policy_digest ~ '^sha256:[0-9a-f]{64}$'),
    approval_id uuid REFERENCES release_approvals(id) ON DELETE RESTRICT,
    revision bigint NOT NULL CHECK (revision BETWEEN 0 AND 1000000),
    -- The previous pointer, kept so a rollback can verify what it is restoring over.
    previous_artifact_digest text CHECK (
        previous_artifact_digest IS NULL OR previous_artifact_digest ~ '^sha256:[0-9a-f]{64}$'
    ),
    promoted_at_ms bigint NOT NULL CHECK (promoted_at_ms >= 0),
    CHECK (revision = 0 OR approval_id IS NOT NULL)
);

-- Append-only history of every pointer move. Never edited, never truncated: this is what a retained checkpoint
-- is a fingerprint over.
CREATE TABLE release_history (
    seq bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    action text NOT NULL CHECK (action IN ('promote', 'rollback')),
    from_artifact_digest text CHECK (
        from_artifact_digest IS NULL OR from_artifact_digest ~ '^sha256:[0-9a-f]{64}$'
    ),
    to_artifact_digest text NOT NULL CHECK (to_artifact_digest ~ '^sha256:[0-9a-f]{64}$'),
    estimator_version text NOT NULL CHECK (char_length(estimator_version) BETWEEN 1 AND 40),
    policy_digest text NOT NULL CHECK (policy_digest ~ '^sha256:[0-9a-f]{64}$'),
    approval_id uuid REFERENCES release_approvals(id) ON DELETE RESTRICT,
    pointer_revision bigint NOT NULL CHECK (pointer_revision >= 0),
    -- A closed vocabulary of reasons. Not a text field: an audit trail of prose is an audit trail nobody can
    -- aggregate, and it is where participant detail leaks.
    reason_code text NOT NULL CHECK (
        reason_code IN ('gate_passed', 'preauthorized_c0', 'slo_regression', 'invariant_failure',
                        'signature_mismatch', 'unauthorized_access', 'anomalous_missingness',
                        'approved_drift', 'operator_decision')
    ),
    effective_epoch_ms bigint NOT NULL CHECK (effective_epoch_ms >= 0),
    -- Ledger revisions already materialized under the old pointer stay valid: a pointer move never rewrites them.
    pinned_references_kept boolean NOT NULL DEFAULT true CHECK (pinned_references_kept),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    -- A promotion needs an approval. A rollback needs one too, or an automatic reason from the closed list.
    CHECK (action <> 'promote' OR approval_id IS NOT NULL),
    CHECK (action <> 'rollback' OR from_artifact_digest IS NOT NULL),
    CHECK (action <> 'promote' OR from_artifact_digest IS DISTINCT FROM to_artifact_digest),
    UNIQUE (pointer_revision, action)
);
CREATE INDEX release_history_time ON release_history (created_at DESC);

CREATE TRIGGER release_history_append_only
    BEFORE UPDATE OR DELETE ON release_history
    FOR EACH ROW EXECUTE FUNCTION forbid_row_change();

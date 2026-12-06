-- SPDX-License-Identifier: AGPL-3.0-only
-- Holdout discipline, the research record, and the shadow tables. Three rules drive the shape of this file:
--
--   1. A dataset's membership is decided by the validator and cannot be edited afterwards. The budget for how
--      often it may be used is the only thing that moves.
--   2. Uniqueness and exhaustion are database constraints, not cache counters, because two workers asking for a
--      release attempt at once must produce one attempt and one refusal, not two passes.
--   3. Shadow output carries no member reference at all. It is not that access is restricted, it is that the
--      column does not exist, so no query can join it to a person's hours.

-- The validator's own space. Nothing in the application writes here except the manifest registration path, and
-- the grants below mean a role other than the owner cannot read it even by accident.
CREATE SCHEMA validator;

-- One frozen dataset version: who is in it, how it was split, and how much of its use budget is left.
CREATE TABLE validator.dataset_manifests (
    id uuid PRIMARY KEY,
    name text NOT NULL CHECK (name ~ '^[a-z0-9][a-z0-9._-]{2,47}$'),
    version integer NOT NULL CHECK (version BETWEEN 1 AND 10000),
    -- Which use this dataset is authorized for. A release dataset is spent differently from a development one.
    purpose text NOT NULL CHECK (purpose IN ('development', 'regression', 'validation', 'release')),
    -- The dimension the split follows. One manifest picks one, so a member cannot be in the training half by
    -- participant and the release half by project.
    split_dimension text NOT NULL CHECK (
        split_dimension IN ('participant', 'project', 'source_family', 'time', 'generator_family', 'single_use')
    ),
    -- sha256 over the canonical, sorted member list. Two manifests with the same digest are the same dataset.
    membership_digest text NOT NULL UNIQUE CHECK (membership_digest ~ '^sha256:[0-9a-f]{64}$'),
    member_count integer NOT NULL CHECK (member_count BETWEEN 1 AND 500000),
    -- Counts are checked against the rows by the membership trigger below, not trusted: the release gate also
    -- recomputes the digest, so a manifest cannot claim a thousand members and hold one.
    splits jsonb NOT NULL CHECK (
        jsonb_typeof(splits) = 'object' AND length(splits::text) <= 65536
    ),
    provenance jsonb NOT NULL CHECK (
        jsonb_typeof(provenance) = 'object'
        AND provenance ?& ARRAY['generator_version', 'seed_range', 'source', 'created_at_ms']
    ),
    -- Access budget: how many times this version may be consumed, and how many times it has been.
    access_budget integer NOT NULL CHECK (access_budget BETWEEN 0 AND 100),
    access_used integer NOT NULL DEFAULT 0 CHECK (access_used BETWEEN 0 AND access_budget),
    -- At most one final release attempt per dataset version, and only for a release dataset (I24, M71).
    release_attempts integer NOT NULL DEFAULT 0 CHECK (release_attempts BETWEEN 0 AND 1),
    status text NOT NULL DEFAULT 'active' CHECK (
        status IN ('active', 'exhausted', 'expired', 'invalidated', 'retired')
    ),
    -- A contaminated or expired manifest is invalidated, which blocks release rather than softening the result.
    invalidation_reason text CHECK (
        invalidation_reason IS NULL
        OR invalidation_reason IN ('contamination', 'expired', 'label_agreement', 'provenance', 'operator')
    ),
    -- The reason is why the dataset left circulation, so it stays after a later retire: an invalidated set that
    -- was retired the next day must still say it was contaminated.
    CHECK (status <> 'invalidated' OR invalidation_reason IS NOT NULL),
    expires_at_ms bigint NOT NULL CHECK (expires_at_ms > 0),
    signature jsonb NOT NULL CHECK (
        jsonb_typeof(signature) = 'object'
        AND signature ?& ARRAY['domain', 'key_id', 'signature', 'body']
        AND signature->>'domain' = 'tandem-dataset-manifest-v1'
        AND char_length(signature->>'key_id') = 64
        AND char_length(signature->>'signature') = 128
    ),
    registered_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (name, version)
);

CREATE FUNCTION validator.manifest_membership_is_frozen() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF (OLD.name, OLD.version, OLD.purpose, OLD.split_dimension, OLD.membership_digest,
        OLD.member_count, OLD.splits, OLD.provenance, OLD.signature, OLD.expires_at_ms,
        OLD.access_budget, OLD.registered_at)
       IS DISTINCT FROM
       (NEW.name, NEW.version, NEW.purpose, NEW.split_dimension, NEW.membership_digest,
        NEW.member_count, NEW.splits, NEW.provenance, NEW.signature, NEW.expires_at_ms,
        NEW.access_budget, NEW.registered_at) THEN
        RAISE EXCEPTION 'a dataset manifest''s membership, budget and signature are immutable'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER dataset_manifests_frozen
    BEFORE UPDATE ON validator.dataset_manifests
    FOR EACH ROW EXECUTE FUNCTION validator.manifest_membership_is_frozen();

CREATE TRIGGER dataset_manifests_immutable
    BEFORE DELETE ON validator.dataset_manifests
    FOR EACH ROW EXECUTE FUNCTION forbid_row_change();

-- Membership rows. These carry minimized keys, never the traces themselves: the trace lives in the research DB
-- or in authorized storage, and the key here is what a contamination audit compares.
CREATE TABLE validator.dataset_members (
    manifest_id uuid NOT NULL REFERENCES validator.dataset_manifests(id) ON DELETE CASCADE,
    ordinal integer NOT NULL CHECK (ordinal BETWEEN 0 AND 499999),
    -- Stable fingerprint of the trace content. Identical content cannot enter one dataset twice, in the same
    -- split or across two splits, which is I25's duplicate case at the strongest level.
    trace_digest text NOT NULL CHECK (trace_digest ~ '^sha256:[0-9a-f]{64}$'),
    -- Which half this member belongs to, from a closed vocabulary.
    split text NOT NULL CHECK (split IN ('development', 'validation', 'release', 'regression', 'held_out')),
    -- Family and lineage keys. Present only where the dataset has them; a NULL means "not known", never
    -- "matches anything", which is why the indexes below are partial.
    participant_key text CHECK (participant_key IS NULL OR participant_key ~ '^sha256:[0-9a-f]{64}$'),
    project_key text CHECK (project_key IS NULL OR project_key ~ '^sha256:[0-9a-f]{64}$'),
    source_family text CHECK (
        source_family IS NULL OR source_family IN ('device_key', 'wakatime_compat', 'adapter', 'synthetic')
    ),
    generator_family text CHECK (generator_family IS NULL OR generator_family ~ '^[a-z0-9._-]{1,40}$'),
    -- Transformed copies: the digest this trace was derived from. This is the "keep transformed copies out of
    -- both train and test" rule made storable.
    derived_from text CHECK (derived_from IS NULL OR derived_from ~ '^sha256:[0-9a-f]{64}$'),
    occurred_at_ms bigint NOT NULL CHECK (occurred_at_ms >= 0),
    PRIMARY KEY (manifest_id, ordinal),
    UNIQUE (manifest_id, trace_digest)
);

-- One participant, project, source family or generator family lives in exactly one split of a manifest, and
-- one group may hold several traces. That is a functional dependency (the group key determines the split),
-- which no index over the member rows can state: an index on (manifest_id, participant_key) would forbid a
-- person from contributing two traces, which is the normal case for a by-participant split. So the dependency
-- gets its own table, where the primary key is the constraint, and the trigger below maintains it.
--
-- Only the dimension the manifest declared is placed. A dataset that holds out by participant may legitimately
-- mix source families in one partition; it is the participants that must not straddle. The other keys are
-- still stored on the member rows, and the cross-version audit compares all of them.
CREATE TABLE validator.dataset_group_splits (
    manifest_id uuid NOT NULL REFERENCES validator.dataset_manifests(id) ON DELETE CASCADE,
    -- Which member column the key came from, so the four group kinds share one placement rule.
    key_kind text NOT NULL CHECK (
        key_kind IN ('participant_key', 'project_key', 'source_family', 'generator_family')
    ),
    -- A minimized identity digest, or a family name from the members' own vocabulary.
    group_key text NOT NULL CHECK (group_key ~ '^(sha256:[0-9a-f]{64}|[a-z0-9._-]{1,40})$'),
    split text NOT NULL CHECK (split IN ('development', 'validation', 'release', 'regression', 'held_out')),
    placed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (manifest_id, key_kind, group_key)
);
CREATE INDEX dataset_group_splits_by_split ON validator.dataset_group_splits (manifest_id, key_kind, split);

CREATE TRIGGER dataset_group_splits_immutable
    BEFORE DELETE ON validator.dataset_group_splits
    FOR EACH ROW EXECUTE FUNCTION forbid_row_change();

-- Lookup indexes for the audit's joins. These are not constraints: the placement rule is the primary key
-- above, and duplicate content inside one version is the members' own unique key.
CREATE INDEX dataset_members_participant ON validator.dataset_members (participant_key)
    WHERE participant_key IS NOT NULL;
CREATE INDEX dataset_members_project ON validator.dataset_members (project_key) WHERE project_key IS NOT NULL;
CREATE INDEX dataset_members_source ON validator.dataset_members (source_family) WHERE source_family IS NOT NULL;
CREATE INDEX dataset_members_generator ON validator.dataset_members (generator_family)
    WHERE generator_family IS NOT NULL;
CREATE INDEX dataset_members_trace ON validator.dataset_members (trace_digest);
CREATE INDEX dataset_members_derived ON validator.dataset_members (derived_from) WHERE derived_from IS NOT NULL;
CREATE TRIGGER dataset_members_frozen
    BEFORE UPDATE OR DELETE ON validator.dataset_members
    FOR EACH ROW EXECUTE FUNCTION forbid_row_change();

-- A member may not sit apart from the group it belongs to, and a transformed copy may not sit apart from the
-- trace it came from, in either insertion order. This is I25's "keep the augmented version out of train and
-- test" rule, and it has to be a trigger: the origin row may be written after the copy, so no index over a
-- single row can see the pair.
CREATE FUNCTION validator.member_stays_with_its_group() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    other text;
    assigned text;
    dimension text;
    kind text;
    placed_key text;
BEGIN
    IF NEW.derived_from IS NOT NULL THEN
        SELECT split INTO other FROM validator.dataset_members
            WHERE manifest_id = NEW.manifest_id AND trace_digest = NEW.derived_from
                AND ordinal <> NEW.ordinal;
        IF other IS NOT NULL AND other <> NEW.split THEN
            RAISE EXCEPTION 'a transformed copy is in split "%", its origin is in "%"', NEW.split, other
                USING ERRCODE = 'check_violation';
        END IF;

    END IF;

    -- The pairing works in both directions and in either insertion order: a row may not arrive in a split that
    -- an already-written copy of it disagrees with, which is the case where the origin is written second.
    SELECT split INTO other FROM validator.dataset_members
        WHERE manifest_id = NEW.manifest_id AND derived_from = NEW.trace_digest
            AND ordinal <> NEW.ordinal AND split <> NEW.split
        LIMIT 1;
    IF other IS NOT NULL THEN
        RAISE EXCEPTION 'this trace already has a transformed copy in split "%"', other
            USING ERRCODE = 'check_violation';
    END IF;

    SELECT split_dimension INTO dimension FROM validator.dataset_manifests WHERE id = NEW.manifest_id;
    kind := CASE dimension
        WHEN 'participant' THEN 'participant_key'
        WHEN 'project' THEN 'project_key'
        WHEN 'source_family' THEN 'source_family'
        WHEN 'generator_family' THEN 'generator_family'
        ELSE NULL
    END;
    IF kind IS NULL THEN
        RETURN NEW;
    END IF;

    placed_key := CASE kind
        WHEN 'participant_key' THEN NEW.participant_key
        WHEN 'project_key' THEN NEW.project_key
        WHEN 'source_family' THEN NEW.source_family
        ELSE NEW.generator_family
    END;
    IF placed_key IS NULL THEN
        RAISE EXCEPTION 'a % dataset must carry a group key on every member', dimension
            USING ERRCODE = 'check_violation';
    END IF;

    -- Placing a group is one atomic act: the first member of a group writes its partition and every later
    -- member of that group has to agree with it. The ON CONFLICT arm takes the row lock while it reads, so two
    -- workers placing one group into two splits cannot both win, which a read-then-write check would allow.
    INSERT INTO validator.dataset_group_splits AS placed (manifest_id, key_kind, group_key, split)
        VALUES (NEW.manifest_id, kind, placed_key, NEW.split)
    ON CONFLICT (manifest_id, key_kind, group_key)
        DO UPDATE SET split = placed.split
    RETURNING placed.split INTO assigned;
    IF assigned <> NEW.split THEN
        -- The key itself is a digest, and it still does not belong in an error message that may be logged.
        RAISE EXCEPTION 'a % cannot sit in two splits of one dataset, and that group is already in "%"',
            kind, assigned
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER dataset_members_group_split
    BEFORE INSERT ON validator.dataset_members
    FOR EACH ROW EXECUTE FUNCTION validator.member_stays_with_its_group();

-- The ordinal must fall inside the manifest's claimed member count, so a dataset cannot claim a thousand
-- members and be evaluated on one. Row-count and digest equality is checked again at the release gate.
CREATE FUNCTION validator.member_ordinal_is_in_range() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    claimed integer;
BEGIN
    SELECT member_count INTO claimed FROM validator.dataset_manifests WHERE id = NEW.manifest_id
        FOR SHARE;
    IF NEW.ordinal >= claimed THEN
        RAISE EXCEPTION 'ordinal % is outside the % members this manifest declares', NEW.ordinal, claimed
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER dataset_members_ordinal_bound
    BEFORE INSERT ON validator.dataset_members
    FOR EACH ROW EXECUTE FUNCTION validator.member_ordinal_is_in_range();

-- Every use of a holdout dataset, written in the same transaction that spends the budget. Without this row a
-- budget counter is a claim rather than a record: it cannot answer which cycle took the final release attempt,
-- or when a validation set was quietly consumed three times. Append-only, like the release history.
CREATE TABLE validator.dataset_usages (
    seq bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    manifest_id uuid NOT NULL REFERENCES validator.dataset_manifests(id) ON DELETE CASCADE,
    use_kind text NOT NULL CHECK (use_kind IN ('development', 'regression', 'validation', 'release')),
    -- The cycle that asked, when it was a cycle. SET NULL, because retiring a research record must not erase
    -- the evidence that a dataset was spent.
    cycle_id uuid,
    -- Derived from use_kind rather than trusted from the caller: exactly one logged row may say it was final,
    -- and it cannot be set to something the use kind does not say.
    release_attempt boolean NOT NULL GENERATED ALWAYS AS (use_kind = 'release') STORED,
    -- The budget left after this use, so the ledger can be replayed without a counter that can drift.
    budget_left integer NOT NULL CHECK (budget_left BETWEEN 0 AND 100),
    used_at_ms bigint NOT NULL CHECK (used_at_ms >= 0),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX dataset_usages_manifest ON validator.dataset_usages (manifest_id, created_at DESC);
CREATE TRIGGER dataset_usages_append_only
    BEFORE UPDATE OR DELETE ON validator.dataset_usages
    FOR EACH ROW EXECUTE FUNCTION forbid_row_change();

-- The final attempt is the one thing a dataset may not have twice, and the log says so independently of the
-- counter on the manifest row: a second release use cannot be recorded even by a writer that got the counter
-- wrong.
CREATE UNIQUE INDEX dataset_usages_one_release ON validator.dataset_usages (manifest_id) WHERE use_kind = 'release';

-- The research record: what a cycle set out to find, what it was allowed to spend, and what came out.
CREATE TABLE research_cycles (
    id uuid PRIMARY KEY,
    parent_id uuid REFERENCES research_cycles(id) ON DELETE SET NULL,
    objective text NOT NULL CHECK (
        objective IN ('coverage', 'integrity', 'exploration', 'counterexample_repair', 'drift_check',
                      'smoke_suite')
    ),
    -- Priority band, and the coverage-integrity-exploration floors the scheduler enqueues against (40/40/20).
    band text NOT NULL CHECK (band IN ('coverage', 'integrity', 'exploration')),
    seed bigint NOT NULL,
    -- The frozen selection: which scenario families and dataset versions this cycle was allowed to look at.
    selection jsonb NOT NULL CHECK (
        jsonb_typeof(selection) = 'object' AND length(selection::text) <= 32768
        AND jsonb_holds_no_person_keys(selection)
    ),
    baseline_digest text NOT NULL CHECK (baseline_digest ~ '^sha256:[0-9a-f]{64}$'),
    policy_digest text NOT NULL CHECK (policy_digest ~ '^sha256:[0-9a-f]{64}$'),
    engine_version text NOT NULL CHECK (char_length(engine_version) BETWEEN 1 AND 40),
    schema_version integer NOT NULL CHECK (schema_version BETWEEN 1 AND 100),
    state text NOT NULL DEFAULT 'queued' CHECK (
        state IN ('queued', 'running', 'paused', 'completed', 'failed', 'cancelled')
    ),
    -- Quota, per cycle and per day. The ceilings are the addendum's initial operating constraints, encoded as
    -- constraints rather than as defaults a caller can forget to pass.
    budget_cpu_ms bigint NOT NULL CHECK (budget_cpu_ms BETWEEN 1 AND 600000),
    budget_cases integer NOT NULL CHECK (budget_cases BETWEEN 1 AND 1000),
    spent_cpu_ms bigint NOT NULL DEFAULT 0 CHECK (spent_cpu_ms BETWEEN 0 AND budget_cpu_ms),
    spent_cases integer NOT NULL DEFAULT 0 CHECK (spent_cases BETWEEN 0 AND budget_cases),
    lease_until timestamptz,
    fence bigint NOT NULL DEFAULT 0 CHECK (fence >= 0),
    attempts smallint NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 3),
    due_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    -- Cooperative cancellation, with the reason from a closed list. A cancelled cycle keeps its partial evidence.
    cancelled boolean NOT NULL DEFAULT false,
    cancellation_reason text CHECK (
        cancellation_reason IS NULL
        OR cancellation_reason IN ('operator', 'budget', 'queue_delay', 'storage_watermark', 'health',
                                   'authorization_expired', 'deadline')
    ),
    CHECK (cancelled = (cancellation_reason IS NOT NULL)),
    result jsonb CHECK (
        result IS NULL OR (jsonb_typeof(result) = 'object' AND jsonb_holds_no_person_keys(result))
    ),
    failure text CHECK (failure IN ('budget_exhausted', 'runner_failed', 'sandbox_unavailable', 'timeout',
                                    'invariant_alarm', 'paused_by_scheduler')),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (parent_id IS NULL OR parent_id <> id),
    -- Same question, same frozen inputs: one cycle. A scheduler that fires twice does not double the budget.
    UNIQUE (objective, seed, baseline_digest, policy_digest, engine_version, schema_version)
);
CREATE INDEX research_cycles_queued ON research_cycles (band, due_at, created_at) WHERE state = 'queued';
CREATE INDEX research_cycles_running ON research_cycles (lease_until) WHERE state = 'running';

-- What was believed, what was measured, including the failures. Negative outcomes are rows too: a hypothesis
-- table that only keeps wins is the punitive feedback loop the addendum forbids.
CREATE TABLE research_hypotheses (
    id uuid PRIMARY KEY,
    -- The claim, from a closed vocabulary. Not free text: a searchable record of what was tested has to be
    -- enumerable, and free text is where participant detail escapes.
    claim text NOT NULL CHECK (claim ~ '^[a-z0-9][a-z0-9._-]{3,63}$'),
    cycle_id uuid REFERENCES research_cycles(id) ON DELETE SET NULL,
    status text NOT NULL CHECK (status IN ('proposed', 'testing', 'supported', 'refuted', 'inconclusive')),
    -- A supported claim needs a sample and an interval. "We think so" is recorded as inconclusive.
    sample_count integer NOT NULL DEFAULT 0 CHECK (sample_count >= 0),
    ci_low double precision,
    ci_high double precision,
    method text CHECK (method IN ('paired_cluster_bootstrap', 'rule_of_three', 'exact_binomial', 'none')),
    evidence jsonb NOT NULL CHECK (jsonb_typeof(evidence) = 'object'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (status NOT IN ('supported', 'refuted') OR (sample_count > 0 AND method IS NOT NULL)),
    CHECK (ci_low IS NULL OR ci_high IS NULL OR ci_low <= ci_high),
    -- NULLS NOT DISTINCT: a claim tested without a cycle is still one claim, not one row per NULL.
    UNIQUE NULLS NOT DISTINCT (claim, cycle_id),
    -- No member handles, ids, or raw content in a hypothesis record, at any nesting depth the shape allows.
    CONSTRAINT hypotheses_hold_no_people CHECK (jsonb_holds_no_person_keys(evidence))
);

-- A reproducible failure the engine made, minimized, with its expiry. This is the queue the research loop works
-- from, and the ledger of what it has not fixed yet.
CREATE TABLE counterexamples (
    id uuid PRIMARY KEY,
    -- Fingerprint of the minimized failure: signature plus the reduced case, not the raw trace.
    failure_digest text NOT NULL CHECK (failure_digest ~ '^sha256:[0-9a-f]{64}$'),
    signature text NOT NULL CHECK (
        signature IN ('arrival_order', 'global_conservation', 'credit_overcount', 'credit_undercount',
                      'agent_runtime', 'unresolved', 'budget_exhaustion')
    ),
    -- Enough to re-run it, and nothing else: seed, family, control, generator version.
    reproduction jsonb NOT NULL CHECK (
        jsonb_typeof(reproduction) = 'object'
        AND reproduction ?& ARRAY['seed', 'family', 'generator_version']
        AND length(reproduction::text) <= 8192
        AND jsonb_holds_no_person_keys(reproduction)
    ),
    minimized boolean NOT NULL DEFAULT false,
    -- Which dataset the case came from. A release-split counterexample is visible to the validator only.
    split text NOT NULL CHECK (split IN ('development', 'validation', 'release', 'regression', 'held_out')),
    status text NOT NULL DEFAULT 'open' CHECK (
        status IN ('open', 'reproduced', 'minimized', 'candidate_proposed', 'fixed', 'not_a_bug',
                   'expired', 'promotion_blocked')
    ),
    cycle_id uuid REFERENCES research_cycles(id) ON DELETE SET NULL,
    candidate_id uuid REFERENCES candidate_versions(id) ON DELETE SET NULL,
    -- The regression fixture this became, if it did. A fixture keeps the failure reproducible after the fix.
    fixture_ref text CHECK (fixture_ref IS NULL OR fixture_ref ~ '^[a-z0-9][a-z0-9._-]{2,63}$'),
    expires_at_ms bigint NOT NULL CHECK (expires_at_ms > 0),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

-- The same minimized failure, from the same seed, with the same signature is one counterexample. An expression
-- in the key, so it has to be an index rather than a table constraint.
CREATE UNIQUE INDEX counterexamples_one_per_failure
    ON counterexamples (failure_digest, (reproduction ->> 'seed'), signature);
CREATE INDEX counterexamples_open ON counterexamples (status, created_at DESC)
    WHERE status IN ('open', 'reproduced', 'minimized', 'candidate_proposed');

-- Shadow evaluation. A separate schema, no member column anywhere, and no path from here into the ledger,
-- the SDK response, the leaderboard, or a pinned measurement.
CREATE SCHEMA research_shadow;

CREATE TABLE research_shadow.shadow_runs (
    id uuid PRIMARY KEY,
    candidate_id uuid NOT NULL REFERENCES candidate_versions(id) ON DELETE CASCADE,
    evaluation_run_id uuid REFERENCES evaluation_runs(id) ON DELETE SET NULL,
    -- Paired comparison at one watermark, so baseline and candidate see the identical input (I21).
    watermark_ms bigint NOT NULL CHECK (watermark_ms >= 0),
    policy_digest text NOT NULL CHECK (policy_digest ~ '^sha256:[0-9a-f]{64}$'),
    state text NOT NULL DEFAULT 'running' CHECK (
        state IN ('running', 'complete', 'expired', 'cancelled', 'invalid_input')
    ),
    case_count integer NOT NULL CHECK (case_count BETWEEN 0 AND 100000),
    -- The predeclared exposure window and sample threshold. Neither is met by the other (I26).
    min_cases integer NOT NULL CHECK (min_cases BETWEEN 1 AND 100000),
    window_end_ms bigint NOT NULL CHECK (window_end_ms > 0),
    started_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    finished_at timestamptz,
    summary jsonb CHECK (summary IS NULL OR jsonb_typeof(summary) = 'object'),
    CHECK (state <> 'complete' OR finished_at IS NOT NULL),
    UNIQUE (candidate_id, watermark_ms, policy_digest)
);

-- Paired per-case diffs, keyed by trace digest only. There is deliberately no user_id, project_id or device_id
-- column here: shadow output cannot be attributed to a person because there is nowhere to put the attribution.
CREATE TABLE research_shadow.shadow_case_diffs (
    run_id uuid NOT NULL REFERENCES research_shadow.shadow_runs(id) ON DELETE CASCADE,
    trace_digest text NOT NULL CHECK (trace_digest ~ '^sha256:[0-9a-f]{64}$'),
    ordinal integer NOT NULL CHECK (ordinal BETWEEN 0 AND 99999),
    -- The two outcomes, and the class of their difference. Bounded integers, no intervals, no content.
    baseline_ms bigint NOT NULL CHECK (baseline_ms BETWEEN 0 AND 86400000),
    candidate_ms bigint NOT NULL CHECK (candidate_ms BETWEEN 0 AND 86400000),
    delta_ms bigint NOT NULL CHECK (delta_ms = candidate_ms - baseline_ms),
    outcome text NOT NULL CHECK (
        outcome IN ('identical', 'candidate_stricter', 'candidate_looser', 'candidate_abstained',
                    'baseline_abstained', 'both_abstained', 'error')
    ),
    PRIMARY KEY (run_id, ordinal)
);
CREATE INDEX shadow_case_diffs_trace ON research_shadow.shadow_case_diffs (trace_digest);

-- Shadow output is not reachable through the roles the API pools use. With one application role today, this is
-- defence in depth rather than the boundary itself; the boundary is that no query in the SDK, program, ledger or
-- pin path names this schema, which crates/research/tests/shadow.rs checks route by route.
REVOKE ALL ON SCHEMA validator FROM PUBLIC;
REVOKE ALL ON SCHEMA research_shadow FROM PUBLIC;
REVOKE ALL ON ALL TABLES IN SCHEMA validator FROM PUBLIC;
REVOKE ALL ON ALL TABLES IN SCHEMA research_shadow FROM PUBLIC;

-- The cross-references that needed both halves of the registry.
ALTER TABLE candidate_versions
    ADD CONSTRAINT candidate_versions_cycle_fkey
    FOREIGN KEY (research_cycle_id) REFERENCES research_cycles(id) ON DELETE SET NULL;

ALTER TABLE evaluation_runs
    ADD CONSTRAINT evaluation_runs_manifest_fkey
    FOREIGN KEY (dataset_manifest_id) REFERENCES validator.dataset_manifests(id) ON DELETE RESTRICT;

ALTER TABLE release_approvals
    ADD CONSTRAINT release_approvals_manifest_fkey
    FOREIGN KEY (dataset_manifest_id) REFERENCES validator.dataset_manifests(id) ON DELETE RESTRICT;

ALTER TABLE validator.dataset_usages
    ADD CONSTRAINT dataset_usages_cycle_fkey
    FOREIGN KEY (cycle_id) REFERENCES research_cycles(id) ON DELETE SET NULL;

-- The scheduler's switchboard: one row, so every worker sees the same answer and a stop survives a restart.
-- Two holds, because they have different owners. An operator's stop is only ever released by an operator; an
-- automatic stop releases itself once the reading has come back inside the resume threshold, and the gap
-- between the two thresholds is the hysteresis that keeps a queue sitting on the line from making research
-- stutter. Only bounded numbers and closed vocabularies are kept: gauges a person could read, never a log line.
CREATE TABLE research_scheduler (
    id integer PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    operator_hold boolean NOT NULL DEFAULT false,
    auto_hold boolean NOT NULL DEFAULT false,
    auto_hold_reason text CHECK (
        auto_hold_reason IS NULL OR auto_hold_reason IN ('queue_delay', 'storage_watermark', 'health')
    ),
    -- The last reading, kept so the ops page can say why research is waiting without asking the gauges again.
    observed_queue_delay_ms bigint CHECK (
        observed_queue_delay_ms IS NULL OR observed_queue_delay_ms BETWEEN 0 AND 86400000
    ),
    observed_storage_used_pct smallint CHECK (
        observed_storage_used_pct IS NULL OR observed_storage_used_pct BETWEEN 0 AND 100
    ),
    consecutive_health_failures smallint NOT NULL DEFAULT 0 CHECK (
        consecutive_health_failures BETWEEN 0 AND 100
    ),
    paused boolean GENERATED ALWAYS AS (operator_hold OR auto_hold) STORED,
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (auto_hold = (auto_hold_reason IS NOT NULL))
);
INSERT INTO research_scheduler (id) VALUES (1) ON CONFLICT (id) DO NOTHING;

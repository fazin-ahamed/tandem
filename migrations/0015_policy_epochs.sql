-- SPDX-License-Identifier: AGPL-3.0-only
-- Policy definition epochs (PRD v4 14.1, acceptance M46, M69).
--
-- A metric definition may change once, at an explicit approved boundary. When it does, a range that straddles the
-- boundary holds two different units of time, and adding them would report a number that means neither. The API
-- answers that with the typed `metric_boundary` error instead of a silent sum.
--
-- This table is deliberately empty on a fresh database, and the published policy has one open-ended epoch, so
-- nothing about today's responses changes. A row here is what makes a boundary real: adding one is the approved
-- act, and it is the only way a range can start refusing.

CREATE TABLE policy_epochs (
    id uuid PRIMARY KEY,
    -- Which policy's definition this epoch records.
    policy_id text NOT NULL CHECK (char_length(policy_id) BETWEEN 1 AND 64),
    -- Half-open [valid_from_ms, valid_to_ms). A null end means the definition still applies.
    valid_from_ms bigint NOT NULL CHECK (valid_from_ms >= 0),
    valid_to_ms bigint,
    CHECK (valid_to_ms IS NULL OR valid_to_ms > valid_from_ms),
    -- The metric definition this epoch puts in force, from a closed vocabulary. `human_productive_time_estimate`
    -- is what `strict-v1` already reports and is not changed here.
    -- `human_directed_development_time_estimate` is the name 7.1 reserves for a delegation policy an organizer
    -- approved, so it may only ever appear on an epoch, never on a shadow figure. Relabeling strict time with it
    -- is what this column exists to make visible.
    metric_definition text NOT NULL CHECK (metric_definition IN (
        'strict_human_time', 'human_productive_time_estimate', 'human_directed_development_time_estimate'
    )),
    -- The digest of the policy definition in force, so two epochs that disagree are provably different.
    policy_digest text NOT NULL CHECK (char_length(policy_digest) BETWEEN 1 AND 128),
    -- Whether a range response may sum across this epoch's end. Only an explicit negotiation sets it.
    aggregable boolean NOT NULL DEFAULT false,
    -- Who approved the definition and when. A shadow epoch has neither, which is why it can never be published.
    approved_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    -- One definition per policy may be in force at one moment.
    EXCLUDE USING gist (
        policy_id WITH =,
        int8range(valid_from_ms, coalesce(valid_to_ms, 9223372036854775807), '[)') WITH &&
    )
);

CREATE INDEX policy_epochs_policy ON policy_epochs (policy_id, valid_from_ms);

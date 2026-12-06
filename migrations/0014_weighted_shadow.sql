-- SPDX-License-Identifier: AGPL-3.0-only
-- Shadow weighted credit (PRD v4 7.1 to 7.3, 13.2, 13.3). Nothing here feeds a published figure: these tables hold
-- the learned-policy shadow ledger that only its owner can read, beside the strict v3 ledger that stays untouched.
--
-- The published ledger keeps its own tables (`ledgers`, `credit_chunks`, `credit_spans`). A weighted span differs in
-- one way that matters: it carries a ppm weight, so a range query takes credit from the difference of one prefix
-- integral rather than from a length. The spans are stored unsplit, and the day totals below are aggregated by
-- clipping that same integral at midnights, so a day is never a separate rounding decision.
--
-- `btree_gist` already comes from migration 0001.

-- One frozen shadow release per revision: which five digests decided every number, over which input, up to when.
-- A replay that produces the same content reuses the row; a late upload makes a new revision with a new input
-- digest, so the missing period is visible as a gap in the sequence rather than being minted (acceptance M36).
CREATE TABLE shadow_ledger_releases (
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    -- Owner-only policy identifier, such as 'learned-human-v1'. Never the published one.
    policy_id text NOT NULL CHECK (char_length(policy_id) BETWEEN 1 AND 64),
    revision bigint NOT NULL CHECK (revision > 0),
    -- The five parts of an inference release (11.2), stored as hex so a row is readable without the crate.
    engine_digest text NOT NULL CHECK (char_length(engine_digest) = 64),
    feature_digest text NOT NULL CHECK (char_length(feature_digest) = 64),
    model_digest text NOT NULL CHECK (char_length(model_digest) = 64),
    calibration_digest text NOT NULL CHECK (char_length(calibration_digest) = 64),
    policy_digest text NOT NULL CHECK (char_length(policy_digest) = 64),
    -- sha256 of the five, which is what a weighted span points at. One column keeps a span's release lookup local.
    release_digest text NOT NULL CHECK (char_length(release_digest) = 64),
    -- Account-wide input identity of this pass, in the same format the published ledger stores.
    input_digest text NOT NULL,
    cutoff_ms bigint NOT NULL CHECK (cutoff_ms > 0),
    -- The retention boundary this pass carried credit across, so a reader knows what it cannot see.
    frozen_before_ms bigint NOT NULL DEFAULT 0 CHECK (frozen_before_ms >= 0),
    -- Exact millisecond totals, each summed from the prefix integral over every span. Not display seconds.
    total_ms bigint NOT NULL CHECK (total_ms >= 0),
    human_ms bigint NOT NULL CHECK (human_ms >= 0),
    delegated_ms bigint NOT NULL CHECK (delegated_ms >= 0),
    owned_ms bigint NOT NULL CHECK (owned_ms >= 0),
    -- The estimate status of the whole revision: coverage, never a verdict about a person.
    status text NOT NULL CHECK (status IN ('supported', 'limited', 'conflicting', 'unavailable')),
    -- True when the figure came from the fallback rather than a loaded model release (acceptance M42).
    fallback_used boolean NOT NULL DEFAULT true,
    -- Why the model was not used, from a closed vocabulary. Null when a model decided.
    fallback_reason text CHECK (fallback_reason IS NULL OR fallback_reason IN (
        'no_release', 'incomplete_release', 'incompatible_schema', 'model_error'
    )),
    -- sha256 over the spans and totals, so an identical replay is recognized without rewriting rows.
    content_digest bytea NOT NULL CHECK (octet_length(content_digest) = 32),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, policy_id, revision),
    -- The two lanes partition the credited mass, so a report can add them without a third source of truth.
    CHECK (human_ms + delegated_ms <= total_ms),
    CHECK (total_ms <= owned_ms),
    UNIQUE (user_id, policy_id, content_digest)
);

CREATE INDEX shadow_ledger_releases_created ON shadow_ledger_releases (user_id, policy_id, created_at DESC);

-- Which revision an owner's reads resolve to. Kept separate from the release rows so pointing at a new revision is
-- one UPDATE inside the same transaction that wrote them, the same way `current_ledgers` works.
CREATE TABLE shadow_ledger_current (
    user_id uuid NOT NULL,
    policy_id text NOT NULL,
    revision bigint NOT NULL,
    as_of timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, policy_id),
    FOREIGN KEY (user_id, policy_id, revision) REFERENCES shadow_ledger_releases ON DELETE CASCADE
);

-- The weighted spans of one shadow revision (7.3). One row is one owned segment: a half-open interval, the project
-- that owns it, and how much of it the policy may credit.
CREATE TABLE weighted_credit_spans (
    user_id uuid NOT NULL,
    policy_id text NOT NULL,
    revision bigint NOT NULL,
    project_id uuid NOT NULL,
    start_ms bigint NOT NULL,
    -- Half-open: [start_ms, end_ms).
    end_ms bigint NOT NULL,
    -- Total credited mass of the segment, in parts per million of its own length.
    weight_ppm integer NOT NULL CHECK (weight_ppm BETWEEN 0 AND 1000000),
    -- The two lanes, which always add up to `weight_ppm`. Split rather than two rows so one segment stays one
    -- prefix integral and a range query cannot count an instant twice.
    human_ppm integer NOT NULL CHECK (human_ppm BETWEEN 0 AND 1000000),
    delegated_ppm integer NOT NULL CHECK (delegated_ppm BETWEEN 0 AND 1000000),
    -- Why this mass exists, from the engine's closed vocabulary. Never free text.
    reason text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 40),
    -- The release that produced the mass. Null only for a legacy conversion, which has no model behind it.
    release_digest text CHECK (release_digest IS NULL OR char_length(release_digest) = 64),
    CHECK (end_ms > start_ms),
    CHECK (human_ppm + delegated_ppm = weight_ppm),
    FOREIGN KEY (user_id, policy_id, revision) REFERENCES shadow_ledger_releases ON DELETE CASCADE,
    -- One person's owned moments cannot be credited twice, across projects and across lanes. `project_id` is
    -- deliberately outside the key: two projects claiming one instant is exactly the overlap this must refuse
    -- (7.3, acceptance M04, M06). The engine also refuses it, and this is the second net.
    EXCLUDE USING gist (
        user_id WITH =,
        policy_id WITH =,
        revision WITH =,
        int8range(start_ms, end_ms, '[)') WITH &&
    )
);

CREATE INDEX weighted_credit_spans_project ON weighted_credit_spans (user_id, policy_id, revision, project_id);

-- Exact millisecond totals per UTC day and project, so a day-by-day read does not rescan every span. It is an
-- aggregate of the same prefix integral clipped at midnights, which is why its rows add up to the revision's
-- totals. A range that cuts a day is answered from `weighted_credit_spans`, never from here: this table holds no
-- information about where inside a day the credit fell.
CREATE TABLE daily_weighted_totals (
    user_id uuid NOT NULL,
    policy_id text NOT NULL,
    revision bigint NOT NULL,
    -- A UTC midnight in milliseconds.
    day bigint NOT NULL CHECK (day % 86400000 = 0),
    project_id uuid NOT NULL,
    total_ms bigint NOT NULL CHECK (total_ms >= 0),
    human_ms bigint NOT NULL CHECK (human_ms >= 0),
    delegated_ms bigint NOT NULL CHECK (delegated_ms >= 0),
    owned_ms bigint NOT NULL CHECK (owned_ms >= 0),
    PRIMARY KEY (user_id, policy_id, revision, day, project_id),
    CHECK (human_ms + delegated_ms <= total_ms),
    CHECK (total_ms <= owned_ms),
    FOREIGN KEY (user_id, policy_id, revision) REFERENCES shadow_ledger_releases ON DELETE CASCADE
);

CREATE INDEX daily_weighted_totals_day ON daily_weighted_totals (user_id, policy_id, revision, day);

-- The evidence graph a shadow revision was computed against, kept so a later question about a figure can be answered
-- with the same objects. `revision` is the shadow release revision it belongs to, and the graph has its own
-- revision inside the features crate.
CREATE TABLE objective_graphs (
    user_id uuid NOT NULL,
    policy_id text NOT NULL,
    revision bigint NOT NULL,
    -- The features crate's own graph revision, which only moves when a membership changed.
    graph_revision bigint NOT NULL CHECK (graph_revision > 0),
    -- The evaluation horizon the clustering used, in milliseconds.
    horizon_ms bigint NOT NULL CHECK (horizon_ms > 0),
    cutoff_ms bigint NOT NULL CHECK (cutoff_ms > 0),
    -- sha256 over the nodes, edges and objectives, so a replay is recognizable.
    digest bytea NOT NULL CHECK (octet_length(digest) = 32),
    node_count integer NOT NULL CHECK (node_count >= 0),
    edge_count integer NOT NULL CHECK (edge_count >= 0),
    objective_count integer NOT NULL CHECK (objective_count >= 0),
    -- Coarse confidence in the whole graph, in per mille, matching the bounded `Confidence` the records carry.
    confidence_pm integer NOT NULL DEFAULT 0 CHECK (confidence_pm BETWEEN 0 AND 1000),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, policy_id, revision),
    FOREIGN KEY (user_id, policy_id, revision) REFERENCES shadow_ledger_releases ON DELETE CASCADE
);

-- One scored link of one graph, bounded and closed-vocabulary. The node ids are event ids, which are opaque uuids
-- already, so no content travels here.
CREATE TABLE objective_edges (
    user_id uuid NOT NULL,
    policy_id text NOT NULL,
    revision bigint NOT NULL,
    from_node uuid NOT NULL,
    to_node uuid NOT NULL,
    -- Which rule linked them, from the features crate's closed `EdgeBasis` vocabulary.
    basis text NOT NULL CHECK (basis IN (
        'native_run_id', 'native_operation_id', 'same_provider_object', 'explicit_project_mapping',
        'shared_resource', 'matching_check_target', 'recent_objective', 'same_project'
    )),
    -- A native id is not a coincidence of timing, so it skips the join threshold.
    hard boolean NOT NULL DEFAULT false,
    -- Join likelihood and temporal closeness, both bounded per mille rather than a raw probability.
    score_pm integer NOT NULL CHECK (score_pm BETWEEN 0 AND 1000),
    proximity_pm integer NOT NULL CHECK (proximity_pm BETWEEN 0 AND 1000),
    -- Distinct origin groups that support the link, so several reports from one device stay one report.
    groups smallint NOT NULL CHECK (groups BETWEEN 0 AND 255),
    -- The graph's own coarse confidence in this edge, per mille.
    confidence_pm integer NOT NULL DEFAULT 0 CHECK (confidence_pm BETWEEN 0 AND 1000),
    PRIMARY KEY (user_id, policy_id, revision, from_node, to_node, basis),
    FOREIGN KEY (user_id, policy_id, revision) REFERENCES objective_graphs ON DELETE CASCADE,
    CHECK (from_node < to_node)
);

CREATE INDEX objective_edges_graph ON objective_edges (user_id, policy_id, revision);

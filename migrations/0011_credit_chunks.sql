-- SPDX-License-Identifier: AGPL-3.0-only
-- Per-day credit chunks (PRD §15). Each ledger revision used to copy the whole history: a member with a year of
-- credited time rewrote a year of rows for one minute of new work. Credit now lives in chunks keyed by the UTC day a
-- span starts on, each versioned by the revision that introduced it and closed by the revision that changed it. A new
-- revision writes rows only for the days that differ, and `credit_spans` stays the read surface, as a view that
-- resolves the chunks one revision sees. Same columns, same rows, so nothing that reads credit changes.
--
-- A chunk holds whole spans rather than pieces cut at midnight. Cutting them would change what a pinned revision reads
-- back, and per-day figures are already clipped to midnights when they are computed (see `time::daily`).

CREATE TABLE credit_chunks (
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    policy_id text NOT NULL,
    -- A UTC midnight in milliseconds. Every span in the chunk starts inside this day.
    day bigint NOT NULL CHECK (day % 86400000 = 0),
    from_revision bigint NOT NULL CHECK (from_revision > 0),
    -- Null while this is the chunk later revisions keep using.
    to_revision bigint,
    -- sha256 over the chunk's spans, so an unchanged day is recognised without reading them.
    digest bytea NOT NULL CHECK (octet_length(digest) = 32),
    PRIMARY KEY (user_id, policy_id, day, from_revision),
    CHECK (to_revision IS NULL OR to_revision > from_revision),
    -- A day cannot be superseded twice at one revision.
    UNIQUE (user_id, policy_id, day, to_revision)
);

CREATE TABLE credit_chunk_spans (
    user_id uuid NOT NULL,
    policy_id text NOT NULL,
    day bigint NOT NULL,
    from_revision bigint NOT NULL,
    project_id uuid NOT NULL,
    span int8range NOT NULL CHECK (
        NOT isempty(span) AND NOT lower_inf(span) AND NOT upper_inf(span)
        AND lower(span) >= day AND lower(span) < day + 86400000
    ),
    kind text NOT NULL CHECK (kind IN ('direct', 'inferred', 'waiting_allowance', 'delegation_allowance')),
    reason text NOT NULL,
    FOREIGN KEY (user_id, policy_id, day, from_revision) REFERENCES credit_chunks ON DELETE CASCADE,
    -- The whole-revision exclusion moved in here: one person's credited moments within a day cannot overlap. The
    -- engine keeps them disjoint across days too, and `publish` refuses a revision that isn't.
    EXCLUDE USING gist (user_id WITH =, policy_id WITH =, day WITH =, from_revision WITH =, span WITH &&)
);

-- One live version per day, which is what a publish compares against to see what changed.
CREATE UNIQUE INDEX credit_chunks_live ON credit_chunks (user_id, policy_id, day) WHERE to_revision IS NULL;
CREATE INDEX credit_chunk_spans_chunk ON credit_chunk_spans (user_id, policy_id, day, from_revision);

-- The spans of the old table, each with the day it starts on. Both backfill statements below read it, and it is
-- dropped before the old table is.
CREATE TEMP VIEW span_days AS
SELECT user_id, policy_id, revision, project_id, span, kind, reason,
       (floor(lower(span)::numeric / 86400000) * 86400000)::bigint AS day
FROM credit_spans;

-- One chunk per stretch of revisions where a day's credit was the same. The digest is the same string
-- `reconcile::chunk_digest` hashes, ordered the same way, so a day that carries over is recognised as unchanged.
WITH per_day AS (
    SELECT user_id, policy_id, revision, day,
           sha256(string_agg(
               project_id::text || '|' || lower(span)::text || '|' || upper(span)::text || '|' || kind || '|' || reason,
               E'\n' ORDER BY project_id, lower(span), upper(span), kind COLLATE "C", reason COLLATE "C"
           )::bytea) AS digest
    FROM span_days
    GROUP BY user_id, policy_id, revision, day
),
-- Every revision of the ledger counts, including the ones where a day holds nothing: those end the version before.
seq AS (
    SELECT d.user_id, d.policy_id, d.day, l.revision, p.digest,
           lag(p.digest) OVER (PARTITION BY d.user_id, d.policy_id, d.day ORDER BY l.revision) AS prev
    FROM (SELECT DISTINCT user_id, policy_id, day FROM per_day) d
    JOIN ledgers l ON l.user_id = d.user_id AND l.policy_id = d.policy_id
    LEFT JOIN per_day p ON p.user_id = d.user_id AND p.policy_id = d.policy_id AND p.day = d.day AND p.revision = l.revision
),
opened AS (
    SELECT o.user_id, o.policy_id, o.day, o.revision AS from_revision, o.digest,
           (SELECT min(n.revision) FROM seq n
            WHERE n.user_id = o.user_id AND n.policy_id = o.policy_id AND n.day = o.day
              AND n.revision > o.revision AND n.digest IS DISTINCT FROM o.digest) AS to_revision
    FROM seq o
    WHERE o.digest IS NOT NULL AND o.digest IS DISTINCT FROM o.prev
)
INSERT INTO credit_chunks (user_id, policy_id, day, from_revision, to_revision, digest)
SELECT user_id, policy_id, day, from_revision, to_revision, digest FROM opened;

-- Only the revisions that opened a chunk need their spans stored; the rest point at the same chunk.
INSERT INTO credit_chunk_spans (user_id, policy_id, day, from_revision, project_id, span, kind, reason)
SELECT d.user_id, d.policy_id, d.day, d.revision, d.project_id, d.span, d.kind, d.reason
FROM span_days d
WHERE EXISTS (
    SELECT 1 FROM credit_chunks c
    WHERE c.user_id = d.user_id AND c.policy_id = d.policy_id AND c.day = d.day AND c.from_revision = d.revision
);

DROP VIEW span_days;
DROP TABLE credit_spans;

-- The read surface, unchanged for everything that counts credit.
CREATE VIEW credit_spans AS
SELECT c.user_id, c.policy_id, l.revision, s.project_id, s.span, s.kind, s.reason
FROM ledgers l
JOIN credit_chunks c ON c.user_id = l.user_id AND c.policy_id = l.policy_id
    AND c.from_revision <= l.revision AND (c.to_revision IS NULL OR c.to_revision > l.revision)
JOIN credit_chunk_spans s ON s.user_id = c.user_id AND s.policy_id = c.policy_id
    AND s.day = c.day AND s.from_revision = c.from_revision;

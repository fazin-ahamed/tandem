-- SPDX-License-Identifier: AGPL-3.0-only
-- Auditor evidence requests (spec 14.3, addendum 5.3 and 8.1). A program asks for evidence about one of its own
-- pinned measurements. The intervals it gets back are drawn from a seed the server picks after the pin exists, so a
-- program cannot choose which stretch of time an audit happens to look at. Only the seed's commitment is published
-- at request time; the seed itself travels with the result.

CREATE TABLE evidence_requests (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    -- Goes with the grant, so deleting the app removes its requests. Revoking it only blocks their use.
    grant_id uuid NOT NULL REFERENCES grants ON DELETE CASCADE,
    -- Goes with the pin, so a pin that reaches its expiry takes its requests with it.
    measurement_id uuid NOT NULL REFERENCES measurements ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    -- The program's own key. The same app, pin and key give back the same request.
    request_key text NOT NULL CHECK (char_length(request_key) BETWEEN 1 AND 200),
    -- What the key was first used for, so a retry can't quietly ask for something else.
    request_digest bytea NOT NULL,
    purpose text NOT NULL CHECK (purpose IN ('verification', 'dispute', 'audit')),
    -- What is asked for beyond the summary and the representative sample. Each one needs the owner's approval.
    -- The closed vocabulary also refuses an empty entry, since '' is not one of the names.
    extra text[] NOT NULL DEFAULT '{}' CHECK (
        cardinality(extra) <= 3
        AND extra <@ ARRAY['intervals', 'devices', 'findings']::text[]
    ),
    -- 256 random bits, drawn after the pin. Kept back until the result is handed over.
    seed bytea NOT NULL CHECK (octet_length(seed) = 32),
    seed_commitment bytea NOT NULL CHECK (octet_length(seed_commitment) = 32),
    decision text CHECK (decision IN ('approved', 'denied')),
    decided_at timestamptz,
    -- Set with an approval. Past it, the extra evidence is withheld again without the owner doing anything.
    approved_until timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (grant_id, measurement_id, request_key),
    CHECK (decision IS NULL OR decided_at IS NOT NULL),
    CHECK (decision IS DISTINCT FROM 'approved' OR approved_until IS NOT NULL),
    CHECK (decision IS DISTINCT FROM 'denied' OR approved_until IS NULL)
);

-- The owner's list, newest first, and the app's own reads by pin.
CREATE INDEX evidence_requests_member ON evidence_requests (user_id, created_at DESC, id DESC);
CREATE INDEX evidence_requests_pin ON evidence_requests (grant_id, measurement_id);

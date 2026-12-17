-- A correction a member makes to which project a stretch of already counted time belongs to. It moves credit
-- between two of their projects after the engine has counted it, so the total never changes and no moment is counted
-- twice. Rows are never deleted: an undone move keeps its row, with the time it was undone.
CREATE TABLE attribution_moves (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    from_project uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    to_project uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    from_ms bigint NOT NULL,
    to_ms bigint NOT NULL,
    reason text NOT NULL DEFAULT '',
    -- What the move carried when it was made, under the published policy. A record, not an input.
    moved_ms bigint NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    undone_at timestamptz,
    CHECK (to_ms > from_ms),
    CHECK (from_project <> to_project),
    CHECK (length(reason) <= 200)
);

CREATE INDEX attribution_moves_user ON attribution_moves (user_id, created_at DESC);
CREATE INDEX attribution_moves_active ON attribution_moves (user_id) WHERE undone_at IS NULL;

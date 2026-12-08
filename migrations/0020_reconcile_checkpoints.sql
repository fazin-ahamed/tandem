-- Where a member's published count may be resumed from, instead of replaying every event. A row is only used
-- after the events before its cut are shown to be exactly those it counted; otherwise everything is replayed.
CREATE TABLE reconcile_checkpoints (
    user_id uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    engine_version text NOT NULL,
    policy_digest text NOT NULL,
    -- sha256 over the identity of every event before the cut.
    prefix_hash bytea NOT NULL,
    checkpoint jsonb NOT NULL,
    -- When everything was last replayed, which is also when the owner-only experiments were last computed.
    full_at timestamptz NOT NULL DEFAULT now(),
    -- A resumed pass has run since, so those experiments are behind.
    stale boolean NOT NULL DEFAULT false
);
CREATE INDEX reconcile_checkpoints_stale ON reconcile_checkpoints (full_at) WHERE stale;

-- SPDX-License-Identifier: AGPL-3.0-only
-- The existing per-member write also remembers the earliest changed event since
-- the last verified checkpoint. NULL means no changes since the guard was set.
ALTER TABLE evidence_revisions ADD COLUMN dirty_from_ms bigint, ADD COLUMN checkpoint_guard bytea;
ALTER TABLE reconcile_checkpoints ADD COLUMN prefix_digests bytea;

CREATE OR REPLACE FUNCTION bump_evidence_revision() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO evidence_revisions (user_id, revision, dirty_from_ms)
    SELECT c.user_id, 1, min(c.occurred_at_ms) FROM changed c
    WHERE EXISTS (SELECT 1 FROM users u WHERE u.id = c.user_id)
    GROUP BY c.user_id ORDER BY 1
    ON CONFLICT (user_id) DO UPDATE SET
        revision = evidence_revisions.revision + 1,
        dirty_from_ms = least(evidence_revisions.dirty_from_ms, excluded.dirty_from_ms);
    RETURN NULL;
END $$;

-- Corrections can move an event across a cut or between owners. Invalidate
-- both sides, including a correction that leaves the indexed timestamp alone.
CREATE TRIGGER events_corrected_before AFTER UPDATE ON events
    REFERENCING OLD TABLE AS changed FOR EACH STATEMENT EXECUTE FUNCTION bump_evidence_revision();
CREATE TRIGGER events_corrected_after AFTER UPDATE ON events
    REFERENCING NEW TABLE AS changed FOR EACH STATEMENT EXECUTE FUNCTION bump_evidence_revision();

CREATE FUNCTION invalidate_truncated_history() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE evidence_revisions SET revision = revision + 1, checkpoint_guard = NULL;
    RETURN NULL;
END $$;
CREATE TRIGGER events_truncated AFTER TRUNCATE ON events
    FOR EACH STATEMENT EXECUTE FUNCTION invalidate_truncated_history();

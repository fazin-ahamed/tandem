-- SPDX-License-Identifier: AGPL-3.0-only
-- A counter that moves whenever a member's events change, so a cached figure is checked without reading history.
CREATE TABLE evidence_revisions (
    user_id uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    revision bigint NOT NULL
);

-- Statement triggers, so a batch of events moves the counter once. A member being deleted is skipped: their events
-- go by cascade after the member is already gone.
CREATE FUNCTION bump_evidence_revision() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO evidence_revisions (user_id, revision)
    SELECT DISTINCT c.user_id, 1 FROM changed c WHERE EXISTS (SELECT 1 FROM users u WHERE u.id = c.user_id)
    ORDER BY 1
    ON CONFLICT (user_id) DO UPDATE SET revision = evidence_revisions.revision + 1;
    RETURN NULL;
END $$;

CREATE TRIGGER events_added AFTER INSERT ON events
    REFERENCING NEW TABLE AS changed FOR EACH STATEMENT EXECUTE FUNCTION bump_evidence_revision();
CREATE TRIGGER events_removed AFTER DELETE ON events
    REFERENCING OLD TABLE AS changed FOR EACH STATEMENT EXECUTE FUNCTION bump_evidence_revision();

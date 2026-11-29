-- SPDX-License-Identifier: AGPL-3.0-only
CREATE TABLE IF NOT EXISTS members (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    handle text NOT NULL UNIQUE,
    public boolean NOT NULL DEFAULT true
);
ALTER TABLE members ADD COLUMN IF NOT EXISTS recovery_id uuid NOT NULL DEFAULT gen_random_uuid();
CREATE UNIQUE INDEX IF NOT EXISTS members_recovery_id ON members (recovery_id);
CREATE TABLE IF NOT EXISTS deletion_journal (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    id uuid NOT NULL DEFAULT gen_random_uuid()
);
CREATE TABLE IF NOT EXISTS login_codes (
    digest bytea PRIMARY KEY,
    member_id bigint NOT NULL REFERENCES members ON DELETE CASCADE,
    expires_at timestamptz NOT NULL
);
CREATE TABLE IF NOT EXISTS pairing_codes (
    member_id bigint PRIMARY KEY REFERENCES members ON DELETE CASCADE,
    digest bytea NOT NULL UNIQUE,
    expires_at timestamptz NOT NULL,
    label text NOT NULL,
    redeemed_digest bytea
);
CREATE TABLE IF NOT EXISTS sessions (
    digest bytea PRIMARY KEY,
    member_id bigint NOT NULL REFERENCES members ON DELETE CASCADE,
    expires_at timestamptz NOT NULL
);
CREATE TABLE IF NOT EXISTS projects (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    member_id bigint NOT NULL REFERENCES members ON DELETE CASCADE,
    label text NOT NULL,
    repository text NOT NULL DEFAULT '',
    UNIQUE (member_id, label)
);
CREATE TABLE IF NOT EXISTS devices (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    member_id bigint NOT NULL REFERENCES members ON DELETE CASCADE,
    digest bytea NOT NULL UNIQUE,
    label text NOT NULL,
    revoked_at timestamptz
);
CREATE INDEX IF NOT EXISTS devices_member ON devices (member_id);
ALTER TABLE devices ADD COLUMN IF NOT EXISTS project_scope uuid[];
CREATE TABLE IF NOT EXISTS sync_days (
    device_id bigint NOT NULL REFERENCES devices ON DELETE CASCADE,
    day bigint NOT NULL CHECK (day >= 0 AND day % 86400 = 0),
    revision bigint NOT NULL CHECK (revision > 0),
    digest bytea NOT NULL,
    PRIMARY KEY (device_id, day)
);
CREATE INDEX IF NOT EXISTS sync_days_expiry ON sync_days (day);
CREATE TABLE IF NOT EXISTS intervals (
    device_id bigint NOT NULL,
    day bigint NOT NULL,
    start_s bigint NOT NULL,
    end_s bigint NOT NULL,
    project uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    human_supported boolean NOT NULL,
    PRIMARY KEY (device_id, day, start_s),
    FOREIGN KEY (device_id, day) REFERENCES sync_days ON DELETE CASCADE,
    CHECK (day <= start_s AND start_s < end_s AND end_s <= day + 86400)
);
CREATE TABLE IF NOT EXISTS reviewers (
    member_id bigint PRIMARY KEY REFERENCES members ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS submissions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    owner bigint NOT NULL REFERENCES members ON DELETE CASCADE,
    project uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    reviewer bigint REFERENCES reviewers(member_id) ON DELETE SET NULL,
    start_s bigint NOT NULL,
    end_s bigint NOT NULL,
    frozen_at timestamptz NOT NULL DEFAULT now(),
    project_label text NOT NULL,
    commit_url text NOT NULL,
    grant_expires timestamptz,
    revoked_at timestamptz,
    decision_at timestamptz,
    decision_reason text NOT NULL DEFAULT '',
    appeal_reason text NOT NULL DEFAULT '',
    CHECK (end_s > start_s),
    UNIQUE (owner, project, start_s, end_s)
);
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS sample_policy smallint NOT NULL DEFAULT 1;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS sample_draws bigint[];
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS commit_checked_at timestamptz;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS commit_git_date timestamptz;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS evidence_revision bigint NOT NULL DEFAULT 0;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS ai_use text NOT NULL DEFAULT '' CHECK (ai_use IN ('', 'none', 'used', 'outside'));
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS builder_note text NOT NULL DEFAULT '' CHECK (char_length(builder_note) <= 1000);
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS decision_reviewer bigint REFERENCES members ON DELETE SET NULL;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS appeal_reviewer bigint REFERENCES reviewers(member_id) ON DELETE SET NULL;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS appeal_grant_expires timestamptz;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS appeal_grant_revision bigint NOT NULL DEFAULT 0;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS appeal_decided_at timestamptz;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS appeal_decision_reason text NOT NULL DEFAULT '';
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS initial_award_positions integer[];
UPDATE submissions SET decision_reviewer=reviewer WHERE decision_at IS NOT NULL AND decision_reviewer IS NULL AND reviewer IS NOT NULL;
CREATE INDEX IF NOT EXISTS submissions_reviewer ON submissions (reviewer);
CREATE INDEX IF NOT EXISTS submissions_appeal_reviewer ON submissions (appeal_reviewer);
CREATE TABLE IF NOT EXISTS submitted_ranges (
    submission uuid NOT NULL REFERENCES submissions ON DELETE CASCADE,
    position integer NOT NULL,
    start_s bigint NOT NULL,
    end_s bigint NOT NULL,
    human_supported boolean NOT NULL,
    sample text NOT NULL CHECK (sample IN ('', 'random', 'lower coverage')),
    CHECK (end_s > start_s),
    PRIMARY KEY (submission, position)
);
CREATE TABLE IF NOT EXISTS awards (
    submission uuid NOT NULL,
    position integer NOT NULL,
    owner bigint NOT NULL REFERENCES members ON DELETE CASCADE,
    start_s bigint NOT NULL,
    end_s bigint NOT NULL,
    PRIMARY KEY (submission, position),
    FOREIGN KEY (submission, position) REFERENCES submitted_ranges ON DELETE CASCADE,
    CHECK (end_s > start_s)
);
CREATE INDEX IF NOT EXISTS awards_owner_start ON awards (owner, start_s);
CREATE TABLE IF NOT EXISTS sample_evidence (
    submission uuid NOT NULL,
    position integer NOT NULL,
    editor_count integer NOT NULL CHECK (editor_count BETWEEN 0 AND 10000),
    interaction_count integer NOT NULL CHECK (interaction_count BETWEEN 0 AND 10000),
    agent_starts integer NOT NULL CHECK (agent_starts BETWEEN 0 AND 10000),
    agent_stops integer NOT NULL CHECK (agent_stops BETWEEN 0 AND 10000),
    PRIMARY KEY (submission, position),
    FOREIGN KEY (submission, position) REFERENCES submitted_ranges ON DELETE CASCADE
);
ALTER TABLE sample_evidence ADD COLUMN IF NOT EXISTS timeline_seconds jsonb;

-- Program credit (Tandem_Plan.md 9.1). Rates are frozen with each claim; policy 0 claims predate work types.
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS policy_version smallint NOT NULL DEFAULT 0;
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS rate_human integer NOT NULL DEFAULT 10000 CHECK (rate_human BETWEEN 0 AND 10000);
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS rate_directed integer NOT NULL DEFAULT 0 CHECK (rate_directed BETWEEN 0 AND 10000);
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS rate_unattended integer NOT NULL DEFAULT 0 CHECK (rate_unattended BETWEEN 0 AND 10000);
-- Problem loops the builder's recorder sent: failing checks and how they were worked through.
ALTER TABLE submissions ADD COLUMN IF NOT EXISTS loops jsonb;
-- Unattended runs the builder opted into, previewed on their own recorder.
CREATE TABLE IF NOT EXISTS submitted_runs (
    submission uuid NOT NULL REFERENCES submissions ON DELETE CASCADE,
    position integer NOT NULL CHECK (position BETWEEN 1 AND 200),
    start_s bigint NOT NULL,
    end_s bigint NOT NULL,
    PRIMARY KEY (submission, position),
    CHECK (end_s > start_s)
);
-- What a reviewer decided, by stretch. Round 1 is the first decision and round 2 the appeal, which replaces it
-- while the first stays on record.
CREATE TABLE IF NOT EXISTS award_segments (
    submission uuid NOT NULL REFERENCES submissions ON DELETE CASCADE,
    owner bigint NOT NULL REFERENCES members ON DELETE CASCADE,
    round smallint NOT NULL CHECK (round IN (1, 2)),
    start_s bigint NOT NULL,
    end_s bigint NOT NULL,
    work_type text NOT NULL CHECK (work_type IN ('human', 'directed', 'unattended', 'idle', 'context')),
    from_run boolean NOT NULL DEFAULT false,
    outcome text NOT NULL DEFAULT '' CHECK (char_length(outcome) <= 300),
    PRIMARY KEY (submission, round, start_s),
    CHECK (end_s > start_s)
);
CREATE INDEX IF NOT EXISTS award_segments_owner ON award_segments (owner, start_s);
-- Decisions made before work types move over once, as human-led time. "awards" stays empty afterwards.
INSERT INTO award_segments (submission, owner, round, start_s, end_s, work_type)
    SELECT r.submission, s.owner, 1, r.start_s, r.end_s, 'human'
    FROM submissions s JOIN submitted_ranges r ON r.submission = s.id AND r.position = ANY(s.initial_award_positions)
    WHERE s.appeal_decided_at IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM award_segments g WHERE g.submission = s.id AND g.round = 1)
    ON CONFLICT DO NOTHING;
WITH moved AS (DELETE FROM awards RETURNING *)
INSERT INTO award_segments (submission, owner, round, start_s, end_s, work_type)
    SELECT m.submission, m.owner, CASE WHEN s.appeal_decided_at IS NULL THEN 1 ELSE 2 END, m.start_s, m.end_s, 'human'
    FROM moved m JOIN submissions s ON s.id = m.submission
    ON CONFLICT DO NOTHING;

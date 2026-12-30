-- SPDX-License-Identifier: AGPL-3.0-only
-- Tandem Review: programs, the people who review for them, and the projects makers send. A sent project keeps its own
-- copy of the figure and its days, so it never moves and never holds a ledger revision in place. The official count
-- and its policy are only read here.
CREATE TABLE programs (
    id uuid PRIMARY KEY,
    slug text NOT NULL UNIQUE CHECK (slug ~ '^[a-z0-9][a-z0-9-]{0,38}[a-z0-9]$'),
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    -- Time before this never counts for the program.
    starts_at_ms bigint NOT NULL,
    open boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE program_members (
    program_id uuid NOT NULL REFERENCES programs ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('lead', 'reviewer')),
    added_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (program_id, user_id)
);
CREATE INDEX program_members_user ON program_members (user_id);

CREATE TABLE submissions (
    id uuid PRIMARY KEY,
    program_id uuid NOT NULL REFERENCES programs,
    user_id uuid NOT NULL,
    project_id uuid NOT NULL,
    project_name text NOT NULL,
    code_url text NOT NULL CHECK (char_length(code_url) <= 200),
    -- The repository address in one spelling, so the same code is recognised however it was typed.
    code_key text NOT NULL,
    demo_url text NOT NULL CHECK (char_length(demo_url) <= 200),
    about text NOT NULL CHECK (char_length(about) <= 200),
    features text[] NOT NULL CHECK (cardinality(features) BETWEEN 1 AND 5),
    -- An update to something approved before. Its time starts where that one ended.
    previous_id uuid REFERENCES submissions ON DELETE SET NULL,
    whats_new text NOT NULL DEFAULT '' CHECK (char_length(whats_new) <= 1000),
    fix_note text NOT NULL DEFAULT '' CHECK (char_length(fix_note) <= 1000),
    from_ms bigint NOT NULL,
    to_ms bigint NOT NULL CHECK (to_ms > from_ms),
    total_ms bigint NOT NULL CHECK (total_ms > 0),
    -- Null once the maker takes the day by day detail back. The total and the answer stay.
    days jsonb,
    coverage text NOT NULL,
    policy_id text NOT NULL,
    policy_digest text NOT NULL,
    revision bigint NOT NULL,
    -- 'second' means one person would not accept it and another has to agree. The maker sees that as waiting.
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'second', 'held', 'fixes', 'approved', 'declined', 'withdrawn')),
    counted_ms bigint CHECK (counted_ms BETWEEN 1 AND total_ms),
    round integer NOT NULL DEFAULT 1,
    -- Moves on every change, so two people can't answer the same thing twice.
    version integer NOT NULL DEFAULT 1,
    sent_at timestamptz NOT NULL DEFAULT now(),
    decided_at timestamptz,
    seen_at timestamptz,
    CHECK ((state = 'approved') = (counted_ms IS NOT NULL)),
    FOREIGN KEY (project_id, user_id) REFERENCES projects (id, user_id) ON DELETE CASCADE
);
CREATE INDEX submissions_queue ON submissions (program_id, state, sent_at);
CREATE INDEX submissions_maker ON submissions (user_id, sent_at);
-- One project, or one repository, is in one place at a time.
CREATE UNIQUE INDEX submissions_one_project ON submissions (project_id) WHERE state IN ('waiting', 'second', 'held', 'fixes');
CREATE UNIQUE INDEX submissions_one_repository ON submissions (user_id, code_key) WHERE state IN ('waiting', 'second', 'held', 'fixes');

CREATE INDEX submissions_program_code ON submissions (program_id, code_key) WHERE state <> 'withdrawn';

-- Every answer ever given, in order. Undoing one marks it and never removes it.
CREATE TABLE submission_answers (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    submission_id uuid NOT NULL REFERENCES submissions ON DELETE CASCADE,
    round integer NOT NULL,
    reviewer_id uuid REFERENCES users ON DELETE SET NULL,
    action text NOT NULL CHECK (action IN ('approve', 'fixes', 'decline', 'agree', 'disagree', 'hold', 'release')),
    message text NOT NULL CHECK (char_length(message) <= 2000),
    -- What was tried, what came off and why, and what has to be fixed.
    detail jsonb NOT NULL,
    answered_at timestamptz NOT NULL DEFAULT now(),
    undone_at timestamptz
);
CREATE INDEX submission_answers_submission ON submission_answers (submission_id, id);
CREATE INDEX submission_answers_reviewer ON submission_answers (reviewer_id);

-- Who opened a project, which its maker can see.
CREATE TABLE submission_views (
    submission_id uuid NOT NULL REFERENCES submissions ON DELETE CASCADE,
    reviewer_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    first_at timestamptz NOT NULL DEFAULT now(),
    last_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (submission_id, reviewer_id)
);
CREATE INDEX submission_views_reviewer ON submission_views (reviewer_id);

-- Holds and releases are visible immediately so the maker can respond.
-- What the maker is told. An answer reaches them after five minutes, so whoever gave it can take it back first. That
-- someone would not accept a project stays between reviewers until a second person agrees.
CREATE FUNCTION submission_shown(state text, decided_at timestamptz) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN state = 'second' OR (state IN ('fixes', 'approved', 'declined') AND decided_at > now() - interval '5 minutes')
        THEN 'waiting' ELSE state END
$$;

-- Whether this person is the one who would not accept it, so someone else has to be the second.
CREATE FUNCTION submission_proposed(submission uuid, reviewer uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT coalesce((SELECT a.reviewer_id = reviewer FROM submissions s JOIN submission_answers a ON a.submission_id = s.id
        WHERE s.id = submission AND s.state = 'second' AND a.action = 'decline' AND a.undone_at IS NULL
        ORDER BY a.id DESC LIMIT 1), false)
$$;

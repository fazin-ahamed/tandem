-- SPDX-License-Identifier: AGPL-3.0-only
-- What a reviewer can check a sent project against: Hack Club's public list of approved projects, the repository as
-- GitHub sees it, and the recorded activity compared with itself. None of it changes the count or an answer.

-- Hack Club's public list, without names, pictures, countries or descriptions.
CREATE TABLE ships (
    id text PRIMARY KEY,
    program text NOT NULL,
    approved_ms bigint NOT NULL,
    code_key text NOT NULL,
    demo_key text NOT NULL,
    -- Lowercase GitHub name, when the list has one.
    github text,
    -- A digest of the maker's Slack ID, when the list has one.
    maker_digest bytea,
    hours integer
);
CREATE INDEX ships_code ON ships (code_key);
CREATE INDEX ships_demo ON ships (demo_key);
CREATE INDEX ships_maker ON ships (maker_digest) WHERE maker_digest IS NOT NULL;
CREATE INDEX ships_github ON ships (github) WHERE github IS NOT NULL;

CREATE TABLE ships_list (
    only_one boolean PRIMARY KEY DEFAULT true CHECK (only_one),
    etag text,
    -- The last time the list was confirmed to be current, and when to look again.
    checked_at timestamptz,
    due_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO ships_list DEFAULT VALUES;

-- Set at the next sign-in with Hack Club, to recognise the member's own rows in the list. The ID itself isn't kept.
ALTER TABLE identities ADD COLUMN slack_digest bytea;

-- What an approval outside Tandem was, when the sent time starts there.
ALTER TABLE submissions ADD COLUMN shipped jsonb;

CREATE TABLE submission_checks (
    submission_id uuid NOT NULL REFERENCES submissions ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('activity', 'code')),
    round integer NOT NULL,
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'done', 'failed')),
    findings jsonb NOT NULL DEFAULT '[]',
    facts jsonb,
    tries integer NOT NULL DEFAULT 0,
    due_at timestamptz NOT NULL DEFAULT now(),
    checked_at timestamptz,
    PRIMARY KEY (submission_id, kind)
);
CREATE INDEX submission_checks_due ON submission_checks (due_at) WHERE state = 'waiting';

-- One-way numbers for short runs of pauses and for source files, to recognise the same work under another name. The
-- times and the code can't be read back from them.
CREATE TABLE submission_prints (
    submission_id uuid NOT NULL REFERENCES submissions ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('activity', 'code')),
    print bigint NOT NULL,
    PRIMARY KEY (submission_id, kind, print)
);
CREATE INDEX submission_prints_same ON submission_prints (kind, print);

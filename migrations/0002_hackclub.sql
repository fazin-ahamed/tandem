-- SPDX-License-Identifier: AGPL-3.0-only
-- Sign in with Hack Club. Only the subject, issuer, verification fields and times are kept: no tokens, names,
-- emails or Slack IDs.

-- A Hack Club account linked to one member. A subject belongs to one member, and a member has one subject.
CREATE TABLE identities (
    issuer text NOT NULL CHECK (char_length(issuer) <= 200),
    subject text NOT NULL CHECK (char_length(subject) BETWEEN 1 AND 200),
    user_id uuid NOT NULL UNIQUE REFERENCES users ON DELETE CASCADE,
    verification_status text CHECK (verification_status IN ('needs_submission', 'pending', 'verified', 'ineligible')),
    ysws_eligible boolean,
    linked_at timestamptz NOT NULL DEFAULT now(),
    checked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (issuer, subject)
);

-- Sign-ins in progress. Each works once, lasts 10 minutes, and is bound to the browser that started it by a cookie
-- whose digest is kept here. The nonce is kept as a digest too. user_id is set when a member is connecting an account.
CREATE TABLE sign_in_states (
    digest bytea PRIMARY KEY,
    binding_digest bytea NOT NULL,
    nonce_digest bytea NOT NULL,
    next text NOT NULL CHECK (char_length(next) <= 1024),
    user_id uuid REFERENCES users ON DELETE CASCADE,
    expires_at timestamptz NOT NULL
);

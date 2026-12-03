-- SPDX-License-Identifier: AGPL-3.0-only
-- Recent sign-in, app names in the access log, and Hack Club sign-in for confirming a member again.

-- When each session was made. Deleting the account and downloading the data need a sign-in from the last 10 minutes.
-- Every session lasts 30 days, so an existing one was made 30 days before it expires.
ALTER TABLE sessions ADD COLUMN created_at timestamptz;
UPDATE sessions SET created_at = expires_at - interval '30 days';
ALTER TABLE sessions ALTER COLUMN created_at SET DEFAULT now(), ALTER COLUMN created_at SET NOT NULL;

-- The app's name is kept with each read, so the log still names it after its grant is revoked or the app is deleted.
ALTER TABLE access_log ADD COLUMN app_name text CHECK (char_length(app_name) <= 80);
UPDATE access_log l SET app_name = a.name FROM grants g JOIN oauth_apps a ON a.id = g.app_id WHERE g.id = l.grant_id;
CREATE INDEX access_log_member ON access_log (user_id, id DESC);

-- A sign-in started to confirm the member again. Hack Club is asked to log them in again, not to sign them in silently.
ALTER TABLE sign_in_states ADD COLUMN reauth boolean NOT NULL DEFAULT false;

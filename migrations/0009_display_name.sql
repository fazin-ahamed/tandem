-- SPDX-License-Identifier: AGPL-3.0-only
-- The name shown for a member: their Slack display name, or their Hack Club first name, kept up to date at each
-- sign-in. The handle stays the short lowercase name used in links.
ALTER TABLE users ADD COLUMN display_name text CHECK (char_length(display_name) BETWEEN 1 AND 80);

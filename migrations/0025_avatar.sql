-- SPDX-License-Identifier: AGPL-3.0-only
-- The picture shown for a member: the one on their Slack profile, kept up to date at each sign-in. Only the address
-- is stored, and only an address on Slack's own picture host, so a page can never be pointed at anywhere else.
ALTER TABLE users ADD COLUMN avatar_url text
    CHECK (avatar_url ~ '^https://avatars\.slack-edge\.com/[A-Za-z0-9_./-]{1,200}$');

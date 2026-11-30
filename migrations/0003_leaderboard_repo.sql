-- SPDX-License-Identifier: AGPL-3.0-only
-- Automatic repository links and the opt-in leaderboard.

-- Set once the owner writes the repository link from the dashboard. The recorder's automatic link never replaces it.
ALTER TABLE projects ADD COLUMN repo_managed boolean NOT NULL DEFAULT false;

-- Off until the member joins. Joined members are ranked by the published policy's counted time.
ALTER TABLE users ADD COLUMN leaderboard boolean NOT NULL DEFAULT false;

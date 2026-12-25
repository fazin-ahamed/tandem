-- SPDX-License-Identifier: AGPL-3.0-only
-- Recounts look at the oldest eligible members first, even during a reconnect burst.
CREATE INDEX dirty_users_due ON dirty_users (due_at, user_id);

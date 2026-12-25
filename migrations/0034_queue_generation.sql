-- SPDX-License-Identifier: AGPL-3.0-only
-- seq counts uploads while this row exists. A later row for the same member
-- restarts at one, but can never inherit the old worker's retry delay.
ALTER TABLE dirty_users ADD COLUMN generation bigint GENERATED ALWAYS AS IDENTITY;

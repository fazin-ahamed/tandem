-- SPDX-License-Identifier: AGPL-3.0-only
-- Membership depends on the selection rule in force at creation, including
-- requests made by an older binary during a rolling upgrade.
ALTER TABLE evidence_requests ADD COLUMN precise_sampling boolean NOT NULL DEFAULT false;

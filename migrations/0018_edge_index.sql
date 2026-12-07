-- SPDX-License-Identifier: AGPL-3.0-only
-- The primary key of objective_edges already starts with (user_id, policy_id, revision), so this index only cost
-- space and write time.
DROP INDEX objective_edges_graph;
